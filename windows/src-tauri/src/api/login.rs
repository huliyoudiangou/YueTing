//! Passport SMS login ported from `XmlyLogin.kt` (GeeTest v4 + RSA + SHA-1).
//!
//! POST requests are single-shot; a timeout may already have sent an SMS or
//! consumed the captcha, so unknown write outcomes are never replayed.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::http::{observe_date_header, server_now_ms};
use crate::error::AppError;
use crate::model::Credentials;

pub const CAPTCHA_ID: &str = "3723312ce42a04b5c0b40e605a882037";
pub const PASSPORT: &str = "https://passport.ximalaya.com";
pub const FIELDS: [&str; 5] = [
    "captcha_id",
    "lot_number",
    "pass_token",
    "gen_time",
    "captcha_output",
];
const MAX_BYTES: usize = 512 * 1024;
const SALT: &str =
    "MOBILE-V1-PRODUCT-7D74899B338B4F348E2383970CC09991E8E8D8F2BC744EF0BEE94D76D718C089";
const MODULUS_HEX: &str = concat!(
    "9585a4773abeecb949701d49762f2dfab9599ba19dfe1e1a2fa200e32e0444f426da528912",
    "d9ea8669515f6f1014c454e1343b97abf7c10fe49d520a6999c66b230e0730c3f8",
    "02d136a892501ff2b13d699b5c7ecbbfef428ac36d3d83a5bd627f18746a7fdc77",
    "4c12a38de2760a3b95c653c10d7eb7f84722976251f649556b"
);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResult {
    pub credentials: Credentials,
    pub nickname: String,
    pub avatar_url: Option<String>,
    pub mobile: String,
}

struct Pending {
    id: String,
    encrypted_mobile: String,
    device_id: String,
    expires_at: i64,
    attempts: i32,
}

struct LoginState {
    last_sms: HashMap<String, i64>,
    used_lots: HashMap<String, i64>,
    pending: Option<Pending>,
    generation: u64,
}

struct LoginShared {
    client: reqwest::blocking::Client,
    device_id: String,
    state: Mutex<LoginState>,
}

#[derive(Clone)]
pub struct XmlyLogin {
    inner: Arc<LoginShared>,
}

