use crate::error::AppError;
use crate::model::Track;
use crate::storage::AppStorage;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Port of Android AutoDownloadManager: baseline `seen` so enabling never backfills.
pub type CatalogueFetcher = dyn Fn(&str, &str) -> Result<Vec<Track>, AppError> + Send + Sync;

pub struct AutoDownloadManager {
    storage: Arc<AppStorage>,
    fetcher: Arc<CatalogueFetcher>,
    scanning: Mutex<HashSet<String>>,
}

impl AutoDownloadManager {
    pub fn new(storage: Arc<AppStorage>, fetcher: Arc<CatalogueFetcher>) -> Arc<Self> {
        Arc::new(Self {
            storage,
            fetcher,
            scanning: Mutex::new(HashSet::new()),
        })
    }

    pub fn enabled(&self, identity: &str, album_id: &str) -> bool {
        self.storage
            .state()
            .get("settings")
            .and_then(|s| s.get("autoDownloads"))
            .and_then(|s| s.get(identity))
            .and_then(|s| s.get(album_id))
            .and_then(|r| r.get("enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    pub fn albums(&self, identity: &str) -> Vec<String> {
        let st = self.storage.state();
        let mut out = Vec::new();
        if let Some(obj) = st
            .get("settings")
            .and_then(|s| s.get("autoDownloads"))
            .and_then(|s| s.get(identity))
            .and_then(|s| s.as_object())
        {
            for (k, v) in obj {
                if v.get("enabled").and_then(|b| b.as_bool()) == Some(true) {
                    out.push(k.clone());
                }
            }
        }
        out
    }

    pub fn set_enabled<F>(
        &self,
        identity: &str,
        album_id: &str,
        enabled: bool,
        fetch_seen: F,
    ) -> Result<(), AppError>
    where
        F: FnOnce() -> Result<Vec<String>, AppError>,
    {
        if !enabled {
            return self.write(identity, album_id, |r| {
                r["enabled"] = Value::Bool(false);
            });
        }
        let seen = fetch_seen()?;
        self.write(identity, album_id, |r| {
            r["enabled"] = Value::Bool(true);
            r["seen"] = Value::Array(seen.into_iter().map(Value::String).collect());
        })
    }

    pub fn scan<F, G>(
        &self,
        identity: &str,
        album_id: &str,
        has_task: G,
        mut enqueue: F,
    ) -> Result<usize, AppError>
    where
        G: Fn(&str) -> bool,
        F: FnMut(Vec<Track>) -> Result<(), AppError>,
    {
        if !self.enabled(identity, album_id) {
            return Ok(0);
        }
        let key = format!("{}/{}", identity, album_id);
        {
            let mut g = self
                .scanning
                .lock()
                .map_err(|_| AppError::new("lock", "扫描锁异常", false))?;
            if !g.insert(key.clone()) {
                return Ok(0);
            }
        }
        let result = self.scan_inner(identity, album_id, has_task, &mut enqueue);
        if let Ok(mut g) = self.scanning.lock() {
            g.remove(&key);
        }
        result
    }

    fn scan_inner<G, F>(
        &self,
        identity: &str,
        album_id: &str,
        has_task: G,
        enqueue: &mut F,
    ) -> Result<usize, AppError>
    where
        G: Fn(&str) -> bool,
        F: FnMut(Vec<Track>) -> Result<(), AppError>,
    {
        let st = self.storage.state();
        let rec = st
            .get("settings")
            .and_then(|s| s.get("autoDownloads"))
            .and_then(|s| s.get(identity))
            .and_then(|s| s.get(album_id))
            .cloned()
            .unwrap_or(json!({}));
        let mut seen: HashSet<String> = rec
            .get("seen")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let fetch = (self.fetcher)(identity, album_id)?;
        let fresh: Vec<Track> = fetch
            .iter()
            .filter(|t| !seen.contains(&t.id) && !has_task(&t.id))
            .cloned()
            .collect();
        let count = fresh.len();
        if !fresh.is_empty() {
            enqueue(fresh)?;
        }
        for t in &fetch {
            seen.insert(t.id.clone());
        }
        let merged: Vec<String> = seen.into_iter().collect();
        self.write(identity, album_id, |r| {
            r["seen"] = Value::Array(merged.into_iter().map(Value::String).collect());
        })?;
        Ok(count)
    }

    fn write<F: FnOnce(&mut Value)>(
        &self,
        identity: &str,
        album_id: &str,
        f: F,
    ) -> Result<(), AppError> {
        let id = identity.to_string();
        let aid = album_id.to_string();
        self.storage.transaction(move |s| {
            if !s.get("settings").map(|v| v.is_object()).unwrap_or(false) {
                s["settings"] = json!({});
            }
            if !s["settings"]
                .get("autoDownloads")
                .map(|v| v.is_object())
                .unwrap_or(false)
            {
                s["settings"]["autoDownloads"] = json!({});
            }
            if !s["settings"]["autoDownloads"]
                .get(&id)
                .map(|v| v.is_object())
                .unwrap_or(false)
            {
                s["settings"]["autoDownloads"][&id] = json!({});
            }
            if !s["settings"]["autoDownloads"][&id]
                .get(&aid)
                .map(|v| v.is_object())
                .unwrap_or(false)
            {
                s["settings"]["autoDownloads"][&id][&aid] = json!({});
            }
            f(&mut s["settings"]["autoDownloads"][&id][&aid]);
            Ok(())
        })
    }
}
