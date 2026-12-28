use crate::error::AppError;
use crate::model::Track;
use crate::storage::AppStorage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

const PENDING_KEY: &str = "pendingHistory";
const MAX_PENDING: usize = 256;
const DROP_ON_ERROR: [&str; 1] = ["invalid_history"];

/// One queued cloud listening record (mirrors Kotlin `model.HistoryRecord`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryRecord {
    pub track: Track,
    #[serde(rename = "positionSeconds")]
    pub position_seconds: f64,
    #[serde(rename = "updatedAt")]
    pub updated_at: i64,
}

/// Durable queue for cloud listening progress, stored at
/// `library.<identity>.pendingHistory` exactly like Android `HistorySync`.
pub struct HistorySync {
    storage: Arc<AppStorage>,
}

impl HistorySync {
    pub fn new(storage: Arc<AppStorage>) -> Arc<Self> {
        Arc::new(Self { storage })
    }

    /// Stores the newest progress snapshot for `track`'s album.
    pub fn record(
        &self,
        identity: &str,
        track: &Track,
        position_seconds: f64,
        started_at_ms: i64,
        ended_at_ms: i64,
    ) -> Result<(), AppError> {
        let album = album_key(track);
        if album.is_empty() || !track.id.starts_with("xmly:") {
            return Ok(());
        }
        if !position_seconds.is_finite() || position_seconds < 0.0 {
            return Ok(());
        }
        if started_at_ms <= 0 || started_at_ms > ended_at_ms {
            return Ok(());
        }
        let entry = json!({
            "track": track_to_json(track),
            "position": position_seconds,
            "startedAt": started_at_ms,
            "endedAt": ended_at_ms,
        });
        self.storage.transaction(|state| {
            let root = state
                .as_object_mut()
                .ok_or_else(|| AppError::new("corrupt", "资料格式无效，未保存更改", true))?;
            let library = root
                .entry("library".to_string())
                .or_insert_with(|| json!({}));
            if !library.is_object() {
                *library = json!({});
            }
            let account = library
                .as_object_mut()
                .unwrap()
                .entry(identity.to_string())
                .or_insert_with(|| json!({}));
            if !account.is_object() {
                *account = json!({});
            }
            let pending = account
                .as_object_mut()
                .unwrap()
                .entry(PENDING_KEY.to_string())
                .or_insert_with(|| json!({}));
            if !pending.is_object() {
                *pending = json!({});
            }
            let pending_map = pending.as_object_mut().unwrap();
            pending_map.insert(album, entry);
            if pending_map.len() > MAX_PENDING {
                let mut by_ended: Vec<(String, i64)> = pending_map
                    .iter()
                    .map(|(k, v)| {
                        let ended = v.get("endedAt").and_then(Value::as_i64).unwrap_or(0);
                        (k.clone(), ended)
                    })
                    .collect();
                by_ended.sort_by_key(|(_, ended)| *ended);
                let excess = pending_map.len() - MAX_PENDING;
                for (key, _) in by_ended.into_iter().take(excess) {
                    pending_map.remove(&key);
                }
            }
            Ok(())
        })
    }

    /// Queued snapshots, newest first.
    pub fn pending(&self, identity: &str) -> Vec<HistoryRecord> {
        let Some(node) = self.pending_node(identity) else {
            return Vec::new();
        };
        let mut records = Vec::new();
        if let Some(map) = node.as_object() {
            for entry in map.values() {
                let Some(track_value) = entry.get("track") else {
                    continue;
                };
                let Some(track) = track_from_json(track_value) else {
                    continue;
                };
                records.push(HistoryRecord {
                    track,
                    position_seconds: entry.get("position").and_then(Value::as_f64).unwrap_or(0.0),
                    updated_at: entry.get("endedAt").and_then(Value::as_i64).unwrap_or(0),
                });
            }
        }
        records.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        records
    }

    pub fn pending_count(&self, identity: &str) -> usize {
        self.pending_node(identity)
            .and_then(|n| n.as_object().map(|m| m.len()))
            .unwrap_or(0)
    }

