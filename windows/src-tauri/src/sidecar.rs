use std::fs;
use std::io::Read;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::error::AppError;
use crate::logging;
use crate::model::{Album, Track};

pub const COVER_FILE: &str = "cover.jpg";
pub const METADATA_FILE: &str = "metadata.json";

const MAX_COVER_BYTES: u64 = 10 * 1024 * 1024;

pub fn cover_url_of(album: Option<&Album>, track: &Track) -> Option<String> {
    if let Some(album) = album {
        if let Some(url) = &album.cover_url {
            if !url.trim().is_empty() {
                return Some(url.clone());
            }
        }
    }
    track
        .cover_url
        .as_ref()
        .filter(|url| !url.trim().is_empty())
        .cloned()
}

fn epoch_millis(value: &Value) -> Option<i64> {
    let raw = if let Some(n) = value.as_i64() {
        n
    } else if let Some(n) = value.as_u64() {
        i64::try_from(n).ok()?
    } else if let Some(s) = value.as_str() {
        s.trim().parse::<i64>().ok()?
    } else {
        return None;
    };
    if raw <= 0 {
        return None;
    }
    Some(if raw < 100_000_000_000 {
        raw * 1000
    } else {
        raw
    })
}

/// Builds the JSON document Audiobookshelf reads for book-level metadata.
///
/// Mirrors Android's `AlbumSidecar.metadataJson`: no `authors` field, dates in
/// UTC `YYYY-MM-DD` restricted to years 2000..=2100.
pub fn metadata_json(album: Option<&Album>, track: &Track) -> String {
    let mut map = Map::new();

    let title = album
        .map(|a| a.title.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&track.album);
    if !title.trim().is_empty() {
        map.insert("title".to_string(), Value::String(title.trim().to_string()));
    }

    let narrator = album
        .map(|a| a.artist.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&track.artist);
    if !narrator.trim().is_empty() {
        map.insert("narrators".to_string(), json!([narrator.trim()]));
    }

    if let Some(album) = album {
        if !album.intro.trim().is_empty() {
            map.insert(
                "description".to_string(),
                Value::String(album.intro.clone()),
            );
        }

        if let Some(category) = album
            .raw
            .get("categoryTitle")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            let trimmed = category.trim();
            map.insert("genres".to_string(), json!([trimmed]));
            map.insert("tags".to_string(), json!([trimmed]));
        }

        let created = album.raw.get("createdAt").filter(|v| !v.is_null());
        let stamp_value = created.or_else(|| album.raw.get("publishTime"));
        if let Some(stamp) = stamp_value.and_then(epoch_millis) {
            if let Some(dt) = chrono::DateTime::from_timestamp_millis(stamp) {
                let text = dt.format("%Y-%m-%d").to_string();
                if let Some(year) = text.get(..4).and_then(|y| y.parse::<i32>().ok()) {
                    if (2000..=2100).contains(&year) {
                        map.insert("publishedDate".to_string(), Value::String(text));
                        map.insert("publishedYear".to_string(), json!(year));
                    }
                }
            }
        }
    }

    serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_else(|_| "{}".to_string())
}

/// Downloads `cover.jpg` into `dir` unless a non-empty one already exists.
/// Only JPEG payloads (`FF D8` magic) are written; other formats are skipped
/// and logged rather than saved with a wrong `.jpg` extension.
pub fn write_cover(
    dir: &Path,
    url: &str,
    client: &reqwest::blocking::Client,
) -> Result<bool, AppError> {
    let target = dir.join(COVER_FILE);
    if let Ok(meta) = fs::metadata(&target) {
        if meta.is_file() && meta.len() > 0 {
            return Ok(false);
        }
    }

    let mut response = client
        .get(url)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .map_err(AppError::from)?;
    if !response.status().is_success() {
        return Err(AppError::transient(
            "cover_http",
            format!("下载封面失败 HTTP {}", response.status().as_u16()),
        ));
    }
    if let Some(len) = response.content_length() {
        if len > MAX_COVER_BYTES {
            logging::warn("download", &format!("封面超过 10MB，已跳过: {}", url));
            return Ok(false);
        }
    }

    let mut bytes = Vec::new();
    response
        .by_ref()
        .take(MAX_COVER_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_COVER_BYTES {
        logging::warn("download", &format!("封面超过 10MB，已跳过: {}", url));
        return Ok(false);
    }
    if bytes.len() < 2 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        logging::warn("download", &format!("封面不是 JPEG 格式，已跳过: {}", url));
        return Ok(false);
    }

    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{}.part", COVER_FILE));
    if let Err(err) = fs::write(&tmp, &bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::from(err));
    }
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&target);
        fs::rename(&tmp, &target)?;
    }
    Ok(true)
}

