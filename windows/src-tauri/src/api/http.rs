//! HTTP boundary for Ximalaya endpoints, ported from `XmlyHttp.kt` and `ServerClock.kt`.

use chrono::DateTime;
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_ENCODING, CONNECTION, CONTENT_LENGTH,
    CONTENT_TYPE, COOKIE, DATE, LOCATION, RETRY_AFTER,
};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::api::crypto;
use crate::error::AppError;
use crate::logging;
use crate::model::Credentials;

pub const SEARCH_ORIGIN: &str = "https://www.ximalaya.com";
pub const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_ATTEMPTS: usize = 3;
const MAX_DRIFT_MS: i64 = 24 * 60 * 60 * 1000;

static OFFSET_MS: AtomicI64 = AtomicI64::new(0);

pub fn local_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn server_now_ms() -> i64 {
    local_now_ms() + OFFSET_MS.load(Ordering::Relaxed)
}

pub fn server_now_secs() -> i64 {
    server_now_ms() / 1000
}

pub fn observe_millis(raw: i64) {
    if raw <= 0 {
        return;
    }
    let millis = if raw < 100_000_000_000 {
        raw * 1000
    } else {
        raw
    };
    let drift = millis - local_now_ms();
    if drift.abs() > MAX_DRIFT_MS || drift.abs() < 1000 {
        return;
    }
    OFFSET_MS.store(drift, Ordering::Relaxed);
}

pub fn observe_date_header(value: Option<&str>) {
    let Some(raw) = value else { return };
    if raw.trim().is_empty() {
        return;
    }
    if let Ok(parsed) = DateTime::parse_from_rfc2822(raw.trim()) {
        observe_millis(parsed.timestamp_millis());
    }
}

pub fn observe_payload(payload: &Value) {
    if let Some(obj) = payload.as_object() {
        let raw = match obj.get("timestamp") {
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
            _ => 0,
        };
        if raw != 0 {
            observe_millis(raw);
        }
    }
}

/// Server clock offset shared process-wide (`Date` header + `timestamp` field).
pub struct ServerClock;

impl ServerClock {
    pub fn now() -> i64 {
        server_now_ms()
    }
    pub fn now_secs() -> i64 {
        server_now_secs()
    }
    pub fn synced() -> bool {
        OFFSET_MS.load(Ordering::Relaxed) != 0
    }
    pub fn observe_millis(raw: i64) {
        observe_millis(raw);
    }
    pub fn observe_date_header(value: Option<&str>) {
        observe_date_header(value);
    }
    pub fn observe_payload(payload: &Value) {
        observe_payload(payload);
    }
}

#[derive(Clone)]
pub struct XmlyHttp {
    inner: Arc<HttpInner>,
}

struct HttpInner {
    client: reqwest::blocking::Client,
    search_origin: String,
    last_config_at_ms: AtomicI64,
}

const ACTIVITY_CONFIG_PATH: &str = "/lite-mobile/audi/func/v1/config";
const BASE_INFO_PATH: &str = "/fmobile-track/fmobile/track/v2/baseInfo";
const MIN_CONFIG_GAP_MS: i64 = 200;

/// True when an audio resolve / quota lookup failed transiently and a retry
/// can succeed. Definitive business refusals (copyright 5/403/726, login_required,
/// region_restricted, insufficient_quota) must never be retried in a loop.
pub fn is_transient_resolve_error(e: &AppError) -> bool {
    matches!(
        e.code.as_str(),
        "network" | "rate_limited" | "uncertain" | "invalid_json"
    ) || (e.code == "permission_denied" && e.message.contains("稍后重试"))
}

struct Outcome {
    status: u16,
    body: String,
    retry_after: Option<String>,
}

enum AttemptFail {
    Retryable,
    Transport,
    Fatal(AppError),
}

impl XmlyHttp {
    pub fn new() -> Result<Self, AppError> {
        Self::with_search_origin(SEARCH_ORIGIN)
    }