    /// Uploads queued snapshots and returns how many are still queued.
    ///
    /// `upload(track, position_seconds, started_at_ms, ended_at_ms)` mirrors
    /// Kotlin `XmlyHistory.sync`. Validation failures (`invalid_history`) are
    /// dropped so a poison record cannot block the queue; network/server errors
    /// stay queued for a later retry (no blind immediate replay).
    pub fn flush(
        &self,
        identity: &str,
        upload: &dyn Fn(&Track, f64, i64, i64) -> Result<(), AppError>,
    ) -> Result<usize, AppError> {
        let Some(node) = self.pending_node(identity) else {
            return Ok(0);
        };
        let Some(map) = node.as_object() else {
            return Ok(0);
        };
        let keys: Vec<String> = map.keys().cloned().collect();
        for key in keys {
            let state = self.storage.state();
            let entry = state
                .get("library")
                .and_then(|l| l.get(identity))
                .and_then(|a| a.get(PENDING_KEY))
                .and_then(|p| p.get(&key))
                .cloned();
            let Some(entry) = entry else {
                continue;
            };
            let Some(track) = entry.get("track").and_then(track_from_json) else {
                continue;
            };
            let position = entry.get("position").and_then(Value::as_f64).unwrap_or(0.0);
            let started_at = entry.get("startedAt").and_then(Value::as_i64).unwrap_or(0);
            let ended_at = entry.get("endedAt").and_then(Value::as_i64).unwrap_or(0);
            match upload(&track, position, started_at, ended_at) {
                Ok(()) => self.remove_if_unchanged(identity, &key, &entry)?,
                Err(error) => {
                    if DROP_ON_ERROR.contains(&error.code.as_str()) {
                        self.remove_if_unchanged(identity, &key, &entry)?;
                    }
                }
            }
        }
        Ok(self.pending_count(identity))
    }

    /// Convenience wrapper matching the `(identity, track_id, position_ms)` callback shape.
    pub fn sync_with(
        &self,
        identity: &str,
        upload: &dyn Fn(&str, &str, i64) -> Result<(), AppError>,
    ) -> Result<usize, AppError> {
        self.flush(identity, &|track,
                               position_seconds,
                               _started_at,
                               _ended_at| {
            upload(
                identity,
                &track.id,
                (position_seconds * 1000.0).round() as i64,
            )
        })
    }

    /// Compare-and-remove: only deletes [key] when the stored entry is still
    /// the exact snapshot just uploaded, preserving newer progress recorded
    /// while the upload request was in flight.
    fn remove_if_unchanged(
        &self,
        identity: &str,
        key: &str,
        uploaded_entry: &Value,
    ) -> Result<(), AppError> {
        self.storage.transaction(|state| {
            if let Some(pending) = state
                .get_mut("library")
                .and_then(|l| l.get_mut(identity))
                .and_then(|a| a.get_mut(PENDING_KEY))
                .and_then(Value::as_object_mut)
            {
                if pending
                    .get(key)
                    .map(|cur| cur == uploaded_entry)
                    .unwrap_or(false)
                {
                    pending.remove(key);
                }
            }
            Ok(())
        })
    }

    fn pending_node(&self, identity: &str) -> Option<Value> {
        let state = self.storage.state();
        state
            .get("library")
            .and_then(|l| l.get(identity))
            .and_then(|a| a.get(PENDING_KEY))
            .filter(|v| v.is_object())
            .cloned()
    }
}

fn album_key(track: &Track) -> String {
    let raw = track.album_id.trim();
    let digits = raw.strip_prefix("xmly:").unwrap_or(raw).trim();
    if digits.is_empty() {
        String::new()
    } else {
        digits.to_string()
    }
}

/// Matches `PlaySession.trackToJson` on Android so persisted JSON is identical.
fn track_to_json(track: &Track) -> Value {
    let number = if !track.number.is_empty() {
        track.number.trim_start_matches("xmly:").to_string()
    } else {
        track.id.trim_start_matches("xmly:").to_string()
    };
    json!({
        "number": number,
        "title": track.title,
        "artist": track.artist,
        "album": track.album,
        "album_id": album_key(track),
        "duration": track.duration,
        "order_no": track.order_no,
        "episode": track.episode,
        "is_paid": track.is_paid,
        "is_authorized": track.is_authorized,
        "cover_url": track.cover_url,
    })
}