/// Overwrites `metadata.json` in `dir`.
pub fn write_metadata(dir: &Path, album: Option<&Album>, track: &Track) -> Result<(), AppError> {
    fs::create_dir_all(dir)?;
    let content = metadata_json(album, track);
    fs::write(dir.join(METADATA_FILE), content)?;
    Ok(())
}

/// Writes enabled sidecars into the album's real destination folder.
/// Sidecar failures are logged and never fail the finished download.
pub fn write_album_sidecars(
    dir: &Path,
    album: Option<&Album>,
    track: &Track,
    download_cover: bool,
    abs_metadata: bool,
    client: &reqwest::blocking::Client,
) {
    if download_cover {
        if let Some(url) = cover_url_of(album, track) {
            match write_cover(dir, &url, client) {
                Ok(true) => logging::info("download", "cover.jpg saved"),
                Ok(false) => {}
                Err(err) => {
                    logging::warn("download", &format!("cover.jpg 写入失败: {}", err.message))
                }
            }
        }
    }
    if abs_metadata {
        if let Err(err) = write_metadata(dir, album, track) {
            logging::warn(
                "download",
                &format!("metadata.json 写入失败: {}", err.message),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_matches_android_fields() {
        let album = Album {
            id: "a1".to_string(),
            title: " 书 ".to_string(),
            artist: " 播者 ".to_string(),
            intro: "简介".to_string(),
            cover_url: Some("https://example.com/c.jpg".to_string()),
            total: 1,
            raw: json!({"categoryTitle": "悬疑", "createdAt": 1_704_067_200_000i64}),
        };
        let track = Track {
            album: "回退专辑".to_string(),
            artist: "回退主播".to_string(),
            ..Default::default()
        };
        let text = metadata_json(Some(&album), &track);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["title"], "书");
        assert_eq!(v["narrators"], json!(["播者"]));
        assert_eq!(v["description"], "简介");
        assert_eq!(v["genres"], json!(["悬疑"]));
        assert_eq!(v["tags"], json!(["悬疑"]));
        assert_eq!(v["publishedDate"], "2024-01-01");
        assert_eq!(v["publishedYear"], 2024);
        assert!(v.get("authors").is_none());
        assert!(v.get("author").is_none());
    }

    #[test]
    fn metadata_fallbacks_and_sec_epoch() {
        let track = Track {
            album: "回退专辑".to_string(),
            artist: "回退主播".to_string(),
            ..Default::default()
        };
        let text = metadata_json(None, &track);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["title"], "回退专辑");
        assert_eq!(v["narrators"], json!(["回退主播"]));
        assert!(v.get("publishedDate").is_none());

        let mut album = Album {
            title: String::new(),
            raw: json!({"publishTime": "1704067200"}),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&metadata_json(Some(&album), &track)).unwrap();
        assert_eq!(v["publishedDate"], "2024-01-01");
        album.raw = json!({"createdAt": 1_000_000_000_000_000i64, "publishTime": 1704067200i64});
        let v: Value = serde_json::from_str(&metadata_json(Some(&album), &track)).unwrap();
        assert!(v.get("publishedDate").is_none());
    }
}
