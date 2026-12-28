use crate::model::Track;
use crate::storage::AppStorage;
use serde_json::{json, Value};
use std::sync::Arc;

fn opt_i32(v: &Value) -> Option<i32> {
    if v.is_null() {
        None
    } else {
        v.as_i64().map(|n| n as i32)
    }
}
fn opt_bool(v: &Value) -> Option<bool> {
    if v.is_null() {
        None
    } else {
        v.as_bool()
    }
}

/// Storage JSON layout matching Android PlaySession.trackToJson (snake_case keys).
pub fn track_to_storage_json(t: &Track) -> Value {
    json!({
        "number": t.number,
        "title": t.title,
        "artist": t.artist,
        "album": t.album,
        "album_id": t.album_id,
        "duration": t.duration,
        "order_no": t.order_no,
        "episode": t.episode,
        "is_paid": t.is_paid,
        "is_authorized": t.is_authorized,
        "cover_url": t.cover_url,
    })
}

pub fn track_from_storage_json(v: &Value) -> Option<Track> {
    let number = v.get("number")?.as_str()?.to_string();
    if number.is_empty() {
        return None;
    }
    Some(Track {
        id: format!("xmly:{}", number),
        number,
        title: v
            .get("title")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        artist: v
            .get("artist")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        album: v
            .get("album")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        album_id: v
            .get("album_id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        duration: v.get("duration").and_then(|x| x.as_f64()).unwrap_or(0.0),
        order_no: opt_i32(v.get("order_no").unwrap_or(&Value::Null)),
        episode: opt_i32(v.get("episode").unwrap_or(&Value::Null)),
        is_paid: opt_bool(v.get("is_paid").unwrap_or(&Value::Null)),
        is_authorized: opt_bool(v.get("is_authorized").unwrap_or(&Value::Null)),
        cover_url: v
            .get("cover_url")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        intro: String::new(),
    })
}

pub fn save_play_session(
    store: &Arc<AppStorage>,
    track: &Track,
    queue: &[Track],
    index: usize,
    position_ms: i64,
    quality: &str,
) {
    let centre = index.min(queue.len().saturating_sub(1));
    let from = centre.saturating_sub(40);
    let to = (centre + 40).min(queue.len().saturating_sub(1));
    let rows: Vec<Value> = if queue.is_empty() {
        Vec::new()
    } else {
        queue[from..=to].iter().map(track_to_storage_json).collect()
    };
    let val = json!({
        "track": track_to_storage_json(track),
        "index": index,
        "position_ms": position_ms.max(0),
        "quality": quality,
        "queue": rows,
    });
    let _ = store.transaction(|s| {
        s["queue"] = val.clone();
        Ok(())
    });
}

pub fn clear_play_session(store: &Arc<AppStorage>) {
    let _ = store.transaction(|s| {
        s["queue"] = json!({});
        Ok(())
    });
}

pub fn load_play_session(store: &Arc<AppStorage>) -> Option<(Track, Vec<Track>, usize, i64)> {
    let st = store.state();
    let q = st.get("queue")?;
    let track = track_from_storage_json(q.get("track")?)?;
    let mut rows: Vec<Track> = q
        .get("queue")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(track_from_storage_json).collect())
        .unwrap_or_default();
    if !rows.iter().any(|t| t.id == track.id) {
        rows.insert(0, track.clone());
    }
    let idx_in_rows = rows.iter().position(|t| t.id == track.id).unwrap_or(0);
    let pos = q
        .get("position_ms")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0);
    Some((track, rows, idx_in_rows, pos))
}

