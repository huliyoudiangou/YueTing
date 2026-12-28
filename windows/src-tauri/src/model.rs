use crate::error::AppError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const MAX_USAGE_SECONDS: i64 = 86400;

pub fn xmly_identifier(value: &str) -> Result<String, AppError> {
    let digits = value.trim().strip_prefix("xmly:").unwrap_or(value.trim());
    let valid = !digits.is_empty()
        && digits.len() <= 19
        && digits.as_bytes()[0] != b'0'
        && digits.bytes().all(|b| b.is_ascii_digit());
    if valid {
        Ok(digits.to_string())
    } else {
        Err(AppError::new(
            "invalid_id",
            "喜马拉雅 ID 必须是正整数",
            true,
        ))
    }
}

pub fn media_uri(value: &str) -> Result<String, AppError> {
    if value.is_empty() || value.len() > 16384 || value.chars().any(|c| (c as u32) <= 0x20) {
        return Err(AppError::new("invalid_media", "音频地址无效", false));
    }
    let parsed = url::Url::parse(value)
        .map_err(|_| AppError::new("invalid_media", "音频地址无效", false))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(AppError::new("invalid_media", "音频地址无效", false));
    }
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    if host.is_empty() {
        return Err(AppError::new("invalid_media", "音频地址无效", false));
    }
    if scheme == "http" && (host.ends_with("xmcdn.com") || host.ends_with("ximalaya.com")) {
        return Ok(value.replacen("http://", "https://", 1));
    }
    Ok(value.to_string())
}