fn lock_state(m: &Mutex<LoginState>) -> MutexGuard<'_, LoginState> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl XmlyLogin {
    pub fn new(device_override: Option<String>) -> Result<Self, AppError> {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| {
                AppError::transient("network_error", format!("登录客户端初始化失败: {}", e))
            })?;
        let device_id = device_override
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(uuid4_hex);
        Ok(Self {
            inner: Arc::new(LoginShared {
                client,
                device_id,
                state: Mutex::new(LoginState {
                    last_sms: HashMap::new(),
                    used_lots: HashMap::new(),
                    pending: None,
                    generation: 0,
                }),
            }),
        })
    }

    pub fn default_client() -> Self {
        Self::new(None).expect("passport http client")
    }

    pub fn device_id(&self) -> String {
        self.inner.device_id.clone()
    }

    /// Clears every in-memory challenge; safe to call from a dismissed dialog.
    pub fn clear(&self) {
        let mut state = lock_state(&self.inner.state);
        state.generation += 1;
        state.pending = None;
    }

    pub fn config(&self) -> Value {
        let mut fields: Vec<&str> = FIELDS.to_vec();
        fields.sort();
        json!({
            "captcha_id": CAPTCHA_ID,
            "biz": 1,
            "captcha_fields": fields,
        })
    }

    pub fn send_sms(
        &self,
        mobile: &str,
        geetest: &BTreeMap<String, String>,
    ) -> Result<String, AppError> {
        self.send_sms_with_device(mobile, geetest, "")
    }

    pub fn send_sms_with_device(
        &self,
        mobile: &str,
        geetest: &BTreeMap<String, String>,
        device: &str,
    ) -> Result<String, AppError> {
        self.send_sms_at(mobile, geetest, device)
    }

    fn send_sms_at(
        &self,
        mobile: &str,
        geetest: &BTreeMap<String, String>,
        device: &str,
    ) -> Result<String, AppError> {
        if !valid_mobile(mobile) {
            return Err(AppError::new("invalid_mobile", "手机号格式无效", true));
        }
        for key in FIELDS {
            let Some(value) = geetest.get(key) else {
                return Err(AppError::new("invalid_captcha", "安全验证字段无效", true));
            };
            let ok = !value.is_empty()
                && value.len() <= 8192
                && value.bytes().all(|b| (0x21..=0x7e).contains(&b));
            if !ok {
                return Err(AppError::new("invalid_captcha", "安全验证字段无效", true));
            }
        }
        if !geetest
            .get("captcha_id")
            .map(|s| s.eq_ignore_ascii_case(CAPTCHA_ID))
            .unwrap_or(false)
        {
            return Err(AppError::new("invalid_captcha", "安全验证字段无效", true));
        }
        if device.len() > 128
            || device
                .chars()
                .any(|c| (c as u32) <= 32 || (c as u32) >= 127 || ";&,\"\\".contains(c))
        {
            return Err(AppError::new("invalid_device", "登录设备标识无效", true));
        }

        let lot = sha256_hex(geetest.get("lot_number").map(|s| s.as_str()).unwrap_or(""));
        let phone = sha256_hex(mobile.strip_prefix('+').unwrap_or(mobile));
        let mut state = lock_state(&self.inner.state);
        let now = server_now_ms();
        state.used_lots.retain(|_, ts| now - *ts < 600_000);
        state.last_sms.retain(|_, ts| now - *ts < 180_000);
        if let Some(seen) = state.used_lots.get(&lot) {
            if now - *seen < 600_000 {
                return Err(AppError::new(
                    "captcha_reused",
                    "本次安全验证已使用，请重新验证",
                    true,
                ));
            }
        }
        if let Some(last) = state.last_sms.get(&phone) {
            if now - *last < 180_000 {
                let remain = (180_000 - (now - *last) + 999) / 1000;
                return Err(AppError::new(
                    "sms_cooldown",
                    format!("请在 {} 秒后重新发送短信", remain),
                    true,
                ));
            }
        }
        state.used_lots.insert(lot, now);
        state.last_sms.insert(phone, now);
        state.pending = None;
        let current_generation = state.generation;
        let target = if device.is_empty() {
            self.inner.device_id.clone()
        } else {
            device.to_string()
        };
        let encrypted = encrypt_mobile(mobile)?;
        let nonce_val = self.nonce(&target)?;
        if state.generation != current_generation {
            return Err(AppError::new("challenge_invalid", "短信验证已取消", true));
        }
        let mut fds = serde_json::Map::new();
        for f in FIELDS {
            fds.insert(
                f.to_string(),
                json!(geetest.get(f).map(|s| s.as_str()).unwrap_or("")),
            );
        }
        let values = map_str(&[
            ("mobile", encrypted.clone()),
            ("sendType", "1".to_string()),
            ("biz", "1".to_string()),
            ("nonce", nonce_val),
            ("fdsOtp", Value::Object(fds).to_string()),
        ]);
        self.post_signed("mobile/sms/v3/send", &target, &values, "sms_send")?;
        if state.generation != current_generation {
            return Err(AppError::new("challenge_invalid", "短信验证已取消", true));
        }
        let mut raw_id = [0u8; 32];
        OsRng.fill_bytes(&mut raw_id);
        let id = URL_SAFE_NO_PAD.encode(raw_id);
        state.pending = Some(Pending {
            id: id.clone(),
            encrypted_mobile: encrypted,
            device_id: target,
            expires_at: now + 600_000,
            attempts: 0,
        });
        Ok(id)
    }

    pub fn verify_sms(&self, challenge_id: &str, code: &str) -> Result<LoginResult, AppError> {
        if !valid_token_chars(challenge_id, 1, 128) {
            return Err(AppError::new(
                "challenge_invalid",
                "需要有效的短信验证请求",
                true,
            ));
        }
        if !valid_code(code) {
            return Err(AppError::new(
                "invalid_code",
                "短信验证码必须为 4 至 8 位数字",
                true,
            ));
        }
        let mut state = lock_state(&self.inner.state);
        {
            let Some(active) = state.pending.as_ref() else {
                return Err(AppError::new(
                    "challenge_invalid",
                    "短信验证不存在或已完成",
                    true,
                ));
            };
            if active.id != challenge_id {
                return Err(AppError::new(
                    "challenge_invalid",
                    "短信验证不存在或已完成",
                    true,
                ));
            }
            if server_now_ms() >= active.expires_at {
                state.pending = None;
                return Err(AppError::new(
                    "challenge_expired",
                    "短信验证已过期，请重新发送",
                    true,
                ));
            }
            state.pending.as_mut().map(|p| p.attempts += 1);
        }
        let result = self.verify_sms_inner(&mut state, challenge_id, code);
        if let Some(p) = state.pending.as_mut() {
            if p.attempts >= 5 && p.id == challenge_id {
                state.pending = None;
            }
        }
        result
    }

    fn verify_sms_inner(
        &self,
        state: &mut LoginState,
        challenge_id: &str,
        code: &str,
    ) -> Result<LoginResult, AppError> {
        let check_active = |state: &mut LoginState| -> Result<Pending, AppError> {
            let Some(p) = state.pending.as_ref() else {
                return Err(AppError::new(
                    "challenge_invalid",
                    "短信验证已取消或被替换",
                    true,
                ));
            };
            if p.id != challenge_id {
                return Err(AppError::new(
                    "challenge_invalid",
                    "短信验证已取消或被替换",
                    true,
                ));
            }
            if server_now_ms() >= p.expires_at {
                state.pending = None;
                return Err(AppError::new(
                    "challenge_expired",
                    "短信验证已过期，请重新发送",
                    true,
                ));
            }
            Ok(Pending {
                id: p.id.clone(),
                encrypted_mobile: p.encrypted_mobile.clone(),
                device_id: p.device_id.clone(),
                expires_at: p.expires_at,
                attempts: p.attempts,
            })
        };
        let active = check_active(state)?;
        let nonce1 = self.nonce(&active.device_id)?;
        let active = check_active(state)?;
        let verify_values = map_str(&[
            ("mobile", active.encrypted_mobile.clone()),
            ("code", code.to_string()),
            ("nonce", nonce1),
        ]);
        let verify_res = self.post_signed(
            "mobile/sms/v2/verify",
            &active.device_id,
            &verify_values,
            "sms_verify",
        )?;
        let key = {
            let primary = verify_res.get("bizKey");
            let use_primary = match primary {
                Some(Value::String(s)) => !s.is_empty(),
                Some(Value::Bool(b)) => *b,
                Some(Value::Number(n)) => n.as_i64().map(|v| v != 0).unwrap_or(true),
                Some(Value::Null) | None => false,
                Some(_) => true,
            };
            let chosen = if use_primary {
                primary
            } else {
                verify_res.get("smsKey")
            };
            chosen
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty() && s.len() <= 8192)
                .map(|s| s.to_string())
                .ok_or_else(|| {
                    AppError::new("invalid_response", "登录响应缺少有效短信密钥", false)
                })?
        };
        let active = check_active(state)?;
        let login_nonce = self.nonce(&active.device_id)?;
        let active = check_active(state)?;
        let login_values = map_str(&[
            ("mobile", active.encrypted_mobile.clone()),
            ("smsKey", key),
            ("nonce", login_nonce),
        ]);
        let login = self.post_signed(
            "mobile/login/quick/v2",
            &active.device_id,
            &login_values,
            "quick_login",
        )?;
        let _ = check_active(state)?;

        let nested = login.get("data").filter(|v| v.is_object());
        let pick = |v: Option<&Value>| -> Option<String> {
            v.filter(|val| match val {
                Value::String(s) => !s.is_empty(),
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_i64().map(|i| i != 0).unwrap_or(true),
                _ => true,
            })
            .map(|val| match val {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
        };
        let uid = pick(login.get("uid"))
            .or_else(|| pick(nested.and_then(|n| n.get("uid"))))
            .unwrap_or_default();
        let token = login
            .get("token")
            .and_then(|v| v.as_str())
            .or_else(|| nested.and_then(|n| n.get("token")).and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();

        let uid_digits = uid.strip_prefix('0').is_none()
            && (1..=20).contains(&uid.len())
            && uid.bytes().all(|b| b.is_ascii_digit());
        let token_ok = (1..=8192).contains(&token.len())
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b));
        if !uid_digits || !token_ok {
            return Err(AppError::new(
                "invalid_response",
                "登录响应缺少有效账号凭据",
                false,
            ));
        }
        state.pending = None;

        let nickname =
            find_string(&login, &["nickname", "userName", "nickName"]).unwrap_or_default();
        let avatar_url = find_string(&login, &["avatar", "avatarUrl", "logoPic", "smallLogo"]);
        let mobile = find_string(&login, &["mobile", "phone", "mobilePhone"]).unwrap_or_default();
        let credentials = Credentials::new(&format!("{}&{}", uid, token), &active.device_id)?;
        Ok(LoginResult {
            credentials,
            nickname,
            avatar_url,
            mobile,
        })
    }

    fn nonce(&self, device: &str) -> Result<String, AppError> {
        let result = self.request(
            "GET",
            &format!("mobile/nonce/{}", server_now_ms()),
            device,
            None,
        )?;
        if result.get("ret").is_some() {
            check_ret(&result, "nonce")?;
        }
        let nonce = result.get("nonce").and_then(|v| v.as_str()).unwrap_or("");
        if nonce.is_empty() || nonce.len() > 1024 {
            return Err(AppError::new(
                "invalid_response",
                "登录响应缺少有效 nonce",
                false,
            ));
        }
        Ok(nonce.to_string())
    }

    fn post_signed(
        &self,
        path: &str,
        device: &str,
        values: &BTreeMap<String, String>,
        operation: &str,
    ) -> Result<Value, AppError> {
        let mut obj = serde_json::Map::new();
        for (k, v) in values {
            obj.insert(k.clone(), json!(v));
        }
        obj.insert("signature".to_string(), json!(signature(values)));
        let body_str = Value::Object(obj).to_string();
        let result = self.request("POST", path, device, Some(&body_str))?;
        check_ret(&result, operation)?;
        Ok(result)
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        device: &str,
        body: Option<&str>,
    ) -> Result<Value, AppError> {
        let url = format!("{}/{}", PASSPORT, path);
        let cookie = format!(
            "1&_device=android&{}&9.5.1;channel=and-d10;impl=com.ximalaya.ting.android;qimei36=;osversion=31;device_model=M2102J2SC;XIM=;net-mode=WIFI;manufacturer=Xiaomi;",
            device
        );
        let is_get = method == "GET";
        let attempt_count = if is_get { 4 } else { 1 };
        let mut last_msg: Option<String> = None;
        for attempt in 0..attempt_count {
            let mut req = self
                .inner
                .client
                .request(
                    if is_get {
                        reqwest::Method::GET
                    } else {
                        reqwest::Method::POST
                    },
                    &url,
                )
                .header("User-Agent", "ting_9.5.1(M2102J2SC,Android31)")
                .header("Cookie", &cookie)
                .header("Cookie2", "$version=1")
                .header("Accept", "application/json, text/plain, */*")
                .header("Accept-Encoding", "identity")
                .header("Connection", "close");
            if let Some(b) = body {
                req = req
                    .header("Content-Type", "application/json")
                    .body(b.to_string());
            }
            let sent = req.send();
            let outcome: Result<Value, AppError> = (|| {
                let mut response = sent.map_err(|_| {
                    AppError::new(
                        "network_error",
                        "登录连接失败或超时，请勿自动重发短信",
                        false,
                    )
                })?;
                if let Some(date) = response.headers().get("Date").and_then(|v| v.to_str().ok()) {
                    observe_date_header(Some(date));
                }
                let status = response.status().as_u16();
                let mut buf = Vec::new();
                (&mut response)
                    .take(MAX_BYTES as u64 + 1)
                    .read_to_end(&mut buf)
                    .map_err(|_| {
                        AppError::new(
                            "network_error",
                            "登录连接失败或超时，请勿自动重发短信",
                            false,
                        )
                    })?;
                if buf.len() > MAX_BYTES {
                    return Err(AppError::new(
                        "response_too_large",
                        "登录响应超出大小限制",
                        false,
                    ));
                }
                if status != 200 {
                    let definitive = (400..500).contains(&status) && status != 429;
                    return Err(AppError::new(
                        "http_error",
                        format!("登录服务请求失败（HTTP {}）", status),
                        definitive,
                    ));
                }
                let text = String::from_utf8_lossy(&buf);
                let value: Value = serde_json::from_str(&text).map_err(|_| {
                    AppError::new(
                        "network_error",
                        "登录连接失败或超时，请勿自动重发短信",
                        false,
                    )
                })?;
                if !value.is_object() {
                    return Err(AppError::new(
                        "network_error",
                        "登录连接失败或超时，请勿自动重发短信",
                        false,
                    ));
                }
                Ok(value)
            })();
            match outcome {
                Ok(v) => return Ok(v),
                Err(e) => {
                    let retryable = is_get
                        && ((e.code == "http_error" && !e.definitive) || e.code == "network_error");
                    if !retryable || attempt == attempt_count - 1 {
                        if e.code == "network_error" {
                            return Err(AppError::new(
                                "network_error",
                                "登录连接失败或超时，请勿自动重发短信",
                                false,
                            ));
                        }
                        return Err(e);
                    }
                    last_msg = Some(e.message.clone());
                    std::thread::sleep(Duration::from_millis(500u64 << attempt));
                }
            }
        }
        Err(AppError::new(
            "network_error",
            last_msg.unwrap_or_else(|| "登录连接失败或超时，请勿自动重发短信".to_string()),
            false,
        ))
    }

    /// Passport signature: sorted `k=v&` pairs upper-cased, SHA-1 with shared salt.
    pub fn signature(values: &BTreeMap<String, String>) -> String {
        signature(values)
    }

    pub fn encrypt_mobile(mobile: &str) -> Result<String, AppError> {
        encrypt_mobile(mobile)
    }

    /// QR login is not part of the Android reference (`XmlyLogin.kt` is SMS-only).
    pub fn create_qr(&self) -> Result<Value, AppError> {
        Err(AppError::new(
            "qr_unsupported",
            "当前登录仅支持短信验证码（参考客户端未提供扫码登录接口）",
            true,
        ))
    }

    pub fn poll_qr(&self, _key: &str) -> Result<Value, AppError> {
        Err(AppError::new(
            "qr_unsupported",
            "当前登录仅支持短信验证码（参考客户端未提供扫码登录接口）",
            true,
        ))
    }

    /// Extracts credentials from a pasted cookie string using an optional fallback device id.
    pub fn credentials_from_cookie(
        &self,
        cookie: &str,
        fallback_device: Option<&str>,
    ) -> Result<Credentials, AppError> {
        let mut token: Option<String> = None;
        let mut device: Option<String> = None;
        for part in cookie.split(';') {
            let trimmed = part.trim();
            if let Some(rest) = trimmed.strip_prefix("1&_token=") {
                token = Some(rest.trim_matches(['"', '\'']).to_string());
            } else if let Some(rest) = trimmed.strip_prefix("1&_device=") {
                let fields: Vec<&str> = rest.split('&').collect();
                if fields.len() > 1 {
                    device = Some(fields[1].to_string());
                }
            }
        }
        let device_id = device
            .or_else(|| fallback_device.map(|s| s.to_string()))
            .unwrap_or_default();
        Credentials::new(&token.unwrap_or_default(), &device_id)
    }

    /// Validates an existing credential by querying its listening-time quota.
    pub fn refresh_session(&self, credentials: &Credentials) -> Result<Credentials, AppError> {
        let client = super::client::XmlyClient::new(Some(credentials.clone()))?;
        client.get_quota()?;
        Ok(credentials.clone())
    }
}

