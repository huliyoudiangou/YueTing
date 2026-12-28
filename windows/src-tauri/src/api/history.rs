//! Cloud listening history and progress sync, ported from `XmlyHistory.kt`.

use md5::Md5;
use serde_json::{json, Value};
use sha2::Digest;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::client::{json_i64, json_text, XmlyClient, CACHED_ALBUM, MOBILE};
use super::http::server_now_ms;
use crate::error::AppError;
use crate::model::{cover_url_from, xmly_identifier, Track};

const MATERIAL: &str = "23627d1451047b8d257a96af5db359538f081d651df75b4aa169508547208159";

pub fn history_signature(params: &BTreeMap<String, String>) -> String {
    let mut keys: Vec<&String> = params.keys().collect();
    keys.sort();
    let mut text = String::new();
    for key in keys {
        text.push_str(key);
        text.push('=');
        text.push_str(params.get(key).map(|s| s.as_str()).unwrap_or(""));
        text.push('&');
    }
    text.push_str(MATERIAL);
    let lowered: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect();
    hex::encode(Md5::digest(lowered.as_bytes()))
}

fn invalid_history(msg: &str) -> AppError {
    AppError::new("invalid_history", msg, false)
}

fn data_object(response: &Value) -> Result<Value, AppError> {
    match response.get("data") {
        Some(Value::Object(_)) => Ok(response.get("data").cloned().unwrap_or(Value::Null)),
        Some(Value::String(s)) => serde_json::from_str::<Value>(s)
            .ok()
            .filter(|v| v.is_object())
            .ok_or_else(|| invalid_history("历史记录格式无效")),
        _ => Err(invalid_history("历史记录格式无效")),
    }
}

