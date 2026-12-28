//! Protocol cryptography ported from `XmlyCrypto.kt`.
//! Every constant and byte layout must match the Android/Dart client.

use aes::Aes128;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use cipher::{Block, BlockDecrypt, BlockEncrypt, KeyInit};
use md5::Md5;
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

use crate::error::AppError;
use crate::model::{xmly_identifier, Credentials};

const PLAY_KEY_HEX: &str = "bf56792c145e706d1dd26c04feba6a8c";
const DURATION_KEY_ASCII: &[u8] = b"jkq1hsksjxg4mf2y";
const TICKET_MATERIAL_HEX: &str = "b0b1a8ac34e66efa95c7f4157cf8b6ba33dfc2075e41fb964f2e12dcaa";
const ACTIVITY_MATERIAL: &str = "q35435432sadks2i3546p2ndkcaqiwurhqfebt4kn";

const PAID_FILE_KEY_HEX: &str = "6130516e6a54614139596963526a3748";
const PAID_EP_KEY_ASCII: &[u8] = b"MZe3GV3txvMOKb1p";

pub fn play_key() -> Vec<u8> {
    hex::decode(PLAY_KEY_HEX).unwrap_or_default()
}

pub fn duration_key() -> Vec<u8> {
    DURATION_KEY_ASCII.to_vec()
}

fn ticket_material() -> Vec<u8> {
    hex::decode(TICKET_MATERIAL_HEX).unwrap_or_default()
}

fn invalid_encoding() -> AppError {
    AppError::new(
        "invalid_encoding",
        "喜马拉雅播放协议解码失败，可能需要更新客户端协议",
        false,
    )
}

fn invalid_paid_media() -> AppError {
    AppError::new(
        "invalid_paid_media",
        "付费音频地址无效，可能需要更新客户端协议",
        true,
    )
}

fn pkcs7_pad(data: &[u8]) -> Vec<u8> {
    let pad = 16 - (data.len() % 16);
    let mut out = Vec::with_capacity(data.len() + pad);
    out.extend_from_slice(data);
    out.resize(data.len() + pad, pad as u8);
    out
}

fn pkcs7_unpad(data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() % 16 != 0 {
        return None;
    }
    let pad = *data.last()? as usize;
    if pad == 0 || pad > 16 || pad > data.len() {
        return None;
    }
    if data[data.len() - pad..].iter().any(|b| *b as usize != pad) {
        return None;
    }
    Some(data[..data.len() - pad].to_vec())
}

fn aes_ecb_encrypt(raw: &[u8], key: &[u8]) -> Result<Vec<u8>, AppError> {
    let cipher = Aes128::new_from_slice(key).map_err(|_| invalid_encoding())?;
    let padded = pkcs7_pad(raw);
    let mut out = Vec::with_capacity(padded.len());
    for chunk in padded.chunks_exact(16) {
        let mut block = Block::<Aes128>::clone_from_slice(chunk);
        cipher.encrypt_block(&mut block);
        out.extend_from_slice(&block);
    }
    Ok(out)
}

fn aes_ecb_decrypt(bytes: &[u8], key: &[u8]) -> Result<Vec<u8>, AppError> {
    if bytes.is_empty() || bytes.len() % 16 != 0 {
        return Err(invalid_encoding());
    }
    let cipher = Aes128::new_from_slice(key).map_err(|_| invalid_encoding())?;
    let mut raw = Vec::with_capacity(bytes.len());
    for chunk in bytes.chunks_exact(16) {
        let mut block = Block::<Aes128>::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        raw.extend_from_slice(&block);
    }
    pkcs7_unpad(&raw).ok_or_else(invalid_encoding)
}

fn valid_base64_alphabet(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut pad = 0usize;
    while pad < bytes.len() && bytes[bytes.len() - 1 - pad] == b'=' {
        pad += 1;
    }
    if pad > 2 {
        return false;
    }
    bytes[..bytes.len() - pad]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'_' | b'-'))
}

fn decode_base64_loose(text: &str) -> Result<Vec<u8>, AppError> {
    if !valid_base64_alphabet(text) {
        return Err(invalid_encoding());
    }
    let normalized = text.replace('-', "+").replace('_', "/");
    let extra = (4 - normalized.len() % 4) % 4;
    let mut padded = normalized;
    for _ in 0..extra {
        padded.push('=');
    }
    STANDARD
        .decode(padded.as_bytes())
        .map_err(|_| invalid_encoding())
}