    pub fn with_search_origin(search_origin: &str) -> Result<Self, AppError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AppError::transient("network", format!("HTTP 客户端初始化失败: {}", e)))?;
        Ok(Self {
            inner: Arc::new(HttpInner {
                client,
                search_origin: search_origin.to_string(),
                last_config_at_ms: AtomicI64::new(0),
            }),
        })
    }

    pub fn default_client() -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default()
    }

    pub fn reset_connections(&self) {
        // Requests carry `Connection: close`; nothing stale is pooled for reuse.
    }

    pub fn get(
        &self,
        origin: &str,
        path: &str,
        query: &std::collections::BTreeMap<String, String>,
        credentials: Option<&Credentials>,
        signed: bool,
        read_only: bool,
        headers: &std::collections::BTreeMap<String, String>,
        response_limit: usize,
    ) -> Result<Value, AppError> {
        self.execute(
            Method::GET,
            origin,
            path,
            query,
            None,
            false,
            credentials,
            signed,
            read_only,
            headers,
            response_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn post_json(
        &self,
        origin: &str,
        path: &str,
        query: &std::collections::BTreeMap<String, String>,
        json: &Value,
        credentials: Option<&Credentials>,
        signed: bool,
        read_only: bool,
        headers: &std::collections::BTreeMap<String, String>,
        response_limit: usize,
    ) -> Result<Value, AppError> {
        let body = serde_json::to_string(json).map_err(|e| {
            AppError::new("invalid_encoding", format!("JSON 序列化失败: {}", e), true)
        })?;
        self.execute(
            Method::POST,
            origin,
            path,
            query,
            Some(body),
            false,
            credentials,
            signed,
            read_only,
            headers,
            response_limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn post_form(
        &self,
        origin: &str,
        path: &str,
        query: &std::collections::BTreeMap<String, String>,
        form: &std::collections::BTreeMap<String, String>,
        credentials: Option<&Credentials>,
        signed: bool,
        read_only: bool,
        headers: &std::collections::BTreeMap<String, String>,
        response_limit: usize,
    ) -> Result<Value, AppError> {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in form {
            serializer.append_pair(k, v);
        }
        let body = serializer.finish();
        self.execute(
            Method::POST,
            origin,
            path,
            query,
            Some(body),
            true,
            credentials,
            signed,
            read_only,
            headers,
            response_limit,
        )
    }

    /// Follows a media redirect manually to its final CDN URL (up to 4 hops),
    /// rewriting `http://` locations to `https://`.
    pub fn follow_redirect(&self, url: &str) -> String {
        let plain = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| self.inner.client.clone());
        let mut current = url.to_string();
        for _ in 0..4 {
            let response = plain
                .get(&current)
                .header("Range", "bytes=0-0")
                .header("Accept", "*/*")
                .header("Accept-Encoding", "identity")
                .header("Connection", "close")
                .send();
            let response = match response {
                Ok(r) => r,
                Err(_) => return current,
            };
            let status = response.status().as_u16();
            if !(300..=399).contains(&status) {
                return current;
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            drop(response);
            let Some(loc) = location else { return current };
            let next = if loc.starts_with("http://") || loc.starts_with("https://") {
                loc
            } else if let Ok(base) = url::Url::parse(&current) {
                base.join(&loc).map(|u| u.to_string()).unwrap_or(loc)
            } else {
                loc
            };
            current = if next.starts_with("http://") {
                next.replacen("http://", "https://", 1)
            } else {
                next
            };
        }
        current
    }

    #[allow(clippy::too_many_arguments)]
    fn execute(
        &self,
        method: Method,
        origin: &str,
        path: &str,
        query: &std::collections::BTreeMap<String, String>,
        body: Option<String>,
        form: bool,
        credentials: Option<&Credentials>,
        signed: bool,
        read_only: bool,
        headers: &std::collections::BTreeMap<String, String>,
        response_limit: usize,
    ) -> Result<Value, AppError> {
        if signed && credentials.is_none() {
            logging::warn(
                "http",
                &format!("{} {} skipped: signature requires login", method, path),
            );
            return Err(AppError::new("login_required", "签名请求需要登录", true));
        }
        let limit = if response_limit == 0 {
            MAX_RESPONSE_BYTES
        } else {
            response_limit
        };
        let started = Instant::now();
        let allow_anonymous_fallback =
            self.is_public_read(&method, origin, path) && credentials.is_some() && read_only;
        let mut current_creds = credentials;
        let mut anonymous_fallback_done = false;

        for attempt in 0..MAX_ATTEMPTS {
            self.await_cooldown(origin)?;
            let attempt_body = if !form && method == Method::POST && path == ACTIVITY_CONFIG_PATH {
                current_creds
                    .and_then(|c| self.build_config_body(c))
                    .or_else(|| body.clone())
            } else {
                body.clone()
            };
            if method == Method::POST && path == ACTIVITY_CONFIG_PATH {
                self.throttle_activity_config();
            }
            let sent = self.send_once(
                &method,
                origin,
                path,
                query,
                attempt_body.as_deref(),
                form,
                current_creds,
                signed && current_creds.is_some(),
                headers,
                limit,
            );
            let outcome = match sent {
                Ok(o) => o,
                Err(AttemptFail::Fatal(err)) => {
                    logging::warn(
                        "http",
                        &format!(
                            "{} {} failed code={} {}",
                            method, path, err.code, err.message
                        ),
                    );
                    return Err(err);
                }
                Err(kind) => {
                    if !read_only || attempt == MAX_ATTEMPTS - 1 {
                        let (code, msg) = if read_only {
                            match kind {
                                AttemptFail::Retryable => ("network", "喜马拉雅服务暂时不可用"),
                                _ => ("network", "网络连接超时或中断，请重试"),
                            }
                        } else {
                            ("uncertain", "请求结果未知，请核对后重试")
                        };
                        return Err(AppError::new(code, msg, false));
                    }
                    sleep_ms(if attempt == 0 { 500 } else { 1500 });
                    continue;
                }
            };
            match self.interpret(
                outcome,
                origin,
                method.as_str(),
                path,
                current_creds.is_some(),
                read_only,
            ) {
                Ok(payload) => {
                    let ret = payload
                        .get("ret")
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "0".into());
                    logging::info(
                        "http",
                        &format!(
                            "{} {} -> 200 ret={} {}ms",
                            method,
                            path,
                            ret,
                            started.elapsed().as_millis()
                        ),
                    );
                    return Ok(payload);
                }
                Err(AttemptFail::Retryable) => {
                    if !read_only || attempt == MAX_ATTEMPTS - 1 {
                        let (code, msg) = if read_only {
                            ("network", "喜马拉雅服务暂时不可用")
                        } else {
                            ("uncertain", "请求结果未知，请核对后重试")
                        };
                        return Err(AppError::new(code, msg, false));
                    }
                    sleep_ms(if attempt == 0 { 500 } else { 1500 });
                }
                Err(AttemptFail::Fatal(err)) => {
                    if allow_anonymous_fallback
                        && !anonymous_fallback_done
                        && matches!(err.code.as_str(), "login_expired" | "permission_denied")
                    {
                        anonymous_fallback_done = true;
                        current_creds = None;
                        logging::warn(
                            "http",
                            &format!(
                                "{} {} public read refused ({}); retrying anonymously",
                                method, path, err.code
                            ),
                        );
                        continue;
                    }
                    logging::warn(
                        "http",
                        &format!(
                            "{} {} failed code={} {}",
                            method, path, err.code, err.message
                        ),
                    );
                    return Err(err);
                }
                Err(AttemptFail::Transport) => {
                    if !read_only || attempt == MAX_ATTEMPTS - 1 {
                        let (code, msg) = if read_only {
                            ("network", "网络连接超时或中断，请重试")
                        } else {
                            ("uncertain", "请求结果未知，请核对后重试")
                        };
                        return Err(AppError::new(code, msg, false));
                    }
                    sleep_ms(if attempt == 0 { 500 } else { 1500 });
                }
            }
        }
        Err(AppError::transient("network", "请求失败"))
    }

    #[allow(clippy::too_many_arguments)]
    fn send_once(
        &self,
        method: &Method,
        origin: &str,
        path: &str,
        query: &std::collections::BTreeMap<String, String>,
        body: Option<&str>,
        form: bool,
        credentials: Option<&Credentials>,
        signed: bool,
        headers: &std::collections::BTreeMap<String, String>,
        limit: usize,
    ) -> Result<Outcome, AttemptFail> {
        let mut url = url::Url::parse(&format!("{}{}", origin, path))
            .map_err(|_| AttemptFail::Fatal(AppError::new("invalid_url", "接口地址无效", true)))?;
        if !query.is_empty() {
            let mut qp = url.query_pairs_mut();
            for (k, v) in query {
                qp.append_pair(k, v);
            }
            drop(qp);
        }

        let mut hm = HeaderMap::new();
        hm.insert(ACCEPT, HeaderValue::from_static("application/json"));
        hm.insert(CONNECTION, HeaderValue::from_static("close"));
        for (k, v) in headers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                hm.insert(name, val);
            }
        }
        if let Some(creds) = credentials {
            if let Ok(val) = HeaderValue::from_str(&creds.cookie()) {
                hm.insert(COOKIE, val);
            }
        }
        if signed {
            if let Some(creds) = credentials {
                let ticket = crypto::fresh_ticket(creds, None, None);
                if let Ok(val) = HeaderValue::from_str(&ticket) {
                    hm.insert(HeaderName::from_static("x-tk"), val);
                }
            }
        }
        if body.is_some() {
            hm.insert(
                CONTENT_TYPE,
                HeaderValue::from_static(if form {
                    "application/x-www-form-urlencoded"
                } else {
                    "application/json"
                }),
            );
        }
        // reqwest is compiled without gzip/brotli; never accept compressed bytes.
        hm.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));

        let mut req = self.inner.client.request(method.clone(), url).headers(hm);
        if let Some(b) = body {
            req = req.body(b.to_string());
        }
        let response = req.send().map_err(|_| AttemptFail::Transport)?;
        let status = response.status().as_u16();
        let headers_ref = response.headers();
        let date_header = headers_ref
            .get(DATE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let retry_after_header = headers_ref
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let content_length = headers_ref
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        if let Some(len) = content_length {
            if len > limit as u64 {
                return Err(AttemptFail::Fatal(AppError::new(
                    "response_too_large",
                    format!("响应超过 {} MiB 上限", limit / (1024 * 1024)),
                    false,
                )));
            }
        }
        let mut buf: Vec<u8> = Vec::new();
        let mut reader = response.take(limit as u64 + 1);
        reader
            .read_to_end(&mut buf)
            .map_err(|_| AttemptFail::Transport)?;
        if buf.len() > limit {
            return Err(AttemptFail::Fatal(AppError::new(
                "response_too_large",
                format!("响应超过 {} MiB 上限", limit / (1024 * 1024)),
                false,
            )));
        }
        observe_date_header(date_header.as_deref());
        let text = String::from_utf8_lossy(&buf).to_string();
        Ok(Outcome {
            status,
            body: text,
            retry_after: retry_after_header,
        })
    }

    fn is_public_read(&self, method: &Method, origin: &str, path: &str) -> bool {
        if *method != Method::GET || origin == self.inner.search_origin {
            return false;
        }
        if path == "/mobile/v1/album/track/v2"
            || path == "/mobile-album/album/detail"
            || path == "/mobile/v1/album/info"
        {
            return true;
        }
        // /mobile/track/<digits> and /lite-mobile/index/v1/(subPages|modules)/<digits>
        if let Some(rest) = path.strip_prefix("/mobile/track/") {
            return !rest.is_empty()
                && rest.bytes().all(|b| b.is_ascii_digit())
                && !rest.starts_with('0');
        }
        for p in [
            "/lite-mobile/index/v1/subPages/",
            "/lite-mobile/index/v1/modules/",
        ] {
            if let Some(rest) = path.strip_prefix(p) {
                return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
            }
        }
        false
    }

    fn build_config_body(&self, account: &Credentials) -> Option<String> {
        let mut params: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        params.insert("deviceId".into(), account.device_id.clone());
        params.insert("timestamp".into(), server_now_ms().to_string());
        params.insert("uid".into(), account.uid().to_string());
        let signature = crypto::activity_signature(&params);
        let mut body = serde_json::Map::new();
        for (k, v) in &params {
            if k != "uid" {
                body.insert(k.clone(), serde_json::json!(v));
            }
        }
        body.insert("signature".into(), serde_json::json!(signature));
        Some(Value::Object(body).to_string())
    }

    fn throttle_activity_config(&self) {
        let now = local_now_ms();
        let prev = self.inner.last_config_at_ms.load(Ordering::Relaxed);
        let gap = now - prev;
        if prev > 0 && (0..MIN_CONFIG_GAP_MS).contains(&gap) {
            sleep_ms((MIN_CONFIG_GAP_MS - gap) as u64);
        }
        self.inner
            .last_config_at_ms
            .store(local_now_ms(), Ordering::Relaxed);
    }

    fn interpret(
        &self,
        outcome: Outcome,
        origin: &str,
        method: &str,
        path: &str,
        _authenticated: bool,
        read_only: bool,
    ) -> Result<Value, AttemptFail> {
        let status = outcome.status;
        if status == 429 {
            let header_wait = retry_after_secs(outcome.retry_after.as_deref());
            let wait = header_wait.unwrap_or(15).min(30);
            self.set_cooldown(origin, wait);
            let reported = header_wait.unwrap_or(wait);
            return Err(AttemptFail::Fatal(
                AppError::new("rate_limited", "请求过于频繁，请稍后重试", true)
                    .with_retry_after(reported),
            ));
        }
        if status == 401 {
            return Err(AttemptFail::Fatal(AppError::new(
                "login_expired",
                "登录信息已失效，请重新登录",
                true,
            )));
        }
        if status == 403 {
            return Err(AttemptFail::Fatal(AppError::new(
                "permission_denied",
                "本次请求被拒绝，请稍后重试",
                true,
            )));
        }
        if (500..=599).contains(&status) {
            return Err(AttemptFail::Retryable);
        }
        if status != StatusCode::OK.as_u16() {
            let client_error = (400..500).contains(&status);
            return Err(AttemptFail::Fatal(AppError::new(
                if client_error { "rejected" } else { "protocol" },
                format!("接口返回 HTTP {}", status),
                client_error,
            )));
        }
        if outcome.body.is_empty() {
            return Err(AttemptFail::Fatal(AppError::new(
                "invalid_json",
                "接口响应为空",
                false,
            )));
        }
        let payload: Value = match serde_json::from_str::<Value>(&outcome.body) {
            Ok(v) if v.is_object() => v,
            _ => {
                return Err(AttemptFail::Fatal(AppError::new(
                    "invalid_json",
                    "接口返回无效 JSON",
                    false,
                )))
            }
        };
        observe_payload(&payload);
        let expected = if origin == self.inner.search_origin {
            "200"
        } else {
            "0"
        };
        let code = match payload.get("ret") {
            None => "0".to_string(),
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
        };
        if code != expected {
            if code == "500"
                && method == "GET"
                && origin == self.inner.search_origin
                && (path == "/revision/search" || path == "/revision/track/simple")
            {
                return Err(AttemptFail::Retryable);
            }
            if code == "927" && origin != self.inner.search_origin && path == BASE_INFO_PATH {
                return Err(AttemptFail::Fatal(AppError::new(
                    "region_restricted",
                    "所属地区暂时无版权",
                    true,
                )));
            }
            if code == "110"
                && origin != self.inner.search_origin
                && path.starts_with("/album-comment-mobile/")
                && path.contains("comment/list/query/")
            {
                return Err(AttemptFail::Fatal(AppError::new(
                    "reviews_unavailable",
                    "该专辑暂不支持评价",
                    true,
                )));
            }
            if code == "792" && (path.contains("subscribe") || path.contains("subscription")) {
                return Err(AttemptFail::Fatal(AppError::new(
                    "subscription_limit",
                    "订阅专辑数已达上限，请先取消部分订阅",
                    true,
                )));
            }
            if code == "924" && origin != self.inner.search_origin {
                return Err(AttemptFail::Fatal(AppError::new(
                    "content_removed",
                    "该内容已下架",
                    true,
                )));
            }
            if code == "-101" && payload.get("msg").and_then(|v| v.as_str()) == Some("请勿重复请求")
            {
                // Anti-replay guard on one call, not a domain-wide ban.
                if read_only {
                    return Err(AttemptFail::Retryable);
                }
                return Err(AttemptFail::Fatal(AppError::new(
                    "uncertain",
                    "请求结果未知，请核对后重试",
                    false,
                )));
            }
            let fatal = match code.as_str() {
                "429" => {
                    self.set_cooldown(origin, 30);
                    AppError::new("rate_limited", "请求过于频繁，请稍后重试", true).with_retry_after(30)
                }
                "401" => AppError::new("login_expired", "登录信息已失效，请重新登录", true),
                "5" | "403" | "726" => AppError::new(
                    "permission_denied",
                    "未获得本次请求的完整权限，请检查账号、听时和版权限制",
                    true,
                ),
                "4" | "-4" => AppError::new(
                    "rejected",
                    format!(
                        "喜马拉雅拒绝了请求（ret={}）：听时额度或设备状态异常，请到官方 App 核对后再试",
                        code
                    ),
                    true,
                ),
                "-400" => AppError::new(
                    "bad_timestamp",
                    "请求校验失败（设备时间与服务端偏差过大），请校准时间后重试",
                    true,
                ),
                "-1" | "-101" => {
                    if read_only {
                        return Err(AttemptFail::Retryable);
                    }
                    AppError::new("uncertain", "请求结果未知，请核对后重试", false)
                }
                _ => AppError::new(
                    "rejected",
                    format!("喜马拉雅拒绝了请求（ret={}）", code),
                    true,
                ),
            };
            return Err(AttemptFail::Fatal(fatal));
        }
        Ok(payload)
    }

    fn cooldowns(&self) -> &'static Mutex<HashMap<String, i64>> {
        // Keep a process-wide map so cooldowns apply across cloned client wrappers too.
        static COOLDOWNS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
        COOLDOWNS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn set_cooldown(&self, origin: &str, seconds: u64) {
        if let Ok(mut map) = self.cooldowns().lock() {
            map.insert(origin.to_string(), local_now_ms() + (seconds as i64) * 1000);
        }
    }

    fn await_cooldown(&self, origin: &str) -> Result<(), AppError> {
        let remaining_ms = {
            let Ok(mut map) = self.cooldowns().lock() else {
                return Ok(());
            };
            let now = local_now_ms();
            match map.get(origin).copied() {
                Some(until) if until > now => until - now,
                Some(_) => {
                    map.remove(origin);
                    return Ok(());
                }
                None => return Ok(()),
            }
        };
        let rem_secs = remaining_ms / 1000;
        if rem_secs > 2 {
            return Err(AppError::new(
                "rate_limited",
                format!("请求过于频繁，请 {} 秒后重试", rem_secs),
                true,
            )
            .with_retry_after(rem_secs as u64));
        }
        sleep_ms(remaining_ms.max(1) as u64);
        Ok(())
    }

    pub fn retry_after(value: Option<&str>) -> Option<Duration> {
        retry_after_secs(value).map(Duration::from_secs)
    }
}