impl Default for XmlyLogin {
    fn default() -> Self {
        Self::default_client()
    }
}

fn map_str(pairs: &[(&str, String)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn uuid4_hex() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let h = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

fn valid_mobile(mobile: &str) -> bool {
    let digits = mobile.strip_prefix('+').unwrap_or(mobile);
    (6..=18).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}

fn valid_token_chars(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid_code(code: &str) -> bool {
    (4..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit())
}

fn check_ret(result: &Value, operation: &str) -> Result<(), AppError> {
    let ret = match result.get("ret") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let digits = ret.strip_prefix('-').unwrap_or(&ret);
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::new("invalid_response", "登录响应状态无效", false));
    }
    if ret != "0" {
        return Err(AppError::new(
            &format!("{}_rejected", operation),
            format!("登录请求未成功（错误码 {}），请重新验证", ret),
            true,
        ));
    }
    Ok(())
}

fn find_string(root: &Value, keys: &[&str]) -> Option<String> {
    let mut queue = VecDeque::new();
    queue.push_back(root);
    let mut visited = 0usize;
    while let Some(node) = queue.pop_front() {
        visited += 1;
        if visited >= 2000 {
            break;
        }
        match node {
            Value::Object(map) => {
                for k in keys {
                    if let Some(s) = map
                        .get(*k)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        return Some(s.to_string());
                    }
                }
                for v in map.values() {
                    if v.is_object() || v.is_array() {
                        queue.push_back(v);
                    }
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    if v.is_object() || v.is_array() {
                        queue.push_back(v);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

pub fn signature(values: &BTreeMap<String, String>) -> String {
    let mut keys: Vec<&String> = values.keys().collect();
    keys.sort();
    let mut canonical = String::new();
    for key in keys {
        canonical.push_str(key);
        canonical.push('=');
        canonical.push_str(values.get(key).map(|s| s.as_str()).unwrap_or(""));
        canonical.push('&');
    }
    let upper: String = canonical.to_uppercase();
    let input = format!("{}{}", upper, SALT);
    hex::encode(sha1_digest(input.as_bytes()))
}

// --------------------------------------------------------- SHA-1 (RFC 3174)

pub(crate) fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

// ------------------------------------------ 1024-bit modular arithmetic (u32 limbs)

fn limbs_from_be_bytes(bytes: &[u8; 128]) -> [u32; 32] {
    let mut out = [0u32; 32];
    for i in 0..32 {
        let chunk = [
            bytes[i * 4],
            bytes[i * 4 + 1],
            bytes[i * 4 + 2],
            bytes[i * 4 + 3],
        ];
        out[31 - i] = u32::from_be_bytes(chunk);
    }
    out
}

fn limbs_to_be_bytes(limbs: &[u32; 32]) -> [u8; 128] {
    let mut out = [0u8; 128];
    for i in 0..32 {
        out[i * 4..i * 4 + 4].copy_from_slice(&limbs[31 - i].to_be_bytes());
    }
    out
}

fn modulus_limbs() -> [u32; 32] {
    let bytes = hex::decode(MODULUS_HEX).unwrap_or_default();
    let mut padded = [0u8; 128];
    if bytes.len() <= 128 {
        let offset = 128 - bytes.len();
        padded[offset..].copy_from_slice(&bytes);
    }
    limbs_from_be_bytes(&padded)
}

fn cmp33(a: &[u32; 33], b: &[u32; 33]) -> std::cmp::Ordering {
    for i in (0..33).rev() {
        if a[i] < b[i] {
            return std::cmp::Ordering::Less;
        }
        if a[i] > b[i] {
            return std::cmp::Ordering::Greater;
        }
    }
    std::cmp::Ordering::Equal
}

fn sub33(a: &mut [u32; 33], b: &[u32; 33]) {
    let mut borrow = 0i64;
    for i in 0..33 {
        let v = a[i] as i64 - b[i] as i64 - borrow;
        if v < 0 {
            a[i] = (v + (1i64 << 32)) as u32;
            borrow = 1;
        } else {
            a[i] = v as u32;
            borrow = 0;
        }
    }
}

fn mod_reduce(full: &[u32; 64], m: &[u32; 32]) -> [u32; 32] {
    let mut m33 = [0u32; 33];
    m33[..32].copy_from_slice(m);
    let mut r = [0u32; 33];
    for bit in (0..2048).rev() {
        let incoming = (full[bit / 32] >> (bit % 32)) & 1;
        let mut carry = incoming;
        for limb in r.iter_mut() {
            let next = *limb >> 31;
            *limb = (*limb << 1) | carry;
            carry = next;
        }
        if cmp33(&r, &m33) != std::cmp::Ordering::Less {
            sub33(&mut r, &m33);
        }
    }
    let mut out = [0u32; 32];
    out.copy_from_slice(&r[..32]);
    out
}

fn mod_mul(a: &[u32; 32], b: &[u32; 32], m: &[u32; 32]) -> [u32; 32] {
    let mut prod = [0u32; 64];
    for i in 0..32 {
        let mut carry = 0u64;
        for j in 0..32 {
            let cur = prod[i + j] as u64 + (a[i] as u64) * (b[j] as u64) + carry;
            prod[i + j] = (cur & 0xFFFF_FFFF) as u32;
            carry = cur >> 32;
        }
        let mut k = i + 32;
        while carry > 0 && k < 64 {
            let cur = prod[k] as u64 + carry;
            prod[k] = (cur & 0xFFFF_FFFF) as u32;
            carry = cur >> 32;
            k += 1;
        }
    }
    mod_reduce(&prod, m)
}

fn mod_pow_65537(base: &[u32; 32], m: &[u32; 32]) -> [u32; 32] {
    let mut result = [0u32; 32];
    result[0] = 1;
    let exp: u32 = 65537;
    for bit in (0..17).rev() {
        result = mod_mul(&result, &result, m);
        if (exp >> bit) & 1 == 1 {
            result = mod_mul(&result, base, m);
        }
    }
    result
}

pub fn encrypt_mobile(mobile: &str) -> Result<String, AppError> {
    let message = mobile.as_bytes();
    if message.is_empty() || message.len() > 117 {
        return Err(AppError::new("invalid_mobile", "手机号格式无效", true));
    }
    let mut block = [0u8; 128];
    block[0] = 0;
    block[1] = 2;
    for slot in block.iter_mut().take(128 - message.len() - 1).skip(2) {
        let mut v = 0u8;
        while v == 0 {
            v = OsRng.next_u32() as u8;
        }
        *slot = v;
    }
    block[128 - message.len() - 1] = 0;
    let start = 128 - message.len();
    block[start..].copy_from_slice(message);

    let value = limbs_from_be_bytes(&block);
    let m = modulus_limbs();
    let encrypted = mod_pow_65537(&value, &m);
    Ok(STANDARD.encode(limbs_to_be_bytes(&encrypted)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known_vector() {
        assert_eq!(
            hex::encode(sha1_digest(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex::encode(sha1_digest(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
    }

    #[test]
    fn rsa_mobile_shape_and_randomness() {
        let a = encrypt_mobile("+8613800138000").unwrap();
        let b = encrypt_mobile("+8613800138000").unwrap();
        assert_ne!(a, b, "PKCS#1 v1.5 padding must be fresh per call");
        let decoded = STANDARD.decode(a).unwrap();
        assert_eq!(decoded.len(), 128);
        // RSA result must be smaller than modulus.
        let m = limbs_to_be_bytes(&modulus_limbs());
        assert!(decoded.as_slice() < m.as_slice());
        assert_eq!(modulus_limbs().len(), 32);
    }

    #[test]
    fn passport_signature_sorted_uppercase() {
        let mut values = BTreeMap::new();
        values.insert("b".to_string(), "two".to_string());
        values.insert("a".to_string(), "One".to_string());
        let sig = signature(&values);
        assert_eq!(sig.len(), 40);
        assert!(sig
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(
            sig,
            super::signature(&BTreeMap::from([
                ("A".to_string(), "one".to_string()),
                ("B".to_string(), "TWO".to_string()),
            ]))
        );
    }
}