fn track_from_json(value: &Value) -> Option<Track> {
    if !value.is_object() {
        return None;
    }
    let number = match value.get("number") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    if number.is_empty() {
        return None;
    }
    let opt_non_negative_i32 = |key: &str| -> Option<i32> {
        value
            .get(key)
            .and_then(Value::as_i64)
            .filter(|v| *v >= 0 && *v <= i32::MAX as i64)
            .map(|v| v as i32)
    };
    Some(Track {
        id: format!("xmly:{}", number),
        number,
        title: value
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        artist: value
            .get("artist")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        album: value
            .get("album")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        album_id: value
            .get("album_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        duration: value.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
        order_no: opt_non_negative_i32("order_no"),
        episode: opt_non_negative_i32("episode"),
        is_paid: value.get("is_paid").and_then(Value::as_bool),
        is_authorized: value.get("is_authorized").and_then(Value::as_bool),
        cover_url: value
            .get("cover_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        intro: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use uuid::Uuid;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_track(number: &str, album_id: &str) -> Track {
        let mut t = Track::from_number(number).unwrap();
        t.album_id = album_id.to_string();
        t.title = "第一集".into();
        t.duration = 300.0;
        t
    }

    #[test]
    fn keeps_latest_per_album_and_bounds_queue() {
        let root = std::env::temp_dir().join(format!("yueting-history-{}", Uuid::new_v4()));
        let guard = TempDir(root.clone());
        let store = AppStorage::open(&root).unwrap();
        let sync = HistorySync::new(store.clone());
        sync.record("account-1", &make_track("101", "998"), 10.0, 1_000, 2_000)
            .unwrap();
        sync.record("account-1", &make_track("101", "998"), 42.0, 3_000, 4_000)
            .unwrap();
        let pending = sync.pending("account-1");
        assert_eq!(pending.len(), 1);
        assert!((pending[0].position_seconds - 42.0).abs() < 0.001);
        assert_eq!(pending[0].updated_at, 4_000);

        // Invalid bounds ignored.
        sync.record("account-1", &make_track("101", "998"), -1.0, 1_000, 2_000)
            .unwrap();
        sync.record("account-1", &make_track("102", ""), 5.0, 1_000, 2_000)
            .unwrap();
        assert_eq!(sync.pending_count("account-1"), 1);

        for index in 0..300 {
            let t = make_track(&(1000 + index).to_string(), &(5000 + index).to_string());
            sync.record(
                "account-1",
                &t,
                index as f64,
                index * 1000 + 1,
                index * 1000 + 2,
            )
            .unwrap();
        }
        assert_eq!(sync.pending_count("account-1"), 256);
        let numbers: Vec<String> = sync
            .pending("account-1")
            .into_iter()
            .map(|r| r.track.number)
            .collect();
        assert!(numbers.contains(&"1299".to_string()));
        assert!(!numbers.contains(&"1000".to_string()));

        // Upload retry & drop semantics.
        let remaining = sync
            .flush("account-1", &|_, _, _, _| {
                Err(AppError::transient("network", "offline"))
            })
            .unwrap();
        assert_eq!(remaining, 256);
        let remaining = sync
            .flush("account-1", &|track, _, _, _| {
                if track.number == "1299" {
                    Err(AppError::new("invalid_history", "bad", true))
                } else {
                    Ok(())
                }
            })
            .unwrap();
        assert_eq!(remaining, 0);
        store.close();
        drop(guard);
    }

    #[test]
    fn upload_success_does_not_delete_newer_snapshot_written_mid_flight() {
        let root = std::env::temp_dir().join(format!("yueting-history-{}", Uuid::new_v4()));
        let guard = TempDir(root.clone());
        let store = AppStorage::open(&root).unwrap();
        let sync = HistorySync::new(store.clone());
        sync.record("account-1", &make_track("101", "998"), 100.0, 1_000, 4_000)
            .unwrap();

        let sync_ref = &sync;
        let track = make_track("101", "998");
        let remaining = sync
            .flush("account-1", &move |_, _, _, _| {
                // Simulate new playback progress landing while the HTTP POST is in flight.
                sync_ref.record("account-1", &track, 105.0, 4_100, 6_000)?;
                Ok(())
            })
            .unwrap();

        assert_eq!(
            remaining, 1,
            "newer snapshot written during upload must stay queued"
        );
        assert!((sync.pending("account-1")[0].position_seconds - 105.0).abs() < 0.001);
        store.close();
        drop(guard);
    }
}