fn parse_history_integer(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|d| d as i64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn normalize_record(raw: &Value) -> Option<(String, Value)> {
    let obj = raw.as_object()?;
    let ty = parse_history_integer(obj.get("type"));
    if ty != 1 && ty != 9 {
        return None;
    }
    if parse_history_integer(obj.get("deleteTime")) > 0 {
        return None;
    }
    let track_num = xmly_identifier(&json_text(obj.get("childId"))).ok()?;
    let album_num = xmly_identifier(&json_text(obj.get("itemId"))).ok()?;
    let duration = parse_history_integer(obj.get("length")).clamp(0, 2_147_483_647);
    let mut position = parse_history_integer(obj.get("breakSecond")).clamp(0, 2_147_483_647) as f64;
    if duration > 0 {
        position = position.clamp(0.0, duration as f64);
    }
    let cover_plain = json!({
        "albumId": album_num,
        "cover_url": obj.get("itemCoverUrl").map(|v| json_text(Some(v))).unwrap_or_default(),
    });
    let title = json_text(obj.get("childTitle"));
    let album_title = json_text(obj.get("itemTitle"));
    let track = Track {
        id: format!("xmly:{}", track_num),
        number: track_num,
        title,
        artist: String::new(),
        album: album_title,
        album_id: album_num,
        duration: duration as f64,
        order_no: None,
        episode: None,
        is_paid: None,
        is_authorized: None,
        cover_url: cover_url_from(&cover_plain),
        intro: String::new(),
    };
    let updated_at = parse_history_integer(obj.get("endedAt")).clamp(0, 2_115_354_119_000);
    let key = track.id.clone();
    Some((
        key,
        json!({
            "track": track,
            "positionSeconds": position,
            "updatedAt": updated_at,
        }),
    ))
}

impl XmlyClient {
    fn history_context(&self) -> Result<BTreeMap<String, String>, AppError> {
        let ctx = self.context()?;
        let uid = ctx.get("uid").map(|s| s.as_str()).unwrap_or("");
        let ok =
            !uid.is_empty() && !uid.starts_with('0') && uid.bytes().all(|b| b.is_ascii_digit());
        if !ok {
            return Err(AppError::new(
                "auth_required",
                "历史同步需要有效的极速版登录态",
                true,
            ));
        }
        Ok(ctx)
    }

    fn history_page(
        &self,
        page: i32,
        context: &BTreeMap<String, String>,
    ) -> Result<Value, AppError> {
        let q = query_map(&[
            ("pageId", page.to_string()),
            ("pageSize", "100".to_string()),
            ("syncPoint", "0".to_string()),
            ("uid", context.get("uid").cloned().unwrap_or_default()),
        ]);
        let mut first_q = q.clone();
        first_q.insert("timeStamp".to_string(), server_now_ms().to_string());
        let first = self.request(
            "GET",
            CACHED_ALBUM,
            "/nyx/v1/history/query/android",
            &first_q,
            None,
            None,
            true,
            true,
            false,
            &BTreeMap::new(),
        );
        match first {
            Ok(v) => Ok(v),
            Err(_) => self.request(
                "GET",
                MOBILE,
                "/nyx/v1/history/query/android",
                &q,
                None,
                None,
                true,
                true,
                false,
                &BTreeMap::new(),
            ),
        }
    }

    fn collect_history(&self, limit: Option<usize>) -> Result<Vec<Value>, AppError> {
        let context = self.history_context()?;
        let mut items: HashMap<String, Value> = HashMap::new();
        let mut seen_pages: HashSet<String> = HashSet::new();
        for page in 1..=50 {
            let response = self.history_page(page, &context)?;
            let data = data_object(&response)?;
            let raw = data.get("listenModels").and_then(|v| v.as_array());
            if limit.is_none() {
                let (Some(arr), Some(_more)) = (raw, data.get("hasMore").and_then(|v| v.as_bool()))
                else {
                    return Err(invalid_history("历史分页格式无效"));
                };
                if arr.len() > 100 {
                    return Err(invalid_history("历史分页格式无效"));
                }
                let fingerprint = serde_json::to_string(arr).unwrap_or_default();
                if !arr.is_empty() && !seen_pages.insert(fingerprint) {
                    return Err(AppError::new(
                        "repeated_page",
                        "历史服务返回重复分页",
                        false,
                    ));
                }
            }
            let arr = match raw {
                Some(a) => a.clone(),
                None if limit.is_some() => break,
                None => return Err(invalid_history("历史分页格式无效")),
            };
            for row in arr.iter() {
                if let Some((key, value)) = normalize_record(row) {
                    let replace = items
                        .get(&key)
                        .and_then(|old| json_i64(old.get("updatedAt")))
                        .map(|old_ts| json_i64(value.get("updatedAt")).unwrap_or(0) > old_ts)
                        .unwrap_or(true);
                    if replace {
                        items.insert(key, value);
                    }
                }
                if let Some(cap) = limit {
                    if items.len() >= cap {
                        break;
                    }
                }
            }
            let has_more = data
                .get("hasMore")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(cap) = limit {
                if items.len() >= cap || !has_more || arr.is_empty() {
                    break;
                }
            } else if !has_more {
                return Ok(sort_history_values(items));
            } else if arr.is_empty() {
                return Err(invalid_history("历史分页未返回记录"));
            }
        }
        if limit.is_some() {
            return Ok(sort_history_values(items));
        }
        Err(AppError::new(
            "history_limit",
            "历史记录超过 5000 条上限",
            false,
        ))
    }

    /// Full cloud listening history (newest first): `{"list": [...], "total": N}`.
    pub fn history_records(&self) -> Result<Value, AppError> {
        let list = self.collect_history(None)?;
        Ok(json!({ "total": list.len(), "list": list }))
    }

    /// Newest `limit` history records without walking the whole history.
    pub fn history_newest(&self, limit: i32) -> Result<Value, AppError> {
        if limit <= 0 {
            return Ok(json!({ "list": [], "total": 0 }));
        }
        let list = self.collect_history(Some(limit as usize))?;
        Ok(json!({ "total": list.len(), "list": list }))
    }

    pub fn history_newest_default(&self) -> Result<Value, AppError> {
        self.history_newest(100)
    }

    /// Most recent matching record or JSON `null`.
    pub fn history_progress(&self, album_id: &str, track_id: &str) -> Result<Value, AppError> {
        if album_id.is_empty() && track_id.is_empty() {
            return Err(AppError::new("invalid_history", "请指定声音或专辑", true));
        }
        let album = if album_id.is_empty() {
            String::new()
        } else {
            xmly_identifier(album_id)?
        };
        let track = if track_id.is_empty() {
            String::new()
        } else {
            xmly_identifier(track_id)?
        };
        let records = self.history_records()?;
        let list = records
            .get("list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for item in list {
            let t = item.get("track").cloned().unwrap_or(Value::Null);
            let a_match = album.is_empty()
                || t.get("albumKey").and_then(|v| v.as_str()).unwrap_or("") == album;
            let t_match =
                track.is_empty() || t.get("number").and_then(|v| v.as_str()).unwrap_or("") == track;
            if a_match && t_match {
                return Ok(item);
            }
        }
        Ok(Value::Null)
    }

    /// Writes one absolute progress snapshot. Merge is idempotent (`readOnly = true` as in Kotlin).
    pub fn history_sync(
        &self,
        track: &Track,
        position_seconds: f64,
        started_at_ms: i64,
        ended_at_ms: i64,
    ) -> Result<(), AppError> {
        if !track.id.starts_with("xmly:") {
            return Err(AppError::new(
                "invalid_history",
                "只能同步喜马拉雅声音",
                true,
            ));
        }
        if !position_seconds.is_finite()
            || position_seconds < 0.0
            || position_seconds > 2_147_483_647.0
        {
            return Err(AppError::new("invalid_history", "播放进度无效", true));
        }
        if started_at_ms <= 0 || started_at_ms > ended_at_ms || ended_at_ms > 2_115_354_119_000 {
            return Err(AppError::new("invalid_history", "收听起止时间无效", true));
        }
        let mut position = position_seconds;
        if track.duration.is_finite() && track.duration > 0.0 {
            position = position.clamp(0.0, track.duration);
        }
        let ended = if ended_at_ms == started_at_ms {
            server_now_ms().max(started_at_ms)
        } else {
            ended_at_ms
        };
        let album = &track.album_id;
        if album.is_empty() {
            return Err(AppError::new("invalid_history", "缺少专辑标识", true));
        }
        // Model Track carries no raw map; direction defaults to 0 (ascending) as in Kotlin.
        let direction: i32 = 0;
        let record = json!({
            "endedAt": ended.to_string(),
            "startedAt": started_at_ms.to_string(),
            "type": "1",
            "itemId": album,
            "childId": track.number,
            "breakSecond": (position as i64).to_string(),
            "direction": direction,
        });
        let mut params = BTreeMap::new();
        params.insert(
            "mergeRecords".to_string(),
            Value::Array(vec![record]).to_string(),
        );
        let ctx = self.history_context()?;
        for (k, v) in ctx {
            params.insert(k, v);
        }
        let mut form = BTreeMap::new();
        if let Some(merge) = params.get("mergeRecords") {
            form.insert("mergeRecords".to_string(), merge.clone());
        }
        form.insert("signature".to_string(), history_signature(&params));
        let response = self.request(
            "POST",
            &self.collector_origin(),
            "/nyx/v1/history/merge/android",
            &BTreeMap::new(),
            Some(&form),
            None,
            true,
            true,
            false,
            &BTreeMap::new(),
        )?;
        let data = data_object(&response)?;
        let sync_point_str = data
            .get("syncPoint")
            .map(|v| json_text(Some(v)))
            .unwrap_or_default();
        let parsed_point = sync_point_str.parse::<i64>().unwrap_or(-1);
        if parsed_point < 0 {
            return Err(AppError::new(
                "history_unconfirmed",
                "未能确认历史进度同步",
                false,
            ));
        }
        Ok(())
    }

    pub fn history_sync_ids(
        &self,
        track_id: &str,
        album_id: &str,
        position_seconds: f64,
        started_at_ms: i64,
        ended_at_ms: i64,
    ) -> Result<(), AppError> {
        let num = xmly_identifier(track_id)?;
        let album = xmly_identifier(album_id)?;
        let mut track = Track::from_number(&num)?;
        track.album_id = album;
        self.history_sync(&track, position_seconds, started_at_ms, ended_at_ms)
    }

    pub fn history_delete(&self, album_id: &str, track_id: &str) -> Result<(), AppError> {
        let context = self.history_context()?;
        let album = xmly_identifier(album_id)?;
        let track = xmly_identifier(track_id)?;
        let mut params = BTreeMap::new();
        params.insert("itemId".to_string(), album);
        params.insert("childId".to_string(), track);
        params.insert("type".to_string(), "1".to_string());
        params.insert("deleteTime".to_string(), server_now_ms().to_string());
        let mut merged = params.clone();
        for (k, v) in context {
            merged.insert(k, v);
        }
        let mut form = params;
        form.insert("signature".to_string(), history_signature(&merged));
        self.request(
            "POST",
            &self.collector_origin(),
            "/nyx/v1/history/delete/android",
            &BTreeMap::new(),
            Some(&form),
            None,
            true,
            false,
            false,
            &BTreeMap::new(),
        )?;
        Ok(())
    }

    /// Signature helper exposed for parity with `XmlyHistory.signature`.
    pub fn history_request_signature(params: &BTreeMap<String, String>) -> String {
        history_signature(params)
    }
}

fn query_map(pairs: &[(&str, String)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

fn sort_history_values(items: HashMap<String, Value>) -> Vec<Value> {
    let mut vec: Vec<Value> = items.into_values().collect();
    vec.sort_by(|a, b| {
        let ta = json_i64(a.get("updatedAt")).unwrap_or(0);
        let tb = json_i64(b.get("updatedAt")).unwrap_or(0);
        tb.cmp(&ta)
    });
    vec
}
