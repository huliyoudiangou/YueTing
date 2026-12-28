//! Core account-scoped client, catalogue, resolve, and listening-time billing.

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use super::crypto;
use super::http::{self, XmlyHttp, MAX_RESPONSE_BYTES};
use crate::error::AppError;
use crate::logging;
use crate::model::{
    cover_url_from, media_uri, xmly_identifier, Album, AlbumPage, Credentials, Quota,
    ResolvedAudio, SearchPage, Track,
};

pub const MOBILE: &str = "https://mobile.ximalaya.com";
pub const WEB: &str = "https://www.ximalaya.com";
pub const COLLECTOR: &str = "https://xdcs-collector.ximalaya.com";
pub const WELFARE: &str = "https://m.ximalaya.com";
pub const PAID: &str = "https://mpaywsa.ximalaya.com";
pub const CACHED_ALBUM: &str = "https://mobwsa.ximalaya.com";
pub const MAX_COMMENT_PAGE_SIZE: i32 = 30;
pub const PARALLEL_PAGE_FETCH: i32 = 4;
pub const XMLY_ALBUM_PAGE_SIZE: i32 = 200;
pub const ANONYMOUS: &str = "anonymous";
pub const MAIN_APP_UA: &str = "ting_v9.4.32_c5(CFNetwork, iOS)";
pub const ANONYMOUS_MAIN_APP_COOKIE: &str = "1&_device=android&a1b2c3d4-e5f6-4789-abcd-ef0123456789&9.4.32; channel=and-d10; impl=com.ximalaya.ting.android; appid=1463";
pub const PAID_HINT: &str = "未获得付费声音的完整权限；如官方极速版可正常播放，请截图反馈";
pub const QUALITIES: [&str; 5] = ["m4a_128", "m4a_64", "mp3_64", "mp3_32", "m4a_24"];

/// Balance cap accepted by `baseInfo` (`MAX_USAGE_SECONDS` in Audio.kt).
const BASEINFO_MAX_USAGE_SECONDS: i64 = 86_400;

pub(crate) fn lock_mutex<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn activity_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub(crate) fn json_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

pub(crate) fn json_i64(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|d| d as i64)),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

pub(crate) fn nonneg_int(v: Option<&Value>) -> Option<i32> {
    let text = match v {
        None | Some(Value::Null) => return None,
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return None,
    };
    let n: i64 = text.parse().ok()?;
    if (0..=i32::MAX as i64).contains(&n) {
        Some(n as i32)
    } else {
        None
    }
}

pub(crate) fn xmly_positive(v: Option<&Value>) -> Option<i32> {
    let text = match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.to_string(),
        _ => return None,
    };
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = text.parse().ok()?;
    if (1..=i32::MAX as i64).contains(&n) {
        Some(n as i32)
    } else {
        None
    }
}

pub(crate) fn query_map(pairs: &[(&str, String)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

pub(crate) fn paging_check(page: i32, page_size: i32, max_page_size: i32) -> Result<(), AppError> {
    if page < 1 || page > 10000 || page_size < 1 || page_size > max_page_size {
        return Err(AppError::new(
            "invalid_page",
            format!("页码范围为 1..10000，每页 1..{}", max_page_size),
            true,
        ));
    }
    Ok(())
}

fn total_number(v: Option<&Value>, message: &str) -> Result<i32, AppError> {
    let num: f64 = match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(f64::NAN),
        _ => f64::NAN,
    };
    if !num.is_finite() || num < 0.0 || num != num.floor() {
        return Err(AppError::new("invalid_page", message, false));
    }
    Ok(if num > i32::MAX as f64 {
        i32::MAX
    } else {
        num as i32
    })
}

fn str_field(raw: &Map<String, Value>, keys: &[&str]) -> String {
    for k in keys {
        if let Some(v) = raw.get(*k) {
            if !v.is_null() {
                return json_text(Some(v));
            }
        }
    }
    String::new()
}

/// Parses a `Track` from a Ximalaya API object.
pub fn track_from_api(value: &Value, album_id_hint: &str) -> Option<Track> {
    let raw = value.as_object()?;
    let id_raw = str_field(raw, &["trackId", "id"]);
    if id_raw.is_empty() {
        return None;
    }
    let number = xmly_identifier(&id_raw).ok()?;
    let album_src = if !album_id_hint.trim().is_empty() {
        album_id_hint.to_string()
    } else {
        str_field(raw, &["albumId", "album_id"])
    };
    let album_id = if album_src.is_empty() {
        String::new()
    } else {
        xmly_identifier(&album_src).ok()?
    };
    let duration = raw.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let is_paid = raw
        .get("isPaid")
        .and_then(|v| v.as_bool())
        .or_else(|| raw.get("is_paid").and_then(|v| v.as_bool()));
    Some(Track {
        id: format!("xmly:{}", number),
        number,
        title: str_field(raw, &["title"]),
        artist: str_field(raw, &["nickname"]),
        album: str_field(raw, &["albumTitle", "album_title"]),
        album_id,
        duration,
        order_no: xmly_positive(
            raw.get("orderNo")
                .or_else(|| raw.get("orderNum"))
                .or_else(|| raw.get("order_no")),
        ),
        episode: xmly_positive(raw.get("episode")),
        is_paid,
        is_authorized: raw.get("isAuthorized").and_then(|v| v.as_bool()),
        cover_url: cover_url_from(value),
        intro: str_field(raw, &["intro"]),
    })
}

/// Parses an `Album` from a Ximalaya API object; `raw` holds the full map so
/// sidecar metadata fields such as `categoryTitle`/`createdAt` remain available.
pub fn album_from_api(value: &Value, fallback_id: &str) -> Option<Album> {
    let raw = value.as_object()?;
    let id_src = {
        let from_map = str_field(raw, &["albumId", "id"]);
        if from_map.is_empty() {
            fallback_id.to_string()
        } else {
            from_map
        }
    };
    let id = xmly_identifier(&id_src).ok()?;
    let total = [
        "total",
        "totalCount",
        "trackCount",
        "tracksCounts",
        "tracks",
    ]
    .iter()
    .find_map(|k| json_i64(raw.get(*k)))
    .unwrap_or(0)
    .max(0) as i32;
    Some(Album {
        id,
        title: str_field(raw, &["albumTitle", "album_title", "title"]),
        artist: str_field(raw, &["nickname", "artist"]),
        intro: str_field(raw, &["intro", "albumIntro"]),
        cover_url: cover_url_from(value),
        total,
        raw: Value::Object(raw.clone()),
    })
}

pub(crate) fn comment_from_api(value: &Value, depth: u8) -> Option<Value> {
    if depth > 5 {
        return None;
    }
    let raw = value.as_object()?;
    let content = raw
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if content.is_empty() {
        return None;
    }
    let replies: Vec<Value> = raw
        .get("replies")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|r| comment_from_api(r, depth + 1))
                .collect()
        })
        .unwrap_or_default();
    let avatar = raw
        .get("smallHeader")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let avatar_url = if avatar.is_empty() {
        Value::Null
    } else if avatar.starts_with("//") {
        json!(format!("https:{}", avatar))
    } else if avatar.starts_with("https://") {
        json!(avatar)
    } else {
        Value::Null
    };
    let id = match raw.get("id") {
        Some(v) if !v.is_null() => json_text(Some(v)),
        _ => String::new(),
    };
    let uid = match raw.get("uid") {
        Some(Value::Null) | None => String::new(),
        Some(v) => json_text(Some(v)),
    };
    Some(json!({
        "id": id,
        "uid": uid,
        "nickname": raw.get("nickname").and_then(|v| v.as_str()).unwrap_or(""),
        "avatarUrl": avatar_url,
        "content": content,
        "createdAt": json_text(raw.get("createAt")),
        "likes": json_i64(raw.get("likes")).unwrap_or(0),
        "replyCount": json_i64(raw.get("replyCount")).unwrap_or(0),
        "replies": replies,
    }))
}