pub fn remember_position(
    store: &Arc<AppStorage>,
    identity: &str,
    track: &Track,
    position_seconds: f64,
) {
    if track.album_id.is_empty() || !position_seconds.is_finite() {
        return;
    }
    let pos = position_seconds.clamp(0.0, 2_147_483_647.0);
    let now = chrono::Utc::now().timestamp_millis();
    let entry = json!({
        "number": track.number,
        "title": track.title,
        "album": track.album,
        "album_id": track.album_id,
        "cover_url": track.cover_url.clone().unwrap_or_default(),
        "position": pos,
        "at": now,
    });
    let album = track.album_id.clone();
    let id = identity.to_string();
    let _ = store.transaction(|s| {
        if !s.get("library").map(|v| v.is_object()).unwrap_or(false) {
            s["library"] = json!({});
        }
        if !s["library"]
            .get(&id)
            .map(|v| v.is_object())
            .unwrap_or(false)
        {
            s["library"][&id] = json!({});
        }
        let existing = s["library"][&id]
            .get("positions")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut per_album: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        per_album.insert(album.clone(), 1);
        let mut kept = vec![entry.clone()];
        for row in existing {
            let row_album = row
                .get("album_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let row_num = row.get("number").and_then(|v| v.as_str()).unwrap_or("");
            if row_album == album && row_num == track.number {
                continue;
            }
            let cnt = per_album.get(&row_album).copied().unwrap_or(0);
            if cnt >= 20 {
                continue;
            }
            per_album.insert(row_album, cnt + 1);
            kept.push(row);
        }
        kept.truncate(2000);
        s["library"][&id]["positions"] = Value::Array(kept);
        Ok(())
    });
}

pub fn position_for_number(store: &Arc<AppStorage>, identity: &str, number: &str) -> Option<i64> {
    let st = store.state();
    let arr = st
        .get("library")?
        .get(identity)?
        .get("positions")?
        .as_array()?;
    for row in arr {
        if row.get("number").and_then(|v| v.as_str()) == Some(number) {
            let sec = row.get("position").and_then(|v| v.as_f64()).unwrap_or(0.0);
            return Some((sec * 1000.0) as i64);
        }
    }
    None
}

pub fn position_with_time(
    store: &Arc<AppStorage>,
    identity: &str,
    number: &str,
) -> Option<(i64, i64)> {
    let st = store.state();
    let arr = st
        .get("library")?
        .get(identity)?
        .get("positions")?
        .as_array()?;
    for row in arr {
        if row.get("number").and_then(|v| v.as_str()) == Some(number) {
            let sec = row.get("position").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let at = row.get("at").and_then(|v| v.as_i64()).unwrap_or(0);
            return Some(((sec * 1000.0).round() as i64, at));
        }
    }
    None
}
pub fn add_local_history(store: &Arc<AppStorage>, identity: &str, track: &Track, position_ms: i64) {
    let id = identity.to_string();
    let mut val = track_to_storage_json(track);
    val["position_ms"] = json!(position_ms.max(0));
    let _ = store.transaction(|s| {
        if !s.get("library").map(|v| v.is_object()).unwrap_or(false) {
            s["library"] = json!({});
        }
        if !s["library"]
            .get(&id)
            .map(|v| v.is_object())
            .unwrap_or(false)
        {
            s["library"][&id] = json!({});
        }
        let existing = s["library"][&id]
            .get("historyTracks")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut kept: Vec<Value> = vec![val.clone()];
        for row in existing {
            if row.get("number").and_then(|x| x.as_str()) == Some(&track.number) {
                continue;
            }
            kept.push(row);
            if kept.len() >= 300 {
                break;
            }
        }
        s["library"][&id]["historyTracks"] = Value::Array(kept);
        Ok(())
    });
}

pub fn local_history(store: &Arc<AppStorage>, identity: &str) -> Vec<(Track, i64)> {
    let st = store.state();
    let arr = st
        .get("library")
        .and_then(|l| l.get(identity))
        .and_then(|l| l.get("historyTracks"))
        .and_then(|v| v.as_array());
    let mut out = Vec::new();
    if let Some(arr) = arr {
        for row in arr {
            if let Some(t) = track_from_storage_json(row) {
                let pos = row.get("position_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                out.push((t, pos));
            }
        }
    }
    out
}

pub fn clear_local_history(store: &Arc<AppStorage>, identity: &str) {
    let id = identity.to_string();
    let _ = store.transaction(|s| {
        if s.get("library").and_then(|l| l.get(&id)).is_some() {
            s["library"][&id]["historyTracks"] = Value::Array(Vec::new());
        }
        Ok(())
    });
}

pub fn add_bookmark(store: &Arc<AppStorage>, identity: &str, track: &Track, position_ms: i64) {
    let id = identity.to_string();
    let entry = json!({
        "track": track_to_storage_json(track),
        "position": position_ms.max(0),
        "at": chrono::Utc::now().timestamp_millis(),
        "note": "",
    });
    let _ = store.transaction(|s| {
        if !s.get("library").map(|v| v.is_object()).unwrap_or(false) {
            s["library"] = json!({});
        }
        if !s["library"]
            .get(&id)
            .map(|v| v.is_object())
            .unwrap_or(false)
        {
            s["library"][&id] = json!({});
        }
        let existing = s["library"][&id]
            .get("bookmarks")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut kept = vec![entry.clone()];
        for row in existing {
            let same = row
                .get("track")
                .and_then(|t| t.get("number"))
                .and_then(|n| n.as_str())
                == Some(track.number.as_str());
            if !same {
                kept.push(row);
            }
        }
        s["library"][&id]["bookmarks"] = Value::Array(kept);
        Ok(())
    });
}

pub fn local_bookmarks(store: &Arc<AppStorage>, identity: &str) -> Vec<Track> {
    let st = store.state();
    let arr = st
        .get("library")
        .and_then(|l| l.get(identity))
        .and_then(|l| l.get("bookmarks"))
        .and_then(|v| v.as_array());
    arr.map(|rows| {
        rows.iter()
            .filter_map(|r| r.get("track").and_then(track_from_storage_json))
            .collect()
    })
    .unwrap_or_default()
}
