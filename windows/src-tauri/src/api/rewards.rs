//! Listening-time welfare tasks and claiming, ported from `XmlyRewards.kt`.

use md5::Md5;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::Digest;
use std::collections::BTreeMap;

use super::client::{json_i64, json_text, XmlyClient, WELFARE};
use super::crypto::fresh_ticket;
use super::http::server_now_ms;
use crate::error::AppError;
use crate::model::Quota;

const PATH: &str = "/lite-earn/ting/welfare";
const SALT: &str = "0ab3443b71834b33be675af744d76ef0aaa74cd2b60c4b67";
const FIELDS: [&str; 7] = [
    "adId",
    "adResponseId",
    "isUnisdk",
    "ecpm",
    "verifyStr",
    "isSecondPhaseCompleted",
    "sourceName",
];
pub const LOW_WATER: i64 = 7200;
pub const TARGET: i64 = 14400;
const MAX_CLAIMS: usize = 64;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewardTier {
    pub index: i32,
    pub seconds: i32,
    pub label: String,
    pub status: i32,
    pub receive_time: i64,
}

fn md5_hex(value: &str) -> String {
    hex::encode(Md5::digest(value.as_bytes()))
}

fn require_uid(client: &XmlyClient) -> Result<String, AppError> {
    let account = client
        .credentials()
        .ok_or_else(|| AppError::new("login_expired", "领取或查询听时需要有效的登录态", true))?;
    let uid = account.uid();
    let valid = !uid.is_empty()
        && uid.len() <= 20
        && !uid.starts_with('0')
        && uid.bytes().all(|b| b.is_ascii_digit());
    if !valid {
        return Err(AppError::new(
            "auth_required",
            "登录态缺少有效账号标识",
            true,
        ));
    }
    Ok(uid.to_string())
}

fn reward_result(response: &Value) -> Result<Value, AppError> {
    let data = response
        .get("data")
        .filter(|v| v.is_object())
        .ok_or_else(|| AppError::new("invalid_response", "福利响应缺少明确结果", false))?;
    let success = data
        .get("success")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| AppError::new("invalid_response", "福利响应缺少明确结果", false))?;
    if !success {
        let candidates = [
            data.get("msg").and_then(|v| v.as_str()).unwrap_or(""),
            data.get("message").and_then(|v| v.as_str()).unwrap_or(""),
            response.get("msg").and_then(|v| v.as_str()).unwrap_or(""),
        ];
        let reason = candidates
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("福利请求未成功，请在官方 App 检查");
        return Err(AppError::new("reward_rejected", reason, true));
    }
    Ok(data.clone())
}

fn normalize_fields(fields: Option<&Value>) -> Result<Map<String, Value>, AppError> {
    let mut payload = Map::new();
    let source = fields.and_then(|v| v.as_object());
    for key in FIELDS {
        let Some(map) = source else { break };
        let Some(value) = map.get(key) else { continue };
        if key != "sourceName" && value.is_null() {
            continue;
        }
        if key == "verifyStr"
            && (value.is_null()
                || value == &Value::String(String::new())
                || value == &Value::Bool(false))
        {
            continue;
        }
        match value {
            Value::String(s) => {
                if s.len() > 8192 {
                    return Err(AppError::new("invalid_reward", "福利请求字段过长", true));
                }
            }
            Value::Number(n) => {
                if let Some(d) = n.as_f64() {
                    if !d.is_finite() {
                        return Err(AppError::new(
                            "invalid_reward",
                            "福利请求字段格式无效",
                            true,
                        ));
                    }
                }
            }
            Value::Bool(_) => {}
            Value::Null => {}
            _ => {
                return Err(AppError::new(
                    "invalid_reward",
                    "福利请求字段格式无效",
                    true,
                ))
            }
        }
        payload.insert(key.to_string(), value.clone());
    }
    Ok(payload)
}