pub fn origin_headers(origin: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if origin == COLLECTOR {
        m.insert(
            "User-Agent".to_string(),
            "ting_3.4.10.3(Android,30)".to_string(),
        );
        m.insert("Accept".to_string(), "*/*".to_string());
    }
    m
}

pub(crate) struct Cache {
    pub(crate) albums: HashMap<String, Album>,
    pub(crate) order: VecDeque<String>,
    pub(crate) desc_flags: HashMap<String, bool>,
    pub(crate) detail_maps: HashMap<String, Map<String, Value>>,
}

pub(crate) struct Inner {
    pub(crate) http: XmlyHttp,
    pub(crate) credentials: Option<Credentials>,
    pub(crate) mobile: String,
    pub(crate) search_origin: String,
    pub(crate) collector: String,
    pub(crate) cache: Mutex<Cache>,
}

#[derive(Clone)]
pub struct XmlyClient {
    pub(crate) inner: Arc<Inner>,
}

impl XmlyClient {
    pub fn new(credentials: Option<Credentials>) -> Result<Self, AppError> {
        let http = XmlyHttp::new()?;
        Ok(Self::with_http_and_origin(
            credentials,
            http,
            MOBILE,
            WEB,
            COLLECTOR,
        ))
    }

    pub fn with_http(credentials: Option<Credentials>, http: XmlyHttp) -> Self {
        Self::with_http_and_origin(credentials, http, MOBILE, WEB, COLLECTOR)
    }