/// Serializes [json] into the line-wrapped base64url AES-ECB envelope.
pub fn encrypt(json: &str, key: &[u8]) -> Result<String, AppError> {
    let raw = json.as_bytes();
    if raw.len() > 2 * 1024 * 1024 {
        return Err(AppError::new("invalid_encoding", "协议数据过大", false));
    }
    let encrypted = aes_ecb_encrypt(raw, key)?;
    let encoded = URL_SAFE_NO_PAD.encode(encrypted);
    let mut lines: Vec<&str> = Vec::new();
    let bytes = encoded.as_bytes();
    for chunk in bytes.chunks(76) {
        lines.push(std::str::from_utf8(chunk).map_err(|_| invalid_encoding())?);
    }
    Ok(lines.join("\n") + "\n")
}

/// Decodes the newline-wrapped, url-safe base64 AES-ECB envelope.
pub fn decrypt(value: &str, key: &[u8]) -> Result<String, AppError> {
    if value.len() > 4 * 1024 * 1024 {
        return Err(invalid_encoding());
    }
    let text = value.replace('\r', "").replace('\n', "");
    let bytes = decode_base64_loose(&text)?;
    if bytes.is_empty() || bytes.len() % 16 != 0 {
        return Err(invalid_encoding());
    }
    let plain = aes_ecb_decrypt(&bytes, key)?;
    String::from_utf8(plain).map_err(|_| invalid_encoding())
}

/// Activity API signature: keys sorted, `k=v&` concatenated, ASCII-lowercased,
/// then MD5 over value plus the shared material.
pub fn activity_signature(params: &BTreeMap<String, String>) -> String {
    let mut keys: Vec<&String> = params.keys().collect();
    keys.sort();
    let mut canonical = String::new();
    for key in keys {
        canonical.push_str(key);
        canonical.push('=');
        canonical.push_str(params.get(key).map(|s| s.as_str()).unwrap_or(""));
        canonical.push('&');
    }
    canonical.push_str(ACTIVITY_MATERIAL);
    let lowered: Vec<u8> = canonical
        .into_bytes()
        .into_iter()
        .map(|b| if b.is_ascii_uppercase() { b + 32 } else { b })
        .collect();
    hex::encode(Md5::digest(&lowered))
}

/// Builds the TAC ticket used by authenticated track endpoints.
pub fn fresh_ticket(
    credentials: &Credentials,
    attributes: Option<&str>,
    now_seconds: Option<i64>,
) -> String {
    let identity =
        Md5::digest(format!("{}|{}", credentials.uid(), credentials.device_id).as_bytes());
    let mut uuid = [0u8; 16];
    OsRng.fill_bytes(&mut uuid);
    uuid[6] = (uuid[6] & 0x0F) | 0x40;
    uuid[8] = (uuid[8] & 0x3F) | 0x80;
    let seconds = now_seconds.unwrap_or_else(|| super::http::server_now_secs());
    let mut payload = Vec::with_capacity(36);
    payload.push(((seconds >> 24) & 0xFF) as u8);
    payload.push(((seconds >> 16) & 0xFF) as u8);
    payload.push(((seconds >> 8) & 0xFF) as u8);
    payload.push((seconds & 0xFF) as u8);
    payload.extend_from_slice(&identity);
    for i in 0..16 {
        payload.push(uuid[i] ^ identity[i]);
    }
    let default_attrs = format!("b=lite&s=lite_track_play_url&&u={}", credentials.uid());
    let suffix_str = format!(
        "com.ximalaya.ting.lite!1.3.24!3.4.10.3!{}",
        attributes.unwrap_or(&default_attrs)
    );
    let suffix = suffix_str.as_bytes();

    let mut hasher = Sha256::new();
    hasher.update(&payload);
    hasher.update(b"TAC");
    hasher.update(ticket_material());
    hasher.update(suffix);
    let digest = hasher.finalize();

    let mut body = Vec::with_capacity(payload.len() + digest.len() + suffix.len());
    body.extend_from_slice(&payload);
    body.extend_from_slice(&digest);
    body.extend_from_slice(suffix);
    format!("TAC{}", URL_SAFE_NO_PAD.encode(body))
}

/// RC4 stream cipher with a 256-byte state box.
pub(crate) fn rc4(input: &[u8], key: &[u8]) -> Vec<u8> {
    let mut state: Vec<usize> = (0..256).collect();
    let mut j = 0usize;
    for i in 0..256 {
        j = (j + state[i] + key[i % key.len()] as usize) & 0xFF;
        state.swap(i, j);
    }
    let mut output = input.to_vec();
    let mut i = 0usize;
    j = 0;
    for byte in output.iter_mut() {
        i = (i + 1) & 0xFF;
        j = (j + state[i]) & 0xFF;
        state.swap(i, j);
        *byte ^= state[(state[i] + state[j]) & 0xFF] as u8;
    }
    output
}