impl Default for XmlyHttp {
    fn default() -> Self {
        Self::new().expect("reqwest blocking client")
    }
}

fn sleep_ms(ms: u64) {
    if ms > 0 {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

fn retry_after_secs(value: Option<&str>) -> Option<u64> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(secs) = raw.parse::<i64>() {
        return if secs >= 0 { Some(secs as u64) } else { None };
    }
    if let Ok(date) = DateTime::parse_from_rfc2822(raw) {
        let diff_ms = date.timestamp_millis() - local_now_ms();
        if diff_ms >= 0 {
            return Some((diff_ms as u64) / 1000);
        }
    }
    None
}

pub fn host_of(origin: &str) -> &str {
    origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
        .unwrap_or(origin)
        .split('/')
        .next()
        .unwrap_or("")
}

#[cfg(test)]
mod transient_tests {
    use super::*;

    #[test]
    fn transient_vs_definitive_resolve_errors() {
        assert!(is_transient_resolve_error(&AppError::new(
            "network",
            "请求失败或超时",
            false
        )));
        assert!(is_transient_resolve_error(&AppError::new(
            "rate_limited",
            "请求过于频繁",
            true
        )));
        assert!(is_transient_resolve_error(&AppError::new(
            "permission_denied",
            "本次请求被拒绝，请稍后重试",
            true
        )));
        assert!(!is_transient_resolve_error(&AppError::new(
            "permission_denied",
            "未获得本次请求的完整权限，请检查账号、听时和版权限制",
            true
        )));
        assert!(!is_transient_resolve_error(&AppError::new(
            "region_restricted",
            "所属地区暂时无版权",
            true
        )));
        assert!(!is_transient_resolve_error(&AppError::new(
            "login_expired",
            "登录信息已失效",
            true
        )));
    }

    #[test]
    fn public_read_whitelist_only_get_catalogue() {
        let http = XmlyHttp::new().unwrap();
        assert!(http.is_public_read(
            &Method::GET,
            "https://mobile.ximalaya.com",
            "/mobile/track/123456"
        ));
        assert!(http.is_public_read(
            &Method::GET,
            "https://mobile.ximalaya.com",
            "/mobile/v1/album/track/v2"
        ));
        assert!(!http.is_public_read(
            &Method::GET,
            "https://mobile.ximalaya.com",
            "/fmobile-track/fmobile/track/v2/baseInfo"
        ));
        assert!(!http.is_public_read(
            &Method::POST,
            "https://mobile.ximalaya.com",
            "/mobile/v1/album/track/v2"
        ));
        assert!(!http.is_public_read(
            &Method::GET,
            "https://www.ximalaya.com",
            "/mobile/track/123456"
        ));
    }
}