    pub fn with_http_and_origin(
        credentials: Option<Credentials>,
        http: XmlyHttp,
        mobile: &str,
        search_origin: &str,
        collector: &str,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                http,
                credentials,
                mobile: mobile.to_string(),
                search_origin: search_origin.to_string(),
                collector: collector.to_string(),
                cache: Mutex::new(Cache {
                    albums: HashMap::new(),
                    order: VecDeque::new(),
                    desc_flags: HashMap::new(),
                    detail_maps: HashMap::new(),
                }),
            }),
        }
    }

    pub fn anonymous() -> Self {
        match Self::new(None) {
            Ok(c) => c,
            Err(_) => Self::with_http(None, XmlyHttp::default()),
        }
    }

    pub fn http(&self) -> XmlyHttp {
        self.inner.http.clone()
    }

    pub(crate) fn collector_origin(&self) -> String {
        self.inner.collector.clone()
    }

    pub(crate) fn mobile_origin(&self) -> String {
        self.inner.mobile.clone()
    }

    pub(crate) fn search_origin(&self) -> String {
        self.inner.search_origin.clone()
    }

    pub fn credentials(&self) -> Option<Credentials> {
        self.inner.credentials.clone()
    }

    pub fn identity(&self) -> String {
        self.inner
            .credentials
            .as_ref()
            .map(|c| c.identity())
            .unwrap_or_else(|| ANONYMOUS.to_string())
    }

    pub fn uid(&self) -> Option<String> {
        self.inner.credentials.as_ref().map(|c| c.uid().to_string())
    }

    pub fn cookie(&self) -> Option<String> {
        self.inner.credentials.as_ref().map(|c| c.cookie())
    }

    pub fn account_available(&self) -> bool {
        self.inner.credentials.is_some()
    }

    pub(crate) fn account_tag(&self) -> String {
        self.uid()
            .map(|u| format!("uid={}", u))
            .unwrap_or_else(|| "anonymous".to_string())
    }

    pub fn main_app_cookie(&self) -> Option<String> {
        self.inner.credentials.as_ref().map(|c| {
            format!(
                "1&_token={}; 1&_device=android&{}&9.5.1; channel=and-d10; impl=com.ximalaya.ting.android; appid=1463",
                c.token, c.device_id
            )
        })
    }

    pub fn context(&self) -> Result<BTreeMap<String, String>, AppError> {
        let account = self
            .inner
            .credentials
            .as_ref()
            .ok_or_else(|| AppError::new("login_required", "历史同步需要登录", true))?;
        let token_secret = account.token.split_once('&').map(|(_, t)| t).unwrap_or("");
        Ok(query_map(&[
            ("uid", account.uid().to_string()),
            ("token", token_secret.to_string()),
            ("device", "android".to_string()),
            ("deviceId", account.device_id.clone()),
            ("version", "3.4.10".to_string()),
            ("channel", "and-f5".to_string()),
            ("impl", "com.ximalaya.ting.lite".to_string()),
        ]))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn request(
        &self,
        method: &str,
        origin: &str,
        path: &str,
        query: &BTreeMap<String, String>,
        form: Option<&BTreeMap<String, String>>,
        json: Option<&Value>,
        account: bool,
        read_only: bool,
        signed: bool,
        headers: &BTreeMap<String, String>,
    ) -> Result<Value, AppError> {
        let bound = if account {
            self.inner.credentials.as_ref()
        } else {
            None
        };
        if account && bound.is_none() {
            return Err(AppError::new("login_required", "请先登录", true));
        }
        let mut merged = origin_headers(origin);
        for (k, v) in headers {
            merged.insert(k.clone(), v.clone());
        }
        let limit = if origin == self.inner.collector {
            8 * 1024 * 1024
        } else {
            MAX_RESPONSE_BYTES
        };
        if method.eq_ignore_ascii_case("GET") {
            self.inner.http.get(
                origin, path, query, bound, signed, read_only, &merged, limit,
            )
        } else if let Some(f) = form {
            self.inner.http.post_form(
                origin, path, query, f, bound, signed, read_only, &merged, limit,
            )
        } else {
            let empty = json!({});
            let payload = json.unwrap_or(&empty);
            // postJson in Kotlin is not signed here unless explicitly requested; `http.post_json` supports signed.
            if signed {
                self.inner.http.post_json(
                    origin, path, query, payload, bound, true, read_only, &merged, limit,
                )
            } else {
                self.inner.http.post_json(
                    origin, path, query, payload, bound, false, read_only, &merged, limit,
                )
            }
        }
    }

    pub(crate) fn req_get(
        &self,
        origin: &str,
        path: &str,
        query: &BTreeMap<String, String>,
        account: bool,
        read_only: bool,
        signed: bool,
    ) -> Result<Value, AppError> {
        self.request(
            "GET",
            origin,
            path,
            query,
            None,
            None,
            account,
            read_only,
            signed,
            &BTreeMap::new(),
        )
    }

    pub(crate) fn req_get_headers(
        &self,
        origin: &str,
        path: &str,
        query: &BTreeMap<String, String>,
        account: bool,
        headers: &BTreeMap<String, String>,
    ) -> Result<Value, AppError> {
        self.request(
            "GET", origin, path, query, None, None, account, true, false, headers,
        )
    }

    pub(crate) fn req_post_form(
        &self,
        origin: &str,
        path: &str,
        form: &BTreeMap<String, String>,
        read_only: bool,
        signed: bool,
    ) -> Result<Value, AppError> {
        self.request(
            "POST",
            origin,
            path,
            &BTreeMap::new(),
            Some(form),
            None,
            true,
            read_only,
            signed,
            &BTreeMap::new(),
        )
    }

    pub fn get_mobile(
        &self,
        path: &str,
        query: &BTreeMap<String, String>,
    ) -> Result<Value, AppError> {
        self.inner.http.get(
            &self.inner.mobile,
            path,
            query,
            None,
            false,
            true,
            &BTreeMap::new(),
            MAX_RESPONSE_BYTES,
        )
    }

    pub fn skip_segment(&self, album_id: &str) -> Result<Value, AppError> {
        let id = xmly_identifier(album_id)?;
        let cookie = self
            .main_app_cookie()
            .unwrap_or_else(|| ANONYMOUS_MAIN_APP_COOKIE.to_string());
        let headers = query_map(&[("User-Agent", MAIN_APP_UA.to_string()), ("Cookie", cookie)]);
        let payload = self.inner.http.get(
            &self.inner.mobile,
            &format!(
                "/mobile-settings/v1/skipsegment/get/{}",
                http::server_now_ms()
            ),
            &query_map(&[
                ("albumId", id.clone()),
                ("isShowRecommend", "true".to_string()),
            ]),
            None,
            false,
            true,
            &headers,
            MAX_RESPONSE_BYTES,
        )?;
        let Some(data) = payload.get("data").and_then(|v| v.as_object()) else {
            return Ok(Value::Null);
        };
        let head_ms = nonneg_int(data.get("headSkip")).unwrap_or(0);
        let tail_ms = nonneg_int(data.get("tailSkip")).unwrap_or(0);
        let rec = data.get("recommendSkip").and_then(|v| v.as_object());
        let has_recommend = rec
            .and_then(|r| r.get("recommend"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let rec_head = rec
            .and_then(|r| nonneg_int(r.get("recommendHeadSkip")))
            .unwrap_or(0);
        // Key name in upstream protocol is literally `recommendHeadTail`.
        let rec_tail = rec
            .and_then(|r| nonneg_int(r.get("recommendHeadTail")))
            .unwrap_or(0);
        let eff_head = if has_recommend && rec_head > 0 {
            rec_head
        } else {
            head_ms
        };
        let eff_tail = if has_recommend && rec_tail > 0 {
            rec_tail
        } else {
            tail_ms
        };
        Ok(json!({
            "albumId": id,
            "headMs": head_ms,
            "tailMs": tail_ms,
            "recommendHeadMs": rec_head,
            "recommendTailMs": rec_tail,
            "hasRecommend": has_recommend,
            "effectiveHeadMs": eff_head,
            "effectiveTailMs": eff_tail,
            "hasAnySkip": eff_head > 0 || eff_tail > 0,
        }))
    }

    // -------------------------------------------------------------- catalogue

    pub fn search(
        &self,
        query: &str,
        kind: &str,
        page: i32,
        page_size: i32,
    ) -> Result<SearchPage, AppError> {
        if query.trim().is_empty()
            || query.chars().count() > 200
            || (kind != "track" && kind != "album")
        {
            return Err(AppError::new(
                "invalid_search",
                "请输入 1..200 字的关键词",
                true,
            ));
        }
        paging_check(page, page_size, 50)?;
        let q = query_map(&[
            ("kw", query.trim().to_string()),
            ("core", kind.to_string()),
            ("page", page.to_string()),
            ("rows", page_size.to_string()),
            ("device", "iPhone".to_string()),
            ("condition", "relation".to_string()),
            ("spellchecker", "true".to_string()),
        ]);
        let payload = self.req_get(
            &self.inner.search_origin,
            "/revision/search",
            &q,
            false,
            true,
            false,
        )?;
        let values = payload
            .get("data")
            .and_then(|v| v.get("result"))
            .and_then(|v| v.get("response"))
            .and_then(|v| v.as_object())
            .ok_or_else(|| AppError::new("invalid_catalogue", "搜索结果无效", false))?;
        let docs = values
            .get("docs")
            .and_then(|v| v.as_array())
            .ok_or_else(|| AppError::new("invalid_catalogue", "搜索结果无效", false))?;
        let mut tracks = Vec::new();
        let mut found = Vec::new();
        for raw in docs.iter().take(page_size.max(0) as usize) {
            let Some(obj) = raw.as_object() else { continue };
            let map_val = Value::Object(obj.clone());
            if kind == "album" {
                let id_val = str_field(obj, &["albumId", "id"]);
                if id_val.is_empty() {
                    continue;
                }
                let Ok(id) = xmly_identifier(&id_val) else {
                    continue;
                };
                if let Some(album) = album_from_api(&map_val, &id) {
                    found.push(album);
                }
            } else if let Some(t) = track_from_api(&map_val, "") {
                tracks.push(t);
            }
        }
        let total = nonneg_int(values.get("numFound")).unwrap_or(docs.len() as i32);
        Ok(SearchPage {
            tracks,
            albums: found,
            page,
            page_size,
            total,
            kind: kind.to_string(),
        })
    }

    pub fn search_default(&self, query: &str) -> Result<SearchPage, AppError> {
        self.search(query, "track", 1, 20)
    }

    pub fn album(
        &self,
        album_id: &str,
        page: i32,
        page_size: i32,
        ascending: bool,
    ) -> Result<AlbumPage, AppError> {
        let number = xmly_identifier(album_id)?;
        paging_check(page, page_size, XMLY_ALBUM_PAGE_SIZE)?;
        let default_desc = self.album_default_descending(&number);
        let q = query_map(&[
            ("albumId", number.clone()),
            ("pageId", page.to_string()),
            ("pageSize", page_size.to_string()),
            ("isAsc", (ascending != default_desc).to_string()),
            ("device", "android".to_string()),
            ("isQueryInvitationBrand", "true".to_string()),
        ]);
        let payload = self.req_get(
            &self.inner.mobile,
            "/mobile/v1/album/track/v2",
            &q,
            false,
            true,
            false,
        )?;
        let data = payload
            .get("data")
            .and_then(|v| v.as_object())
            .ok_or_else(|| AppError::new("invalid_catalogue", "专辑列表无效", false))?;
        let total = total_number(data.get("totalCount"), "专辑分页总数无效")?;
        let list = data
            .get("list")
            .and_then(|v| v.as_array())
            .ok_or_else(|| AppError::new("invalid_catalogue", "专辑列表无效", false))?;
        if data.contains_key("pageId") && total_number(data.get("pageId"), "专辑分页无效")? != page
        {
            return Err(AppError::new("invalid_catalogue", "专辑分页无效", false));
        }
        if data.contains_key("pageSize")
            && total_number(data.get("pageSize"), "专辑分页无效")? != page_size
        {
            return Err(AppError::new("invalid_catalogue", "专辑分页无效", false));
        }
        let expected = (total - (page - 1) * page_size).clamp(0, page_size);
        if list.len() as i32 > page_size || (list.is_empty() && expected > 0) {
            return Err(AppError::new(
                "incomplete_catalogue",
                "专辑分页不完整，请刷新重试",
                false,
            ));
        }
        if let Some(v) = payload
            .get("album")
            .and_then(|a| a.get("albumId"))
            .filter(|v| !v.is_null())
        {
            if xmly_identifier(&json_text(Some(v)))? != number {
                return Err(AppError::new("id_mismatch", "专辑信息不匹配", false));
            }
        }
        if let Some(v) = data.get("albumId").filter(|v| !v.is_null()) {
            if xmly_identifier(&json_text(Some(v)))? != number {
                return Err(AppError::new("id_mismatch", "专辑信息不匹配", false));
            }
        }
        let mut seen = HashSet::new();
        let mut tracks = Vec::new();
        for (index, raw) in list.iter().enumerate() {
            let map = raw
                .as_object()
                .ok_or_else(|| AppError::new("invalid_catalogue", "专辑声音信息无效", false))?;
            for key in ["albumId", "album_id"] {
                if let Some(value) = map.get(key).filter(|v| !v.is_null()) {
                    if xmly_identifier(&json_text(Some(value)))? != number {
                        return Err(AppError::new(
                            "id_mismatch",
                            "专辑包含其他专辑的声音",
                            false,
                        ));
                    }
                }
            }
            let id_text = str_field(map, &["trackId", "id"]);
            let id = xmly_identifier(&id_text)?;
            if !seen.insert(id) {
                return Err(AppError::new(
                    "duplicate_page",
                    "专辑声音重复，请刷新重试",
                    false,
                ));
            }
            let _order = album_order(map);
            let position = (page - 1) * page_size + index as i32 + 1;
            let official = if ascending {
                Some(position)
            } else if total > 0 {
                Some(total - position + 1)
            } else {
                None
            };
            if let Some(mut t) = track_from_api(&Value::Object(map.clone()), &number) {
                if let Some(pos) = official {
                    t.order_no = Some(pos);
                }
                tracks.push(t);
            }
        }

        let mut merged: Map<String, Value> = match payload.get("album").and_then(|v| v.as_object())
        {
            Some(obj) => obj.clone(),
            None => data.clone(),
        };
        let detail_cached = lock_mutex(&self.inner.cache)
            .detail_maps
            .get(&number)
            .cloned();
        let detail_map = match detail_cached {
            Some(m) => m,
            None => {
                let fresh = self.album_detail(&number);
                if !fresh.is_empty() {
                    lock_mutex(&self.inner.cache)
                        .detail_maps
                        .insert(number.clone(), fresh.clone());
                }
                fresh
            }
        };
        for (k, v) in detail_map {
            merged.insert(k, v);
        }
        let mut album = album_from_api(&Value::Object(merged), &number).unwrap_or_else(|| Album {
            id: number.clone(),
            ..Default::default()
        });
        album.total = total;
        if album.title.is_empty() {
            if let Some(from_track) = tracks.iter().map(|t| &t.album).find(|s| !s.is_empty()) {
                album.title = from_track.clone();
            }
        }
        {
            let mut cache = lock_mutex(&self.inner.cache);
            if !cache.albums.contains_key(&number) {
                cache.order.push_back(number.clone());
            }
            cache.albums.insert(number.clone(), album.clone());
            while cache.order.len() > 512 {
                if let Some(old) = cache.order.pop_front() {
                    cache.albums.remove(&old);
                } else {
                    break;
                }
            }
        }
        Ok(AlbumPage {
            album,
            tracks,
            page,
            page_size,
            total,
        })
    }

    pub fn album_default(&self, album_id: &str, page: i32) -> Result<AlbumPage, AppError> {
        self.album(album_id, page, XMLY_ALBUM_PAGE_SIZE, true)
    }

    pub fn album_page_with(
        &self,
        album_id: &str,
        track_id: &str,
        hint_ordinal: Option<i32>,
        max_pages: i32,
    ) -> Result<Option<AlbumPage>, AppError> {
        let raw_num = track_id.strip_prefix("xmly:").unwrap_or(track_id);
        let wanted = format!("xmly:{}", raw_num);
        let holds = |data: &AlbumPage| data.tracks.iter().any(|t| t.id == wanted);
        let max_pages = if max_pages <= 0 { 60 } else { max_pages };

        if let Some(hint) = hint_ordinal.filter(|h| *h > 0) {
            let candidate = (hint - 1) / XMLY_ALBUM_PAGE_SIZE + 1;
            if candidate <= max_pages {
                if let Ok(data) = self.album_default(album_id, candidate) {
                    if holds(&data) {
                        return Ok(Some(data));
                    }
                }
            }
        }
        let first = self.album_default(album_id, 1)?;
        if holds(&first) {
            return Ok(Some(first));
        }
        let stride = first.page_size.max(1);
        let pages = ((first.total + stride - 1) / stride).clamp(1, max_pages);
        let mut page = 2;
        while page <= pages {
            let end = (page + PARALLEL_PAGE_FETCH).min(pages + 1);
            let mut batch_results = Vec::new();
            for index in page..end {
                batch_results.push(self.album_default(album_id, index).ok());
            }
            if let Some(found) = batch_results.into_iter().flatten().find(|d| holds(d)) {
                return Ok(Some(found));
            }
            page = end;
        }
        Ok(None)
    }

    pub fn album_track_count(&self, album_id: &str) -> i32 {
        let Ok(id) = xmly_identifier(album_id) else {
            return 0;
        };
        let q = query_map(&[
            ("albumId", id),
            ("pageId", "1".to_string()),
            ("pageSize", "1".to_string()),
            ("isAsc", "true".to_string()),
            ("device", "android".to_string()),
        ]);
        let Ok(payload) = self.req_get(
            &self.inner.mobile,
            "/mobile/v1/album/track/v2",
            &q,
            false,
            true,
            false,
        ) else {
            return 0;
        };
        json_i64(payload.get("data").and_then(|d| d.get("totalCount"))).unwrap_or(0) as i32
    }

    /// Whether the album defaults to descending order on Ximalaya (`isRecordDesc`).
    fn album_default_descending(&self, number: &str) -> bool {
        if let Some(flag) = lock_mutex(&self.inner.cache).desc_flags.get(number) {
            return *flag;
        }
        let q = query_map(&[
            ("albumId", number.to_string()),
            ("device", "android".to_string()),
        ]);
        let flag = self
            .req_get(
                &self.inner.mobile,
                "/mobile/v1/album/info",
                &q,
                false,
                true,
                false,
            )
            .ok()
            .and_then(|payload| {
                fn parse_flag(v: Option<&Value>) -> Option<bool> {
                    match v {
                        Some(Value::Bool(b)) => Some(*b),
                        Some(Value::Number(n)) => Some(n.as_i64().unwrap_or(0) != 0),
                        Some(Value::String(s)) => match s.trim().to_lowercase().as_str() {
                            "true" | "1" => Some(true),
                            "false" | "0" => Some(false),
                            _ => None,
                        },
                        _ => None,
                    }
                }
                parse_flag(payload.get("isRecordDesc"))
                    .or_else(|| parse_flag(payload.get("data").and_then(|d| d.get("isRecordDesc"))))
            })
            .unwrap_or(false);
        lock_mutex(&self.inner.cache)
            .desc_flags
            .insert(number.to_string(), flag);
        flag
    }

    fn album_detail(&self, album: &str) -> Map<String, Value> {
        let q = query_map(&[
            ("albumId", album.to_string()),
            ("device", "android".to_string()),
        ]);
        let Ok(payload) = self.req_get(
            &self.inner.mobile,
            "/mobile-album/album/detail",
            &q,
            false,
            true,
            false,
        ) else {
            return Map::new();
        };
        let Some(data) = payload.get("data").and_then(|v| v.as_object()) else {
            return Map::new();
        };
        let Some(info) = data.get("album").and_then(|v| v.as_object()) else {
            return Map::new();
        };
        let mut plain = info.clone();
        if let Some(user) = data.get("user").and_then(|v| v.as_object()) {
            if let Some(n) = user.get("nickname").and_then(|v| v.as_str()) {
                plain.insert("nickname".to_string(), json!(n));
            }
            if let Some(a) = user.get("avatar").and_then(|v| v.as_str()) {
                plain.insert("avatar".to_string(), json!(a));
            }
        }
        if let Some(detail) = data.get("detail").and_then(|v| v.as_object()) {
            if let Some(intro) = detail
                .get("intro")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                plain.insert("intro".to_string(), json!(intro));
            }
        }
        if let Some(title) = plain
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
        {
            plain.insert("albumTitle".to_string(), json!(title));
        }
        plain
    }

    // ------------------------------------------------------------------ track

    pub fn track(&self, number: &str) -> Result<Track, AppError> {
        let id = xmly_identifier(number)?;
        let map = self.track_info_map(&id, None)?;
        track_from_api(&Value::Object(map), "")
            .ok_or_else(|| AppError::new("missing_track", "声音信息缺失", false))
    }

    pub fn track_comments(
        &self,
        number: &str,
        page: i32,
        page_size: i32,
    ) -> Result<Value, AppError> {
        let id = xmly_identifier(number)?;
        let size = page_size.clamp(1, MAX_COMMENT_PAGE_SIZE);
        paging_check(page, size, MAX_COMMENT_PAGE_SIZE)?;

        let mobile_attempt = (|| -> Result<Value, AppError> {
            let cookie = self
                .main_app_cookie()
                .unwrap_or_else(|| ANONYMOUS_MAIN_APP_COOKIE.to_string());
            let headers = query_map(&[("User-Agent", MAIN_APP_UA.to_string()), ("Cookie", cookie)]);
            let q = query_map(&[
                ("trackId", id.clone()),
                ("pageId", page.to_string()),
                ("pageSize", size.to_string()),
            ]);
            let payload = self.req_get_headers(
                &self.inner.mobile,
                "/comment-mobile/v1/track/comment",
                &q,
                false,
                &headers,
            )?;
            let empty = json!({});
            let node = payload
                .get("comment")
                .filter(|v| v.is_object())
                .unwrap_or(&empty);
            let list = node
                .get("list")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let comments: Vec<Value> = list.iter().filter_map(|r| comment_from_api(r, 0)).collect();
            let cur_page = nonneg_int(node.get("pageId")).unwrap_or(page).max(1);
            let total_pages = nonneg_int(node.get("maxPageId")).unwrap_or(0);
            let total = nonneg_int(node.get("totalCount")).unwrap_or(comments.len() as i32);
            let has_more = cur_page < total_pages;
            Ok(json!({
                "comments": comments,
                "page": cur_page,
                "totalPages": total_pages,
                "total": total,
                "hasMore": has_more,
            }))
        })();
        if let Ok(mp) = mobile_attempt {
            let total = json_i64(mp.get("total")).unwrap_or(0);
            let nonempty = mp
                .get("comments")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if nonempty || total > 0 {
                return Ok(mp);
            }
        }

        let q = query_map(&[
            ("trackId", id),
            ("page", page.to_string()),
            ("pageSize", size.to_string()),
        ]);
        let payload = self.req_get(
            &self.inner.search_origin,
            "/revision/comment/queryComments",
            &q,
            false,
            true,
            false,
        )?;
        let empty = json!({});
        let data = payload
            .get("data")
            .filter(|v| v.is_object())
            .unwrap_or(&empty);
        let list = data
            .get("comments")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let comments: Vec<Value> = list.iter().filter_map(|r| comment_from_api(r, 0)).collect();
        let cur_page = nonneg_int(data.get("currentPage")).unwrap_or(page);
        let total_pages = nonneg_int(data.get("totalPage")).unwrap_or(0);
        let total = nonneg_int(data.get("totalComment")).unwrap_or(comments.len() as i32);
        Ok(json!({
            "comments": comments,
            "page": cur_page,
            "totalPages": total_pages,
            "total": total,
            "hasMore": cur_page < total_pages,
        }))
    }

    pub fn track_comments_default(&self, number: &str) -> Result<Value, AppError> {
        self.track_comments(number, 1, 20)
    }

    pub fn album_comments(
        &self,
        album_id: &str,
        page: i32,
        page_size: i32,
        hot: bool,
    ) -> Result<Value, AppError> {
        let id = xmly_identifier(album_id)?;
        let size = page_size.clamp(1, MAX_COMMENT_PAGE_SIZE);
        let ts = http::local_now_ms();
        let q = query_map(&[
            ("albumId", id.clone()),
            (
                "order",
                if hot {
                    "content-score-desc".to_string()
                } else {
                    "time-desc".to_string()
                },
            ),
            ("pageId", page.max(1).to_string()),
            ("pageSize", size.to_string()),
            ("v", "1".to_string()),
        ]);
        let headers = query_map(&[
            ("User-Agent", MAIN_APP_UA.to_string()),
            ("Referer", format!("{}/album/{}", WEB, id)),
        ]);
        let payload = self.inner.http.get(
            &self.inner.mobile,
            &format!("/album-comment-mobile/web/album/comment/list/query/{}", ts),
            &q,
            None,
            false,
            true,
            &headers,
            MAX_RESPONSE_BYTES,
        )?;
        let data = payload
            .get("data")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        let node = data
            .get("comments")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        let list = node
            .get("list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let comments: Vec<Value> = list.iter().filter_map(|r| comment_from_api(r, 0)).collect();
        let total = nonneg_int(node.get("totalCount"))
            .filter(|t| *t > 0)
            .unwrap_or_else(|| {
                nonneg_int(data.get("allCommentsCount")).unwrap_or(comments.len() as i32)
            });
        let cur_page = nonneg_int(node.get("pageId")).unwrap_or(page).max(1);
        let total_pages = nonneg_int(node.get("maxPageId")).unwrap_or(0);
        Ok(json!({
            "comments": comments,
            "page": cur_page,
            "totalPages": total_pages,
            "total": total,
            "hasMore": cur_page < total_pages,
        }))
    }

    pub fn album_comments_default(&self, album_id: &str) -> Result<Value, AppError> {
        self.album_comments(album_id, 1, 20, true)
    }

    // ---------------------------------------------------------------- resolve

    pub fn resolve(&self, number: &str, quality: &str) -> Result<ResolvedAudio, AppError> {
        let started = std::time::Instant::now();
        let track_label = xmly_identifier(number).unwrap_or_else(|_| number.to_string());
        let result = self.resolve_internal(number, quality);
        match &result {
            Ok(audio) => {
                let host = url::Url::parse(&audio.url)
                    .ok()
                    .and_then(|u| u.host_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| "?".into());
                logging::info(
                    "resolve",
                    &format!(
                        "track={} acct={} quality={} reward={} host={} {}ms",
                        track_label,
                        self.account_tag(),
                        audio.actual_quality,
                        audio.requires_reward,
                        host,
                        started.elapsed().as_millis()
                    ),
                );
            }
            Err(e) => {
                logging::warn(
                    "resolve",
                    &format!(
                        "track={} acct={} quality={} failed code={} {} {}ms",
                        track_label,
                        self.account_tag(),
                        quality,
                        e.code,
                        e.message,
                        started.elapsed().as_millis()
                    ),
                );
            }
        }
        result
    }

    pub fn resolve_default(&self, number: &str) -> Result<ResolvedAudio, AppError> {
        self.resolve(number, "auto")
    }

    fn resolve_internal(&self, number: &str, quality: &str) -> Result<ResolvedAudio, AppError> {
        let requested = if quality == "auto" {
            "auto".to_string()
        } else {
            quality.to_lowercase()
        };
        if requested != "auto" && !QUALITIES.contains(&requested.as_str()) {
            return Err(AppError::new("invalid_quality", "音质设置无效", true));
        }
        let id = xmly_identifier(number)?;
        let mut info = self.track_info_map(&id, None)?;
        logging::info(
            "resolve",
            &format!(
                "baseInfo track={} acct={} isPaid={} isAuthorized={} isPreview={}",
                id,
                self.account_tag(),
                json_text(info.get("isPaid")),
                json_text(info.get("isAuthorized")),
                json_text(info.get("isPreview"))
            ),
        );
        let mut requires_reward = false;
        let is_paid_false = info.get("isPaid") == Some(&Value::Bool(false));
        let is_authorized_true = info.get("isAuthorized") == Some(&Value::Bool(true));
        if !is_paid_false && !is_authorized_true {
            let account =
                self.inner.credentials.as_ref().ok_or_else(|| {
                    AppError::new("login_required", "请先导入极速版登录信息", true)
                })?;
            let current = self.activity("config", None)?;
            logging::info(
                "resolve",
                &format!(
                    "quota track={} acct={} newDevice={} remaining={}",
                    id,
                    self.account_tag(),
                    current.new_device,
                    current.remaining_seconds
                ),
            );
            if !current.new_device && current.remaining_seconds <= 0 {
                return Err(AppError::new(
                    "insufficient_quota",
                    "听时不足，请前往官方 App 获取听时",
                    true,
                ));
            }
            requires_reward = true;
            info = self.track_info_map(&id, Some(&current))?;
            if info.get("isPaid") == Some(&Value::Bool(false))
                || info.get("isAuthorized") == Some(&Value::Bool(true))
            {
                requires_reward = false;
            }
            if account.uid().is_empty() {
                return Err(AppError::new("login_required", "请先登录", true));
            }
        }
        if info.get("isPreview") == Some(&Value::Bool(true))
            || info.get("isTrial") == Some(&Value::Bool(true))
        {
            return Err(AppError::new(
                "preview_only",
                "仅获得试听音频，不能下载完整声音",
                true,
            ));
        }

        let play_key = crypto::play_key();
        let mut candidates: Vec<(String, String)> = Vec::new();
        let mut add_candidate = |typ: &str, val: Option<&Value>| -> Result<(), AppError> {
            let Some(text) = val.and_then(|v| v.as_str()) else {
                return Ok(());
            };
            if text.is_empty() || candidates.iter().any(|(k, _)| k == typ) {
                return Ok(());
            }
            let decoded = if text.starts_with("http://") || text.starts_with("https://") {
                text.to_string()
            } else {
                crypto::decrypt(text, &play_key)?
            };
            let uri = media_uri(&decoded)?;
            candidates.push((typ.to_string(), uri));
            Ok(())
        };

        let account_present = self.inner.credentials.is_some();
        add_candidate("mp3_64", info.get("playUrl64"))?;
        add_candidate("mp3_32", info.get("playUrl32"))?;
        if account_present {
            let raw_list = info.get("playUrlList");
            let list_val: Option<Value> = match raw_list {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(
                    serde_json::from_str::<Value>(s)
                        .map_err(|_| AppError::new("invalid_media", "音频列表格式无效", false))?,
                ),
                Some(v) if v.is_array() => Some(v.clone()),
                _ => return Err(AppError::new("invalid_media", "音频列表格式无效", false)),
            };
            if let Some(arr) = list_val.and_then(|v| v.as_array().cloned()) {
                for item in arr {
                    let Some(obj) = item.as_object() else {
                        continue;
                    };
                    let typ = obj
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                    if !QUALITIES.contains(&typ.as_str()) {
                        continue;
                    }
                    add_candidate(&typ, obj.get("url"))?;
                }
            }
        }
        if candidates.is_empty()
            && account_present
            && info.get("isPaid") != Some(&Value::Bool(false))
        {
            let track_for_paid = track_from_api(&Value::Object(info.clone()), "")
                .ok_or_else(|| AppError::new("missing_track", "声音信息缺失", false))?;
            let ts = http::server_now_ms();
            let paid_meta = self.inner.http.get(
                PAID,
                &format!("/mobile/track/pay/{}/ts-{}", id, ts),
                &query_map(&[("device", "android".to_string())]),
                self.inner.credentials.as_ref(),
                false,
                true,
                &BTreeMap::new(),
                MAX_RESPONSE_BYTES,
            )?;
            let paid = self.paid_audio(&paid_meta, &id, &track_for_paid.album_id)?;
            candidates.push((paid.actual_quality, paid.url));
        }
        if candidates.is_empty() {
            return Err(AppError::new(
                "permission_denied",
                "当前没有获得完整音频地址，请检查听时与版权权限",
                true,
            ));
        }
        let chosen = if requested != "auto" && candidates.iter().any(|(k, _)| *k == requested) {
            requested.clone()
        } else {
            QUALITIES
                .iter()
                .find(|q| candidates.iter().any(|(k, _)| k == **q))
                .map(|s| s.to_string())
                .ok_or_else(|| {
                    AppError::new(
                        "permission_denied",
                        "当前没有获得完整音频地址，请检查听时与版权权限",
                        true,
                    )
                })?
        };
        let track = track_from_api(&Value::Object(info), "")
            .ok_or_else(|| AppError::new("missing_track", "声音信息缺失", false))?;
        let mut url = candidates
            .iter()
            .find(|(k, _)| *k == chosen)
            .map(|(_, u)| u.clone())
            .unwrap_or_default();
        if !url.contains(".xmcdn.com/") {
            url = media_uri(&self.inner.http.follow_redirect(&url))?;
        }
        Ok(ResolvedAudio {
            url,
            headers: BTreeMap::new(),
            requires_reward,
            track,
            actual_quality: chosen,
            account_identity: self.identity(),
        })
    }

    fn paid_audio(
        &self,
        metadata: &Value,
        track_id: &str,
        album_id: &str,
    ) -> Result<ResolvedAudio, AppError> {
        if let Some(ret) = metadata.get("ret").filter(|v| !v.is_null()) {
            if ret
                .as_i64()
                .unwrap_or_else(|| json_text(Some(ret)).parse().unwrap_or(-1))
                != 0
            {
                return Err(AppError::new("permission_denied", PAID_HINT, true));
            }
        }
        let returned_track = {
            let s = metadata
                .get("trackId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if s.is_empty() {
                metadata
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            } else {
                s.to_string()
            }
        };
        if !returned_track.is_empty()
            && xmly_identifier(&returned_track)? != xmly_identifier(track_id)?
        {
            return Err(AppError::new("id_mismatch", "返回的声音 ID 不匹配", true));
        }
        let ret_album = metadata
            .get("albumId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !album_id.is_empty()
            && !ret_album.is_empty()
            && xmly_identifier(ret_album)? != xmly_identifier(album_id)?
        {
            return Err(AppError::new("id_mismatch", "返回的专辑 ID 不匹配", true));
        }
        if metadata.get("isAuthorized") != Some(&Value::Bool(true)) {
            return Err(AppError::new("permission_denied", PAID_HINT, true));
        }
        if metadata.get("isPreview") == Some(&Value::Bool(true))
            || metadata.get("isTrial") == Some(&Value::Bool(true))
        {
            return Err(AppError::new(
                "preview_only",
                "仅获得试听音频，不能下载完整声音",
                true,
            ));
        }
        let uid = self.uid().unwrap_or_default();
        let raw_url = crypto::paid_media_url(metadata, &uid)?;
        let uri = media_uri(&raw_url)?;
        let parsed = url::Url::parse(&uri)
            .map_err(|_| AppError::new("invalid_media", "音频地址无效", false))?;
        if parsed.path().to_lowercase().contains("_preview_") {
            return Err(AppError::new(
                "preview_only",
                "仅获得试听音频，不能下载完整声音",
                true,
            ));
        }
        let quality = if parsed.path().ends_with(".m4a") {
            "m4a_64"
        } else {
            "mp3_64"
        };
        let track = track_from_api(metadata, "")
            .unwrap_or_else(|| Track::from_number(track_id).unwrap_or_default());
        Ok(ResolvedAudio {
            url: uri,
            headers: BTreeMap::new(),
            requires_reward: false,
            track,
            actual_quality: quality.to_string(),
            account_identity: self.identity(),
        })
    }

    fn track_info_map(
        &self,
        id: &str,
        reward: Option<&Quota>,
    ) -> Result<Map<String, Value>, AppError> {
        let Some(account) = self.inner.credentials.as_ref() else {
            let payload = self.inner.http.get(
                &self.inner.mobile,
                &format!("/mobile/track/{}", id),
                &query_map(&[("device", "android".to_string())]),
                None,
                false,
                true,
                &BTreeMap::new(),
                MAX_RESPONSE_BYTES,
            )?;
            return matching_info(
                payload
                    .get("data")
                    .filter(|v| v.is_object())
                    .unwrap_or(&payload),
                id,
            );
        };
        let mut params = Map::new();
        params.insert("device".to_string(), json!("android"));
        params.insert("trackId".to_string(), json!(id));
        if let Some(r) = reward {
            let a1 = if r.new_device {
                "1".to_string()
            } else {
                r.remaining_seconds
                    .clamp(0, BASEINFO_MAX_USAGE_SECONDS)
                    .to_string()
            };
            params.insert("a1".to_string(), json!(a1));
            params.insert("a2".to_string(), json!(http::server_now_ms().to_string()));
            params.insert("a3".to_string(), json!("0"));
        }
        let json_str = serde_json::to_string(&Value::Object(params))
            .map_err(|_| AppError::new("invalid_authorization", "授权声音信息无效", false))?;
        let encrypted = crypto::encrypt(&json_str, &crypto::play_key())?;
        let body = json!({ "data": encrypted });
        let sent = self.inner.http.post_json(
            &self.inner.mobile,
            "/fmobile-track/fmobile/track/v2/baseInfo",
            &BTreeMap::new(),
            &body,
            Some(account),
            true,
            true,
            &BTreeMap::new(),
            MAX_RESPONSE_BYTES,
        );
        let payload = match sent {
            Ok(p) => p,
            Err(e) if e.code == "login_expired" && reward.is_none() => {
                logging::warn(
                    "resolve",
                    &format!(
                        "signed baseInfo track={} login_expired; using public endpoint",
                        id
                    ),
                );
                let public = self.inner.http.get(
                    &self.inner.mobile,
                    &format!("/mobile/track/{}", id),
                    &query_map(&[("device", "android".to_string())]),
                    None,
                    false,
                    true,
                    &BTreeMap::new(),
                    MAX_RESPONSE_BYTES,
                )?;
                return matching_info(
                    public
                        .get("data")
                        .filter(|v| v.is_object())
                        .unwrap_or(&public),
                    id,
                );
            }
            Err(e) => return Err(e),
        };
        let body_str = payload
            .get("data")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::new("invalid_authorization", "授权声音信息无效", false))?;
        let plain = crypto::decrypt(body_str, &crypto::play_key())
            .map_err(|_| AppError::new("invalid_authorization", "授权声音信息无效", false))?;
        let decoded: Value = serde_json::from_str(&plain)
            .map_err(|_| AppError::new("invalid_authorization", "授权声音信息无效", false))?;
        let info_val = decoded.get("trackInfo");
        let obj = match info_val {
            Some(Value::Object(m)) => m.clone(),
            Some(Value::String(s)) => serde_json::from_str::<Value>(s)
                .ok()
                .and_then(|v| v.as_object().cloned())
                .ok_or_else(|| AppError::new("invalid_authorization", "授权声音信息无效", false))?,
            _ => {
                return Err(AppError::new(
                    "invalid_authorization",
                    "授权声音信息无效",
                    false,
                ))
            }
        };
        matching_info(&Value::Object(obj), id)
    }

    // ---------------------------------------------------------------- billing

    pub fn get_quota(&self) -> Result<Quota, AppError> {
        self.activity("config", None)
    }

    pub fn report_debit(&self, seconds: i32) -> Result<Quota, AppError> {
        if seconds < 1 {
            return Err(AppError::new(
                "invalid_duration",
                "听时必须为正整数秒",
                true,
            ));
        }
        self.activity("report", Some(seconds))
    }

    pub fn debit_quota(&self, seconds: i32, _operation_id: &str) -> Result<Quota, AppError> {
        if seconds < 1 {
            return Err(AppError::new(
                "invalid_duration",
                "听时必须为正整数秒",
                true,
            ));
        }
        self.activity("report", Some(seconds))
    }

    pub fn quota_diagnostics(&self) -> Result<String, AppError> {
        let account = self
            .inner
            .credentials
            .as_ref()
            .ok_or_else(|| AppError::new("login_required", "请先登录", true))?;
        let params = query_map(&[
            ("deviceId", account.device_id.clone()),
            ("timestamp", http::server_now_ms().to_string()),
            ("uid", account.uid().to_string()),
        ]);
        let mut body = Map::new();
        for (k, v) in &params {
            if k != "uid" {
                body.insert(k.clone(), json!(v));
            }
        }
        body.insert(
            "signature".to_string(),
            json!(crypto::activity_signature(&params)),
        );
        let payload = self.inner.http.post_json(
            &self.inner.mobile,
            "/lite-mobile/audi/func/v1/config",
            &BTreeMap::new(),
            &Value::Object(body),
            Some(account),
            false,
            true,
            &BTreeMap::new(),
            MAX_RESPONSE_BYTES,
        )?;
        let mut out = String::new();
        out.push_str(&format!(
            "ret={}  msg={}\n",
            json_text(payload.get("ret")),
            json_text(payload.get("msg"))
        ));
        let dev_short: String = account
            .device_id
            .chars()
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        out.push_str(&format!("uid={}  device={}\n", account.uid(), dev_short));
        let Some(data) = payload.get("data").and_then(|v| v.as_object()) else {
            out.push_str("data 为空");
            return Ok(out);
        };
        out.push_str("data 字段：\n");
        let mut keys: Vec<&String> = data.keys().collect();
        keys.sort();
        for key in keys {
            let raw = &data[key];
            out.push_str(&format!("  {} = ", key));
            if let Some(s) = raw.as_str() {
                match crypto::decrypt(s, &crypto::duration_key()) {
                    Ok(plain) => out.push_str(&plain),
                    Err(_) => out.push_str(&format!(
                        "(未按听时密钥解出) {}",
                        s.chars().take(48).collect::<String>()
                    )),
                }
            } else {
                out.push_str(&json_text(Some(raw)));
            }
            out.push('\n');
        }
        Ok(out)
    }

    pub(crate) fn activity(&self, name: &str, seconds: Option<i32>) -> Result<Quota, AppError> {
        let account = self
            .inner
            .credentials
            .as_ref()
            .ok_or_else(|| AppError::new("login_required", "请先登录", true))?;
        let mut params = query_map(&[
            ("deviceId", account.device_id.clone()),
            ("timestamp", http::server_now_ms().to_string()),
            ("uid", account.uid().to_string()),
        ]);
        if let Some(sec) = seconds {
            params.insert("duration".to_string(), sec.to_string());
        }
        let signature = crypto::activity_signature(&params);
        let mut body = Map::new();
        for (k, v) in &params {
            if k != "uid" {
                body.insert(k.clone(), json!(v));
            }
        }
        body.insert("signature".to_string(), json!(signature));

        // Serialize activity HTTP calls process-wide to avoid ret=-101 replay collisions.
        let payload = {
            let _guard = lock_mutex(activity_lock());
            self.inner.http.post_json(
                &self.inner.mobile,
                &format!("/lite-mobile/audi/func/v1/{}", name),
                &BTreeMap::new(),
                &Value::Object(body),
                Some(account),
                false,
                name == "config",
                &BTreeMap::new(),
                MAX_RESPONSE_BYTES,
            )?
        };
        let data = payload
            .get("data")
            .and_then(|v| v.as_object())
            .ok_or_else(|| AppError::new("invalid_quota", "听时信息缺失或已过期", false))?;
        let duration_key = crypto::duration_key();
        let decode = |field: &str| -> Result<String, AppError> {
            let raw = data
                .get(field)
                .and_then(|v| v.as_str())
                .ok_or_else(|| AppError::new("invalid_quota", "听时信息缺失或已过期", false))?;
            let plain = crypto::decrypt(raw, &duration_key)
                .map_err(|_| AppError::new("invalid_quota", "听时信息缺失或已过期", false))?;
            let divider = plain
                .rfind('|')
                .ok_or_else(|| AppError::new("invalid_quota", "听时信息缺失或已过期", false))?;
            let stamp: i64 = plain[divider + 1..]
                .trim()
                .parse()
                .map_err(|_| AppError::new("invalid_quota", "听时信息缺失或已过期", false))?;
            if (http::server_now_ms() - stamp).abs() >= 180_000 {
                return Err(AppError::new(
                    "invalid_quota",
                    "听时信息缺失或已过期",
                    false,
                ));
            }
            Ok(plain[..divider].to_string())
        };
        let mut new_device = false;
        if name == "config" {
            let flag = decode("newDevice")?;
            if flag != "true" && flag != "false" {
                return Err(AppError::new("invalid_quota", "设备授权信息无效", false));
            }
            new_device = flag == "true";
        }
        let remaining = if new_device && data.get("availableListenDuration").is_none() {
            0
        } else {
            decode("availableListenDuration")?
                .trim()
                .parse::<i64>()
                .ok()
                .ok_or_else(|| AppError::new("invalid_quota", "听时余额无效", false))?
        };
        if remaining < 0 {
            return Err(AppError::new("invalid_quota", "听时余额无效", false));
        }
        logging::info(
            "billing",
            &format!(
                "activity={} acct={} newDevice={} remaining={}",
                name,
                self.account_tag(),
                new_device,
                remaining
            ),
        );
        Ok(Quota {
            remaining_seconds: remaining,
            new_device,
        })
    }
}

fn matching_info(data: &Value, id: &str) -> Result<Map<String, Value>, AppError> {
    let map = data
        .as_object()
        .ok_or_else(|| AppError::new("missing_track", "声音信息缺失", false))?;
    let returned = str_field(map, &["trackId", "id"]);
    if !returned.is_empty() && xmly_identifier(&returned)? != id {
        return Err(AppError::new("id_mismatch", "声音信息不匹配", false));
    }
    Ok(map.clone())
}

fn album_order(raw: &Map<String, Value>) -> Option<i32> {
    for key in ["orderNo", "orderNum", "order_no"] {
        if let Some(n) = xmly_positive(raw.get(key)) {
            return Some(n);
        }
    }
    None
}