pub fn cover_url_from(value: &Value) -> Option<String> {
    for key in [
        "coverLarge",
        "coverMiddle",
        "coverSmall",
        "cover_path",
        "album_cover_path",
        "cover_url",
        "albumImage",
        "coverUrl",
        "albumCoverUrl",
        "coverPath",
        "coverPathUrl",
    ] {
        if let Some(s) = value.get(key).and_then(|v| v.as_str()) {
            if s.is_empty() || s.len() > 16384 || s.chars().any(|c| (c as u32) <= 0x20) {
                continue;
            }
            let normalized = if s.starts_with("//") {
                format!("https:{}", s)
            } else {
                s.to_string()
            };
            if let Ok(u) = url::Url::parse(&normalized) {
                if u.host_str().is_some() {
                    let host = u.host_str().unwrap_or("");
                    if u.scheme() == "http" && (host == "xmcdn.com" || host.ends_with(".xmcdn.com"))
                    {
                        return Some(normalized.replacen("http://", "https://", 1));
                    }
                    return Some(normalized);
                }
            }
        }
    }
    None
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Credentials {
    pub token: String,
    #[serde(rename = "device_id")]
    pub device_id: String,
}

impl Credentials {
    pub fn new(raw_token: &str, raw_device: &str) -> Result<Self, AppError> {
        let token = raw_token.trim().trim_start_matches("1&_token=").to_string();
        let device_id = raw_device.trim().to_string();
        let (uid, secret) = token.split_once('&').ok_or_else(|| {
            AppError::new(
                "invalid_credentials",
                "账号凭据必须是数字 UID 与登录令牌",
                true,
            )
        })?;
        let uid_ok = !uid.is_empty()
            && uid.len() <= 20
            && uid.as_bytes()[0] != b'0'
            && uid.bytes().all(|b| b.is_ascii_digit());
        if !uid_ok
            || secret.is_empty()
            || secret.len() > 8192
            || !secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b))
        {
            return Err(AppError::new(
                "invalid_credentials",
                "账号凭据必须是数字 UID 与登录令牌",
                true,
            ));
        }
        if device_id.is_empty()
            || device_id.len() > 128
            || !device_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
        {
            return Err(AppError::new(
                "invalid_credentials",
                "请填写原设备 ID",
                true,
            ));
        }
        Ok(Self { token, device_id })
    }

    pub fn uid(&self) -> &str {
        self.token.split('&').next().unwrap_or("")
    }

    pub fn identity(&self) -> String {
        hex::encode(Sha256::digest(
            format!("{}|{}", self.uid(), self.device_id).as_bytes(),
        ))
    }

    pub fn cookie(&self) -> String {
        format!(
            "1&_token={}; 1&_device=android&{}&3.4.10; channel=and-f5; impl=com.ximalaya.ting.lite; appid=1463",
            self.token, self.device_id
        )
    }

    pub fn parse(input: &str) -> Result<Self, AppError> {
        let trimmed = input.trim();
        let value: Value = if trimmed.starts_with('{') {
            serde_json::from_str(trimmed)
                .map_err(|_| AppError::new("invalid_credentials", "登录信息 JSON 格式错误", true))?
        } else {
            json!({ "cookie": trimmed })
        };
        Self::from_value(&value)
    }

    pub fn from_value(value: &Value) -> Result<Self, AppError> {
        let mut map = value;
        if let Some(v) = map.get("xmly") {
            map = v;
        }
        if let Some(v) = map.get("config") {
            map = v;
        }
        let obj = map
            .as_object()
            .ok_or_else(|| AppError::new("invalid_credentials", "登录信息格式错误", true))?;
        let mut token = obj
            .get("token")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let mut device = obj
            .get("device_id")
            .or_else(|| obj.get("deviceId"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let headers = obj.get("headers");
        let cookie = headers
            .and_then(|h| h.get("cookie").or_else(|| h.get("Cookie")))
            .and_then(|v| v.as_str())
            .or_else(|| obj.get("cookie").and_then(|v| v.as_str()));
        if let Some(cookie) = cookie {
            for part in cookie.split(';') {
                let kv: Vec<&str> = part.trim().splitn(2, '=').collect();
                if kv.len() == 2 {
                    let k = kv[0].trim().trim_matches(['"', '\'']);
                    let v = kv[1].trim();
                    if k == "1&_token" && token.is_none() {
                        token = Some(v.to_string());
                    }
                    if k == "1&_device" && device.is_none() {
                        let fields: Vec<&str> = v.split('&').collect();
                        if fields.len() > 1 {
                            device = Some(fields[1].to_string());
                        }
                    }
                }
            }
        }
        match (token, device) {
            (Some(t), Some(d)) => Self::new(&t, &d),
            _ => Err(AppError::new(
                "invalid_credentials",
                "缺少账号令牌或原设备 ID",
                true,
            )),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub number: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(rename = "albumKey", default)]
    pub album_id: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(rename = "orderNo", default)]
    pub order_no: Option<i32>,
    #[serde(default)]
    pub episode: Option<i32>,
    #[serde(rename = "isPaid", default)]
    pub is_paid: Option<bool>,
    #[serde(rename = "isAuthorized", default)]
    pub is_authorized: Option<bool>,
    #[serde(rename = "coverUrl", default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub intro: String,
}

impl Track {
    pub fn from_number(number: &str) -> Result<Self, AppError> {
        let n = xmly_identifier(number)?;
        Ok(Self {
            id: format!("xmly:{}", n),
            number: n,
            ..Default::default()
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub intro: String,
    #[serde(rename = "coverUrl", default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub total: i32,
    #[serde(default, skip_serializing)]
    pub raw: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlbumPage {
    pub album: Album,
    pub tracks: Vec<Track>,
    pub page: i32,
    #[serde(rename = "pageSize")]
    pub page_size: i32,
    pub total: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchPage {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub page: i32,
    #[serde(rename = "pageSize")]
    pub page_size: i32,
    pub total: i32,
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedAudio {
    pub url: String,
    #[serde(default, skip_serializing)]
    pub headers: std::collections::BTreeMap<String, String>,
    #[serde(rename = "requiresReward")]
    pub requires_reward: bool,
    pub track: Track,
    #[serde(rename = "actualQuality")]
    pub actual_quality: String,
    #[serde(rename = "accountIdentity")]
    pub account_identity: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Quota {
    #[serde(rename = "remainingSeconds")]
    pub remaining_seconds: i64,
    #[serde(rename = "newDevice")]
    pub new_device: bool,
}