fn scrub(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let lower = k.to_lowercase();
                if lower.contains("ticket")
                    || lower.contains("token")
                    || lower.contains("verifystr")
                    || k == "signature"
                {
                    out.insert(k.clone(), json!("***"));
                } else {
                    out.insert(k.clone(), scrub(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(scrub).collect()),
        other => other.clone(),
    }
}

impl XmlyClient {
    fn welfare_uid(&self) -> Result<String, AppError> {
        require_uid(self)
    }

    /// Raw welfare task list: `{"data": <server data>}`.
    pub fn reward_tasks(&self) -> Result<Value, AppError> {
        self.welfare_uid()?;
        let response = self.request(
            "GET",
            WELFARE,
            &format!("{}/queryVipDurationTask/ts-{}", PATH, server_now_ms()),
            &BTreeMap::new(),
            None,
            None,
            true,
            true,
            false,
            &BTreeMap::new(),
        )?;
        Ok(json!({ "data": reward_result(&response)? }))
    }

    /// Single-shot welfare claim using only observed fields. Returns `{"data": ...}`.
    pub fn reward_claim(&self, fields: Option<&Value>) -> Result<Value, AppError> {
        let account = self
            .credentials()
            .ok_or_else(|| AppError::new("login_expired", "领取听时需要有效的登录态", true))?;
        let owner = self.welfare_uid()?;
        let mut payload = normalize_fields(fields)?;
        let request_id = uuid::Uuid::new_v4().to_string();
        let timestamp = server_now_ms();
        let mut parts = format!("{}&{}&{}", request_id, owner, timestamp);
        if let Some(val) = payload
            .get("isSecondPhaseCompleted")
            .filter(|v| !v.is_null())
        {
            parts.push('&');
            parts.push_str(&json_text(Some(val)));
        }
        payload.insert("requestId".to_string(), json!(request_id));
        payload.insert("uid".to_string(), json!(owner.parse::<i64>().unwrap_or(0)));
        payload.insert("ts".to_string(), json!(timestamp));
        payload.insert(
            "signature".to_string(),
            json!(md5_hex(&format!("{}&{}", parts, SALT))),
        );
        let ticket_attrs = format!("b=lite&s=lite_time_reward&u={}", owner);
        payload.insert(
            "ticket".to_string(),
            json!(fresh_ticket(
                &account,
                Some(&ticket_attrs),
                Some(timestamp / 1000)
            )),
        );

        let response = self.request(
            "POST",
            WELFARE,
            &format!("{}/rewardDuration/ts-{}", PATH, timestamp),
            &BTreeMap::new(),
            None,
            Some(&Value::Object(payload)),
            true,
            false,
            false,
            &BTreeMap::new(),
        )?;
        Ok(json!({ "data": reward_result(&response)? }))
    }

    pub fn reward_claim_default(&self) -> Result<Value, AppError> {
        self.reward_claim(None)
    }

    /// Automatic claiming loop (Kotlin `refresh`), returning the refreshed `Quota`.
    pub fn reward_refresh(&self, enabled: bool) -> Result<Quota, AppError> {
        self.reward_refresh_with_status(enabled)
            .map(|(quota, _, _)| quota)
    }

    /// Automatic claim pass returning `{"remainingSeconds", "newDevice", "lastError", "rounds"}`.
    pub fn auto_claim_rewards(&self) -> Result<Value, AppError> {
        let (quota, last_error, rounds) = self.reward_refresh_with_status(true)?;
        Ok(json!({
            "remainingSeconds": quota.remaining_seconds,
            "newDevice": quota.new_device,
            "quota": quota,
            "lastError": last_error,
            "rounds": rounds,
        }))
    }

    fn reward_refresh_with_status(
        &self,
        enabled: bool,
    ) -> Result<(Quota, String, usize), AppError> {
        let mut current = self.get_quota()?;
        let mut last_error = String::new();
        let mut rounds = 0usize;
        if !enabled {
            return Ok((current, last_error, rounds));
        }
        for _ in 0..MAX_CLAIMS {
            let before = current.remaining_seconds;
            match self.reward_claim(None).and_then(|_| self.get_quota()) {
                Ok(next) => {
                    current = next;
                    rounds += 1;
                    if current.remaining_seconds <= before {
                        break;
                    }
                }
                Err(e) => {
                    last_error = e.message;
                    break;
                }
            }
        }
        Ok((current, last_error, rounds))
    }

    /// Parsed welfare tiers sorted by granted seconds.
    pub fn reward_tiers(&self) -> Result<Vec<RewardTier>, AppError> {
        let tasks = self.reward_tasks()?;
        let list = tasks
            .get("data")
            .and_then(|d| d.get("tierList"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::new();
        for (idx, row) in list.iter().enumerate() {
            let Some(obj) = row.as_object() else { continue };
            let seconds = match obj.get("tierDuration") {
                Some(Value::Number(n)) => n
                    .as_i64()
                    .map(|v| v as i32)
                    .or_else(|| n.as_f64().map(|d| d as i32)),
                _ => None,
            };
            let Some(sec) = seconds else { continue };
            if sec <= 0 {
                continue;
            }
            let label = obj
                .get("tierDurationDesc")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            out.push(RewardTier {
                index: json_i64(obj.get("index")).unwrap_or(idx as i64) as i32,
                seconds: sec,
                label: if label.is_empty() {
                    format!("{} 分钟", sec / 60)
                } else {
                    label.to_string()
                },
                status: json_i64(obj.get("status")).unwrap_or(-1) as i32,
                receive_time: json_i64(obj.get("receiveTime")).unwrap_or(0),
            });
        }
        out.sort_by_key(|t| t.seconds);
        Ok(out)
    }

    pub fn reward_task_diagnostics(&self) -> Result<String, AppError> {
        let data = self.reward_tasks()?;
        let inner = data.get("data").cloned().unwrap_or_else(|| json!({}));
        Ok(serde_json::to_string_pretty(&scrub(&inner)).unwrap_or_else(|_| "{}".to_string()))
    }
}