/// Rebuilds the official paid-media download URL from `/mobile/track/pay/{id}/ts-{ms}`.
pub fn paid_media_url(metadata: &serde_json::Value, uid: &str) -> Result<String, AppError> {
    let result = (|| -> Result<String, AppError> {
        let file_id = metadata
            .get("fileId")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let ep = metadata.get("ep").and_then(|v| v.as_str()).unwrap_or("");
        let domain = metadata
            .get("domain")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let version = metadata
            .get("apiVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let duration = metadata
            .get("duration")
            .and_then(|v| v.as_f64())
            .unwrap_or(f64::NAN);

        let ver_parts: Vec<&str> = version.split('.').collect();
        let ver_ok = ver_parts.len() == 3
            && ver_parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        if file_id.is_empty()
            || ep.is_empty()
            || domain.is_empty()
            || !ver_ok
            || !duration.is_finite()
            || duration <= 0.0
            || duration > i32::MAX as f64
            || duration != duration.floor()
            || file_id.len() > 16384
            || ep.len() > 16384
            || domain.len() > 1024
        {
            return Err(invalid_paid_media());
        }

        let origin = url::Url::parse(domain).map_err(|_| invalid_paid_media())?;
        let scheme = origin.scheme();
        let port_ok = match origin.port() {
            None => true,
            Some(p) => p == 80 || p == 443,
        };
        if (scheme != "http" && scheme != "https")
            || origin.host_str().unwrap_or("").is_empty()
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.query().is_some()
            || origin.fragment().is_some()
            || !(origin.path().is_empty() || origin.path() == "/")
            || !port_ok
        {
            return Err(invalid_paid_media());
        }

        let file_key = hex::decode(PAID_FILE_KEY_HEX).map_err(|_| invalid_paid_media())?;
        let filename_raw = decrypt(file_id, &file_key).map_err(|_| invalid_paid_media())?;
        let filename = filename_raw.trim().to_string();
        let name_re = regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9/_.-]*\.(?:m4a|mp3)$")
            .map_err(|_| invalid_paid_media())?;
        if !name_re.is_match(&filename)
            || filename
                .split('/')
                .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            return Err(invalid_paid_media());
        }

        if !valid_base64_alphabet(ep) {
            return Err(invalid_paid_media());
        }
        let normalized = ep.replace('-', "+").replace('_', "/");
        let extra = (4 - normalized.len() % 4) % 4;
        let mut padded = normalized;
        for _ in 0..extra {
            padded.push('=');
        }
        let ep_bytes = STANDARD
            .decode(padded.as_bytes())
            .map_err(|_| invalid_paid_media())?;
        if ep_bytes.is_empty() {
            return Err(invalid_paid_media());
        }
        let tail = rc4(&ep_bytes, PAID_EP_KEY_ASCII);
        let tail_text = String::from_utf8(tail).map_err(|_| invalid_paid_media())?;
        let trimmed = tail_text.trim();
        let parts: Vec<&str> = trimmed.split('-').collect();
        if parts.len() != 4 || parts.iter().any(|p| p.is_empty()) {
            return Err(invalid_paid_media());
        }
        if parts[1].len() != 32 || !parts[1].bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid_paid_media());
        }
        if !(10..=20).contains(&parts[3].len()) || !parts[3].bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid_paid_media());
        }
        let uid_digits = xmly_identifier(uid).map_err(|_| invalid_paid_media())?;

        let pairs = [
            ("buy_key", parts[0].to_string()),
            ("duration", (duration as i64).to_string()),
            ("sign", parts[1].to_string()),
            ("timestamp", parts[3].to_string()),
            ("token", parts[2].to_string()),
            ("uid", uid_digits),
            ("is_charge", "true".to_string()),
        ];
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in pairs.iter() {
            serializer.append_pair(k, v);
        }
        let query_string = serializer.finish();

        let host_raw = origin.host_str().ok_or_else(invalid_paid_media)?;
        let host_fmt = if host_raw.contains(':') {
            format!("[{}]", host_raw)
        } else {
            host_raw.to_string()
        };
        let mut base = format!("{}://{}", scheme, host_fmt);
        if let Some(port) = origin.port() {
            if port != 80 && port != 443 {
                base.push_str(&format!(":{}", port));
            }
        }
        Ok(format!(
            "{}/download/{}/{}?{}",
            base, version, filename, query_string
        ))
    })();

    result.map_err(|_| invalid_paid_media())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn encrypt_decrypt_roundtrip_and_newlines() {
        let key = play_key();
        let original = "{\"trackId\":\"123456\",\"playUrl64\":\"https://a.xmcdn.com/a.m4a\",\"note\":\"中文音频\"}";
        let encrypted = encrypt(original, &key).expect("encrypt");
        assert!(encrypted.ends_with('\n'));
        for line in encrypted.trim_end_matches('\n').split('\n') {
            assert!(line.len() <= 76);
            assert!(!line.contains('+') && !line.contains('/'));
        }
        let decrypted = decrypt(&encrypted, &key).expect("decrypt");
        assert_eq!(decrypted, original);

        // Also tolerate \r\n and url-safe characters.
        let crlf = encrypted.replace('\n', "\r\n");
        assert_eq!(decrypt(&crlf, &key).unwrap(), original);
    }

    #[test]
    fn activity_signature_sorted_and_lowercased() {
        let mut p1 = BTreeMap::new();
        p1.insert("timestamp".to_string(), "ABC123".to_string());
        p1.insert("deviceId".to_string(), "DevXYZ".to_string());
        let mut p2 = BTreeMap::new();
        p2.insert("deviceId".to_string(), "devxyz".to_string());
        p2.insert("timestamp".to_string(), "abc123".to_string());
        let expected_input =
            b"deviceid=devxyz&timestamp=abc123&q35435432sadks2i3546p2ndkcaqiwurhqfebt4kn";
        let expected = hex::encode(Md5::digest(expected_input));
        assert_eq!(expected, "e18917e02368983abf97d83cfe8abc18");
        assert_eq!(activity_signature(&p1), expected);
        assert_eq!(activity_signature(&p2), expected);
        assert_eq!(p1["timestamp"], "ABC123");
    }

    #[test]
    fn rc4_known_vector() {
        let out = rc4(b"Plaintext", b"Key");
        assert_eq!(hex::encode_upper(out), "BBF316E8D940AF0AD3");
    }

    #[test]
    fn paid_media_url_roundtrip() {
        let file_key = hex::decode(PAID_FILE_KEY_HEX).unwrap();
        let filename = "group1/abc/def_123.m4a";
        let file_id = encrypt(filename, &file_key).unwrap();

        let sign = "0123456789abcdef0123456789ABCDEF";
        let tail_plain = format!("buyKey1-{}-tok_abc-1700000000123", sign);
        let ep_bytes = rc4(tail_plain.as_bytes(), PAID_EP_KEY_ASCII);
        let ep = URL_SAFE_NO_PAD.encode(ep_bytes);

        let meta = json!({
            "fileId": file_id,
            "ep": ep,
            "domain": "https://cdn.example.com",
            "apiVersion": "1.2.3",
            "duration": 120.0
        });
        let url = paid_media_url(&meta, "123456").expect("paid url");
        assert!(url.starts_with("https://cdn.example.com/download/1.2.3/group1/abc/def_123.m4a?"));
        let parsed = url::Url::parse(&url).unwrap();
        let params: BTreeMap<String, String> = parsed
            .query_pairs()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(params.get("buy_key").map(|s| s.as_str()), Some("buyKey1"));
        assert_eq!(params.get("duration").map(|s| s.as_str()), Some("120"));
        assert_eq!(params.get("sign").map(|s| s.as_str()), Some(sign));
        assert_eq!(
            params.get("timestamp").map(|s| s.as_str()),
            Some("1700000000123")
        );
        assert_eq!(params.get("token").map(|s| s.as_str()), Some("tok_abc"));
        assert_eq!(params.get("uid").map(|s| s.as_str()), Some("123456"));
        assert_eq!(params.get("is_charge").map(|s| s.as_str()), Some("true"));

        // Reject path traversal / non-origin domain / bad duration.
        let mut bad = meta.clone();
        bad["domain"] = json!("https://cdn.example.com/subdir");
        assert!(paid_media_url(&bad, "123456").is_err());
        let mut bad_dur = meta.clone();
        bad_dur["duration"] = json!(0);
        assert!(paid_media_url(&bad_dur, "123456").is_err());
        assert_eq!(
            paid_media_url(&meta, "bad-id").unwrap_err().code,
            "invalid_paid_media"
        );
    }

    #[test]
    fn fresh_ticket_layout() {
        let creds = Credentials::new("12345&tok_abc", "device-1").unwrap();
        let ticket = fresh_ticket(&creds, None, Some(1_700_000_000));
        assert!(ticket.starts_with("TAC"));
        let body = URL_SAFE_NO_PAD.decode(&ticket[3..]).unwrap();
        assert_eq!(&body[0..4], &1_700_000_000u32.to_be_bytes());
        assert!(body.len() > 36 + 32);
    }
}
