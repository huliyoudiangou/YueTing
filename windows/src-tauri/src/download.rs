use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use crate::download_options::MAX_PARALLEL;
use crate::download_options::{folder_name, render, DownloadOptions, FORMAT_MP3};
use crate::error::AppError;
use crate::logging;
use crate::model::{Album, ResolvedAudio, Track};
use crate::mp3::{transcode_to_mp3, Mp3Tags};
use crate::sidecar;

pub const STATE_QUEUED: &str = "QUEUED";
pub const STATE_RUNNING: &str = "RUNNING";
pub const STATE_PAUSED: &str = "PAUSED";
pub const STATE_DONE: &str = "DONE";
pub const STATE_FAILED: &str = "FAILED";

const DEFAULT_QUALITY: &str = "auto";
const AUDIO_EXTENSIONS: [&str; 4] = ["mp3", "m4a", "aac", "flac"];
const MAX_EMBED_COVER_BYTES: u64 = 5 * 1024 * 1024;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn clean_opt(value: Option<String>) -> Option<String> {
    value.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed == "null" {
            None
        } else {
            Some(s)
        }
    })
}

fn de_opt_clean_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    Ok(match raw {
        Some(Value::String(s)) => clean_opt(Some(s)),
        _ => None,
    })
}

fn default_state() -> String {
    STATE_QUEUED.to_string()
}

fn de_state<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    Ok(match s.as_str() {
        STATE_QUEUED | STATE_RUNNING | STATE_PAUSED | STATE_DONE | STATE_FAILED => s,
        _ => STATE_QUEUED.to_string(),
    })
}

/// One offline episode row, serialized to `state.json`'s `downloads` array and
/// emitted to the frontend using camelCase keys. Contains no secret keys
/// (`token`, `headers`, `cookie`, `device_id` never appear here).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTask {
    pub track: Track,
    pub path: String,
    #[serde(
        default,
        alias = "request_quality",
        deserialize_with = "de_opt_clean_string"
    )]
    pub request_quality: Option<String>,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub received: u64,
    #[serde(default)]
    pub total: u64,
    #[serde(default = "default_state", deserialize_with = "de_state")]
    pub state: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "de_opt_clean_string"
    )]
    pub error: Option<String>,
    #[serde(default, alias = "account_identity")]
    pub account_identity: String,
}

impl DownloadTask {
    pub fn id(&self) -> &str {
        &self.track.id
    }

    pub fn progress(&self) -> f32 {
        if self.state == STATE_DONE {
            return 1.0;
        }
        if self.total > 0 {
            return (self.received as f64 / self.total as f64).clamp(0.0, 1.0) as f32;
        }
        0.0
    }
}

pub struct DownloadCallbacks {
    pub resolve: std::sync::Arc<
        dyn Fn(
                &crate::model::Track,
                &str,
                &str,
            ) -> Result<crate::model::ResolvedAudio, crate::error::AppError>
            + Send
            + Sync,
    >,
    pub options: std::sync::Arc<dyn Fn() -> DownloadOptions + Send + Sync>,
    pub default_dir: std::sync::Arc<dyn Fn() -> std::path::PathBuf + Send + Sync>,
    pub on_running: std::sync::Arc<dyn Fn(bool) + Send + Sync>,
    pub on_changed: std::sync::Arc<dyn Fn() + Send + Sync>,
    pub album_info: std::sync::Arc<
        dyn Fn(&str) -> Result<crate::model::Album, crate::error::AppError> + Send + Sync,
    >,
}

struct ManagerState {
    tasks: Vec<DownloadTask>,
    running_ids: HashSet<String>,
    cancel_flags: HashMap<String, Arc<AtomicBool>>,
    pump_active: bool,
    last_persist: Instant,
}

/// Queue-based download manager backed by `std::thread` + `Mutex`/`Condvar`
/// and `reqwest::blocking` transfers (Windows local filesystem only).
pub struct DownloadManager {
    callbacks: DownloadCallbacks,
    state: Arc<Mutex<ManagerState>>,
    cv: Arc<Condvar>,
    store: Mutex<Option<Arc<crate::storage::AppStorage>>>,
    persist_lock: Mutex<()>,
    http: reqwest::blocking::Client,
    album_cache: Mutex<HashMap<String, Album>>,
    sidecar_lock: Mutex<()>,
    default_quality: Mutex<String>,
    self_weak: OnceLock<Weak<DownloadManager>>,
}

impl DownloadManager {
    pub fn new(callbacks: DownloadCallbacks, initial_tasks: Vec<DownloadTask>) -> Arc<Self> {
        let http = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());

        let mut restored: Vec<DownloadTask> = Vec::new();
        for mut task in initial_tasks {
            if task.path.is_empty() || task.track.number.is_empty() {
                continue;
            }
            task.request_quality = clean_opt(task.request_quality);
            task.error = clean_opt(task.error);
            // A fresh process runs nothing: stale RUNNING/QUEUED rows become PAUSED.
            if task.state == STATE_RUNNING || task.state == STATE_QUEUED {
                task.state = STATE_PAUSED.to_string();
            }
            restored.push(task);
        }
        // Drop DONE rows pointing at files that no longer exist.
        restored.retain(|t| t.state != STATE_DONE || Path::new(&t.path).is_file());

        let mgr = Arc::new(Self {
            callbacks,
            state: Arc::new(Mutex::new(ManagerState {
                tasks: restored,
                running_ids: HashSet::new(),
                cancel_flags: HashMap::new(),
                pump_active: false,
                last_persist: Instant::now(),
            })),
            cv: Arc::new(Condvar::new()),
            store: Mutex::new(None),
            persist_lock: Mutex::new(()),
            http,
            album_cache: Mutex::new(HashMap::new()),
            sidecar_lock: Mutex::new(()),
            default_quality: Mutex::new(DEFAULT_QUALITY.to_string()),
            self_weak: OnceLock::new(),
        });
        let _ = mgr.self_weak.set(Arc::downgrade(&mgr));
        mgr
    }

    /// Attaches `AppStorage` for persistence into `state.json` key `"downloads"`.
    pub fn attach_storage(&self, store: Arc<crate::storage::AppStorage>) {
        *lock(&self.store) = Some(store);
        self.persist_now();
    }

    /// Overrides the global quality string (`"auto"` by default) used when a
    /// task has no `requestQuality` override.
    pub fn set_default_quality(&self, quality: String) {
        if !quality.trim().is_empty() {
            *lock(&self.default_quality) = quality;
        }
    }

    // ------------------------------------------------------------- public API

    pub fn enqueue(
        &self,
        tracks: Vec<Track>,
        quality: Option<String>,
        account_identity: &str,
    ) -> usize {
        if tracks.is_empty() {
            return 0;
        }
        let shape = (self.callbacks.options)();
        let base_dir = self.base_dir(&shape);
        let clean_quality = clean_opt(quality);

        let mut requeued = 0usize;
        let mut added_tasks: Vec<DownloadTask> = Vec::new();
        {
            let mut st = lock(&self.state);
            let mut known: HashSet<String> = st.tasks.iter().map(|t| t.track.id.clone()).collect();
            for track in tracks {
                let id = track.id.clone();
                if known.contains(&id) {
                    if let Some(existing) = st.tasks.iter_mut().find(|t| t.track.id == id) {
                        if existing.state == STATE_PAUSED || existing.state == STATE_FAILED {
                            existing.state = STATE_QUEUED.to_string();
                            existing.error = None;
                            if existing.account_identity.is_empty() {
                                existing.account_identity = account_identity.to_string();
                            }
                            requeued += 1;
                        }
                    }
                } else {
                    known.insert(id);
                    let path = self.file_for(&track, None, &shape, &base_dir);
                    added_tasks.push(DownloadTask {
                        track,
                        path: path.to_string_lossy().into_owned(),
                        request_quality: clean_quality.clone(),
                        quality: String::new(),
                        received: 0,
                        total: 0,
                        state: STATE_QUEUED.to_string(),
                        error: None,
                        account_identity: account_identity.to_string(),
                    });
                }
            }
            if added_tasks.is_empty() && requeued == 0 {
                return 0;
            }
            let added = added_tasks.len();
            st.tasks.extend(added_tasks);
            logging::info(
                "download",
                &format!("enqueue add={} requeued={}", added, requeued),
            );
            drop(st);
            let count = added + requeued;
            self.persist_now();
            (self.callbacks.on_changed)();
            self.ensure_pump();
            return count;
        }
    }

    pub fn pause(&self, ids: &[String]) {
        let targets: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut changed = false;
        {
            let mut st = lock(&self.state);
            for task in st.tasks.iter_mut() {
                if targets.contains(task.track.id.as_str()) && task.state != STATE_DONE {
                    if task.state != STATE_PAUSED {
                        task.state = STATE_PAUSED.to_string();
                        changed = true;
                    }
                }
            }
            for (id, flag) in st.cancel_flags.iter() {
                if targets.contains(id.as_str()) {
                    flag.store(true, Ordering::Relaxed);
                }
            }
        }
        if changed {
            self.persist_now();
            (self.callbacks.on_changed)();
        }
        self.cv.notify_all();
    }

    pub fn resume(&self, ids: &[String]) {
        let targets: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut changed = false;
        {
            let mut st = lock(&self.state);
            for task in st.tasks.iter_mut() {
                if targets.contains(task.track.id.as_str())
                    && (task.state == STATE_PAUSED
                        || task.state == STATE_FAILED
                        || task.state == STATE_QUEUED)
                {
                    if task.state != STATE_QUEUED || task.error.is_some() {
                        changed = true;
                    }
                    task.state = STATE_QUEUED.to_string();
                    task.error = None;
                }
            }
        }
        if changed {
            self.persist_now();
            (self.callbacks.on_changed)();
        }
        self.cv.notify_all();
        self.ensure_pump();
    }

    pub fn retry(&self, id: &str) {
        self.resume(&[id.to_string()]);
    }

    pub fn remove(&self, ids: &[String]) {
        let targets: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let (gone_paths, removed) = {
            let mut st = lock(&self.state);
            let mut paths = Vec::new();
            let mut found = false;
            for task in st.tasks.iter() {
                if targets.contains(task.track.id.as_str()) {
                    paths.push(task.path.clone());
                    found = true;
                }
            }
            for (id, flag) in st.cancel_flags.iter() {
                if targets.contains(id.as_str()) {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            st.tasks.retain(|t| !targets.contains(t.track.id.as_str()));
            (paths, found)
        };
        if !removed {
            return;
        }
        for path in gone_paths {
            if !path.is_empty() {
                let _ = fs::remove_file(&path);
            }
        }
        self.persist_now();
        (self.callbacks.on_changed)();
        self.cv.notify_all();
    }

    pub fn clear_finished(&self) {
        let (paths, changed) = {
            let mut st = lock(&self.state);
            let paths: Vec<String> = st
                .tasks
                .iter()
                .filter(|t| t.state == STATE_DONE)
                .map(|t| t.path.clone())
                .collect();
            let changed = !paths.is_empty();
            st.tasks.retain(|t| t.state != STATE_DONE);
            (paths, changed)
        };
        if !changed {
            return;
        }
        for path in paths {
            if !path.is_empty() {
                let _ = fs::remove_file(&path);
            }
        }
        self.persist_now();
        (self.callbacks.on_changed)();
    }

    pub fn clear_all(&self) {
        let paths: Vec<String> = {
            let mut st = lock(&self.state);
            for flag in st.cancel_flags.values() {
                flag.store(true, Ordering::Relaxed);
            }
            let paths = st.tasks.iter().map(|t| t.path.clone()).collect();
            st.tasks.clear();
            paths
        };
        for path in paths {
            if !path.is_empty() {
                let _ = fs::remove_file(&path);
            }
        }
        self.persist_now();
        (self.callbacks.on_changed)();
        self.cv.notify_all();
    }

    pub fn tasks(&self) -> Vec<DownloadTask> {
        lock(&self.state).tasks.clone()
    }

    pub fn tasks_json(&self) -> Value {
        serde_json::to_value(self.tasks()).unwrap_or_else(|_| json!([]))
    }

    pub fn local_path(&self, track_id: &str) -> Option<String> {
        let path = {
            let st = lock(&self.state);
            st.tasks
                .iter()
                .find(|t| {
                    (t.track.id == track_id || t.track.number == track_id)
                        && t.state == STATE_DONE
                        && !t.path.is_empty()
                })
                .map(|t| t.path.clone())
        };
        let path = path?;
        let p = Path::new(&path);
        if p.is_file() && fs::metadata(p).map(|m| m.len()).unwrap_or(0) > 0 {
            Some(path)
        } else {
            None
        }
    }

    pub fn total_bytes(&self) -> u64 {
        let paths: Vec<String> = {
            let st = lock(&self.state);
            st.tasks
                .iter()
                .filter(|t| t.state == STATE_DONE)
                .map(|t| t.path.clone())
                .collect()
        };
        paths
            .iter()
            .map(|p| fs::metadata(p).map(|m| m.len()).unwrap_or(0))
            .sum()
    }

    pub fn prune_missing(&self) {
        let removed = {
            let mut st = lock(&self.state);
            let before = st.tasks.len();
            st.tasks
                .retain(|t| t.state != STATE_DONE || Path::new(&t.path).is_file());
            before - st.tasks.len()
        };
        if removed > 0 {
            self.persist_now();
            (self.callbacks.on_changed)();
        }
    }

    // --------------------------------------------------------------- storage

    fn persist_now(&self) {
        let _guard = lock(&self.persist_lock);
        let store = { lock(&self.store).clone() };
        let value = {
            let mut st = lock(&self.state);
            st.last_persist = Instant::now();
            serde_json::to_value(&st.tasks).unwrap_or_else(|_| json!([]))
        };
        if let Some(store) = store {
            if let Err(err) = store.transaction(|s| {
                s["downloads"] = value;
                Ok(())
            }) {
                logging::warn("download", &format!("保存下载队列失败: {}", err.message));
            }
        }
    }

    fn persist_throttled(&self, min_interval: Duration) {
        let due = lock(&self.state).last_persist.elapsed() >= min_interval;
        if due {
            self.persist_now();
        }
    }

    // ------------------------------------------------------------ pump engine

    fn ensure_pump(&self) {
        {
            let mut st = lock(&self.state);
            if st.pump_active {
                return;
            }
            let has_queued = st.tasks.iter().any(|t| t.state == STATE_QUEUED);
            if !has_queued {
                return;
            }
            st.pump_active = true;
        }
        let Some(self_arc) = self.self_weak.get().and_then(|w| w.upgrade()) else {
            lock(&self.state).pump_active = false;
            return;
        };
        (self.callbacks.on_running)(true);
        let weak = Arc::downgrade(&self_arc);
        let state = Arc::clone(&self.state);
        let cv = Arc::clone(&self.cv);
        drop(self_arc);
        let spawn_result = thread::Builder::new()
            .name("yueting-download-pump".to_string())
            .spawn(move || pump_loop(weak, state, cv));
        if spawn_result.is_err() {
            lock(&self.state).pump_active = false;
            (self.callbacks.on_running)(false);
        }
    }

    fn is_running(&self, id: &str, cancel: &Arc<AtomicBool>) -> bool {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let st = lock(&self.state);
        st.tasks
            .iter()
            .any(|t| t.track.id == id && t.state == STATE_RUNNING)
    }

    fn get_task(&self, id: &str) -> Option<DownloadTask> {
        lock(&self.state)
            .tasks
            .iter()
            .find(|t| t.track.id == id)
            .cloned()
    }

    fn update_task<F: FnOnce(&mut DownloadTask)>(&self, id: &str, f: F) -> bool {
        let mut st = lock(&self.state);
        if let Some(task) = st.tasks.iter_mut().find(|t| t.track.id == id) {
            f(task);
            true
        } else {
            false
        }
    }

    fn run_task(&self, id: &str) {
        let cancel = lock(&self.state)
            .cancel_flags
            .get(id)
            .cloned()
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));

        if !self.is_running(id, &cancel) {
            return;
        }
        self.persist_now();
        (self.callbacks.on_changed)();

        let mut attempt = 0;
        loop {
            if !self.is_running(id, &cancel) {
                return;
            }
            match self.fetch_once(id, &cancel) {
                Ok(fetched_path) => {
                    self.finish_task(id, fetched_path, &cancel);
                    return;
                }
                Err(err) => {
                    if err.code == "cancelled" || !self.is_running(id, &cancel) {
                        return;
                    }
                    // Signed CDN links expire: a stale 403/404 gets a fresh resolve.
                    let stale_http4 = err.code == "http_4xx" || err.message.contains("HTTP 4");
                    if stale_http4 && attempt < 2 {
                        attempt += 1;
                        continue;
                    }
                    let partial_len = self
                        .get_task(id)
                        .map(|t| fs::metadata(&t.path).map(|m| m.len()).unwrap_or(0))
                        .unwrap_or(0);
                    let message = if err.message.trim().is_empty() || err.message == "null" {
                        "下载失败".to_string()
                    } else {
                        err.message
                    };
                    self.update_task(id, |t| {
                        if t.state == STATE_RUNNING {
                            t.state = STATE_FAILED.to_string();
                            t.error = Some(message.clone());
                            if partial_len > 0 {
                                t.received = partial_len;
                            }
                        }
                    });
                    self.persist_now();
                    (self.callbacks.on_changed)();
                    return;
                }
            }
        }
    }

    fn finish_task(&self, id: &str, fetched_path: String, cancel: &Arc<AtomicBool>) {
        if !self.is_running(id, cancel) {
            return;
        }
        let shape = (self.callbacks.options)();
        let mut final_path = fetched_path.clone();
        let mut note: Option<String> = None;

        let is_mp3 = Path::new(&fetched_path)
            .extension()
            .map(|e| e.to_string_lossy().eq_ignore_ascii_case("mp3"))
            .unwrap_or(false);

        if shape.format == FORMAT_MP3 && !is_mp3 {
            let Some(task) = self.get_task(id) else {
                return;
            };
            if !self.is_running(id, cancel) {
                return;
            }
            let source_path = PathBuf::from(&fetched_path);
            let target_mp3 = source_path.with_extension("mp3");
            let cover_bytes = if shape.embed_cover {
                task.track
                    .cover_url
                    .as_deref()
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                    .and_then(|u| self.fetch_cover_for_embed(u))
            } else {
                None
            };
            let tags = if shape.embed_tags {
                Some(Mp3Tags {
                    title: task.track.title.clone(),
                    artist: task.track.artist.clone(),
                    album: task.track.album.clone(),
                    track_no: task.track.order_no.or(task.track.episode),
                })
            } else {
                // No text fields, but cover art still needs an ID3 container.
                None
            };
            match transcode_to_mp3(
                &source_path,
                &target_mp3,
                shape.mp3_bitrate,
                tags,
                cover_bytes,
            ) {
                Ok(()) => {
                    let _ = fs::remove_file(&source_path);
                    final_path = target_mp3.to_string_lossy().into_owned();
                }
                Err(err) => {
                    logging::warn(
                        "download",
                        &format!("MP3 转码失败，保留原始文件 {}: {}", id, err.message),
                    );
                    note = Some(err.message);
                }
            }
        }

        let len = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
        let mut updated = false;
        let mut marked_done = false;
        self.update_task(id, |t| {
            if t.state == STATE_RUNNING {
                if len > 0 {
                    t.state = STATE_DONE.to_string();
                    t.path = final_path.clone();
                    t.received = len;
                    t.total = len;
                    t.error = note.clone();
                    updated = true;
                    marked_done = true;
                } else {
                    t.state = STATE_FAILED.to_string();
                    t.error = Some("下载后的文件为空".to_string());
                    updated = true;
                }
            }
        });

        if !updated {
            // Paused or removed mid-post-processing: keep original bytes on disk.
            if final_path != fetched_path && self.get_task(id).is_none() {
                let _ = fs::remove_file(&final_path);
            }
            return;
        }

        self.persist_now();
        (self.callbacks.on_changed)();

        if marked_done && shape.album_folder && (shape.download_cover || shape.abs_metadata) {
            self.write_album_sidecars_for(id, &shape);
        }
    }

    fn write_album_sidecars_for(&self, id: &str, shape: &DownloadOptions) {
        let Some(task) = self.get_task(id) else {
            return;
        };
        if task.state != STATE_DONE {
            return;
        }
        let Some(dir) = Path::new(&task.path).parent().map(Path::to_path_buf) else {
            return;
        };
        let album = self.cached_album_info(&task.track.album_id);
        let _guard = lock(&self.sidecar_lock);
        sidecar::write_album_sidecars(
            &dir,
            album.as_ref(),
            &task.track,
            shape.download_cover,
            shape.abs_metadata,
            &self.http,
        );
    }

    fn cached_album_info(&self, album_key: &str) -> Option<Album> {
        if album_key.is_empty() {
            return None;
        }
        if let Some(hit) = lock(&self.album_cache).get(album_key).cloned() {
            return Some(hit);
        }
        match (self.callbacks.album_info)(album_key) {
            Ok(album) => {
                lock(&self.album_cache).insert(album_key.to_string(), album.clone());
                Some(album)
            }
            Err(err) => {
                logging::warn(
                    "download",
                    &format!(
                        "获取专辑信息失败，使用回退信息 {}: {}",
                        album_key, err.message
                    ),
                );
                None
            }
        }
    }

    fn fetch_cover_for_embed(&self, url: &str) -> Option<Vec<u8>> {
        let mut resp = self
            .http
            .get(url)
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .send()
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        if resp.content_length().unwrap_or(0) > MAX_EMBED_COVER_BYTES {
            return None;
        }
        let mut bytes = Vec::new();
        resp.by_ref()
            .take(MAX_EMBED_COVER_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.is_empty() || bytes.len() as u64 > MAX_EMBED_COVER_BYTES {
            return None;
        }
        Some(bytes)
    }

    // ------------------------------------------------------------- download

    fn base_dir(&self, shape: &DownloadOptions) -> PathBuf {
        let custom = shape.folder_path.trim();
        if !custom.is_empty() {
            PathBuf::from(custom)
        } else {
            (self.callbacks.default_dir)()
        }
    }

    fn file_for(
        &self,
        track: &Track,
        url: Option<&str>,
        shape: &DownloadOptions,
        base_dir: &Path,
    ) -> PathBuf {
        let folder = if shape.album_folder {
            folder_name(track)
        } else {
            None
        };
        let dir = match folder {
            Some(name) => base_dir.join(name),
            None => base_dir.to_path_buf(),
        };
        let ext = url
            .and_then(|u| u.split('?').next())
            .and_then(|clean| clean.rsplit('.').next())
            .map(|e| e.to_lowercase())
            .filter(|e| AUDIO_EXTENSIONS.contains(&e.as_str()))
            .unwrap_or_else(|| "m4a".to_string());
        let name = render(track, &shape.name_template);
        dir.join(format!("{}.{}", name, ext))
    }

    fn fetch_once(&self, id: &str, cancel: &Arc<AtomicBool>) -> Result<String, AppError> {
        let task = self
            .get_task(id)
            .ok_or_else(|| AppError::new("cancelled", "任务已移除", false))?;
        let shape = (self.callbacks.options)();

        let quality_override = task
            .request_quality
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "null");
        let quality = match quality_override {
            Some(q) => q.to_string(),
            None => lock(&self.default_quality).clone(),
        };

        let resolved: ResolvedAudio =
            (self.callbacks.resolve)(&task.track, &quality, &task.account_identity)?;
        if !self.is_running(id, cancel) {
            return Err(AppError::new("cancelled", "已暂停", false));
        }

        let base_dir = self.base_dir(&shape);
        let file_path = self.file_for(&task.track, Some(&resolved.url), &shape, &base_dir);
        if let Some(parent) = file_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file_path_str = file_path.to_string_lossy().into_owned();

        let have = if file_path.is_file() {
            fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };

        // Already-complete partial file recorded before pause/crash.
        if have > 0 && task.total > 0 && have == task.total && task.received == task.total {
            self.update_task(id, |t| t.path = file_path_str.clone());
            return Ok(file_path_str);
        }

        let mut req = self
            .http
            .get(&resolved.url)
            .header(reqwest::header::ACCEPT_ENCODING, "identity");
        for (key, value) in &resolved.headers {
            if key.eq_ignore_ascii_case("accept-encoding") {
                continue;
            }
            req = req.header(key.as_str(), value.as_str());
        }
        if have > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={}-", have));
        }

        let response = req.send().map_err(AppError::from)?;
        let status = response.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && have > 0 {
            self.update_task(id, |t| {
                t.path = file_path_str.clone();
                t.received = have;
                if t.total > 0 && t.total < have {
                    t.total = have;
                }
            });
            return Ok(file_path_str);
        }
        if !status.is_success() {
            let code = if status.is_client_error() {
                "http_4xx"
            } else {
                "http_status"
            };
            return Err(AppError::new(
                code,
                format!("HTTP {}", status.as_u16()),
                false,
            ));
        }

        let content_length = response.content_length().unwrap_or(0);
        let content_range = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range);

        let mut append = false;
        let mut offset = 0u64;
        let mut total_for_task = if content_length > 0 {
            content_length
        } else {
            0
        };

        if status == reqwest::StatusCode::PARTIAL_CONTENT && have > 0 {
            let server_start_ok = match content_range {
                Some((start, _)) => start == have,
                None => true,
            };
            if server_start_ok {
                append = true;
                offset = have;
                total_for_task = match content_range.and_then(|(_, t)| t) {
                    Some(total) => total,
                    None if content_length > 0 => content_length + have,
                    None => 0,
                };
            } else if let Some((_, Some(total))) = content_range {
                total_for_task = total;
            }
        }

        let mut file = if append {
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(&file_path)?;
            f.seek(SeekFrom::Start(offset))?;
            f
        } else {
            File::create(&file_path)?
        };

        let current_total = total_for_task;
        self.update_task(id, |t| {
            t.path = file_path_str.clone();
            t.received = offset;
            t.total = current_total;
            t.quality = resolved.actual_quality.clone();
        });
        self.persist_throttled(Duration::from_secs(2));
        (self.callbacks.on_changed)();

        let mut response = response;
        let mut buf = [0u8; 64 * 1024];
        let mut written = offset;
        let mut last_publish = Instant::now();
        loop {
            if !self.is_running(id, cancel) {
                let _ = file.flush();
                return Err(AppError::new("cancelled", "已暂停", false));
            }
            let read = response
                .read(&mut buf)
                .map_err(|e| AppError::transient("network", format!("下载中断: {}", e)))?;
            if read == 0 {
                break;
            }
            file.write_all(&buf[..read])?;
            written += read as u64;

            if last_publish.elapsed() >= Duration::from_millis(400) {
                last_publish = Instant::now();
                self.update_task(id, |t| {
                    if t.state == STATE_RUNNING {
                        t.received = written;
                    }
                });
                (self.callbacks.on_changed)();
                self.persist_throttled(Duration::from_secs(2));
            }
        }
        file.flush()?;
        if !self.is_running(id, cancel) {
            return Err(AppError::new("cancelled", "已暂停", false));
        }
        self.update_task(id, |t| t.received = written);
        Ok(file_path_str)
    }
}

fn pump_loop(weak: Weak<DownloadManager>, state: Arc<Mutex<ManagerState>>, cv: Arc<Condvar>) {
    loop {
        let parallel = match weak.upgrade() {
            Some(mgr) => (mgr.callbacks.options)().effective_parallelism(),
            None => {
                lock(&state).pump_active = false;
                return;
            }
        };
        if parallel == 0 {
            break;
        }

        let mut to_spawn: Vec<String> = Vec::new();
        let mut idle_exit = false;
        {
            let mut st = lock(&state);
            while st.running_ids.len() < parallel {
                let next = st
                    .tasks
                    .iter()
                    .find(|t| t.state == STATE_QUEUED && !st.running_ids.contains(&t.track.id))
                    .map(|t| t.track.id.clone());
                match next {
                    Some(id) => {
                        if let Some(task) = st.tasks.iter_mut().find(|t| t.track.id == id) {
                            task.state = STATE_RUNNING.to_string();
                            task.error = None;
                        }
                        st.cancel_flags
                            .insert(id.clone(), Arc::new(AtomicBool::new(false)));
                        st.running_ids.insert(id.clone());
                        to_spawn.push(id);
                    }
                    None => break,
                }
            }
            if to_spawn.is_empty() && st.running_ids.is_empty() {
                let has_queued = st.tasks.iter().any(|t| t.state == STATE_QUEUED);
                if !has_queued {
                    st.pump_active = false;
                    idle_exit = true;
                }
            }
        }

        if idle_exit {
            break;
        }

        if !to_spawn.is_empty() {
            if let Some(mgr) = weak.upgrade() {
                mgr.persist_now();
                (mgr.callbacks.on_changed)();
                for id in to_spawn {
                    let w = Arc::downgrade(&mgr);
                    let stc = Arc::clone(&state);
                    let cvc = Arc::clone(&cv);
                    let short_id: String = id
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .take(16)
                        .collect();
                    let name = format!("yueting-dl-{}", short_id);
                    let id_for_thread = id.clone();
                    let spawn_res = thread::Builder::new().name(name).spawn(move || {
                        worker_entry(w, stc, cvc, id_for_thread);
                    });
                    if spawn_res.is_err() {
                        let mut st = lock(&state);
                        st.running_ids.remove(&id);
                        st.cancel_flags.remove(&id);
                    }
                }
            } else {
                lock(&state).pump_active = false;
                break;
            }
            continue;
        }

        let guard = lock(&state);
        drop(cv.wait_timeout(guard, Duration::from_millis(200)));
    }

    if let Some(mgr) = weak.upgrade() {
        mgr.persist_now();
        (mgr.callbacks.on_running)(false);
    }
}

fn worker_entry(
    weak: Weak<DownloadManager>,
    state: Arc<Mutex<ManagerState>>,
    cv: Arc<Condvar>,
    id: String,
) {
    let mgr_opt = weak.upgrade();
    if let Some(mgr) = &mgr_opt {
        mgr.run_task(&id);
    }
    {
        let mut st = lock(&state);
        st.running_ids.remove(&id);
        st.cancel_flags.remove(&id);
    }
    cv.notify_all();
    if let Some(mgr) = mgr_opt {
        mgr.persist_now();
        (mgr.callbacks.on_changed)();
        drop(mgr);
    }
}

fn parse_content_range(value: &str) -> Option<(u64, Option<u64>)> {
    // e.g. "bytes 100-999/1000" or "bytes 100-999/*"
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range_part, size_part) = rest.split_once('/')?;
    let (start_str, _) = range_part.split_once('-')?;
    let start = start_str.trim().parse::<u64>().ok()?;
    let total = size_part.trim().parse::<u64>().ok().filter(|t| *t > 0);
    Some((start, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_task() -> DownloadTask {
        DownloadTask {
            track: Track {
                id: "xmly:123".to_string(),
                number: "123".to_string(),
                title: "标题".to_string(),
                ..Default::default()
            },
            path: "D:\\dl\\a.m4a".to_string(),
            request_quality: None,
            quality: String::new(),
            received: 0,
            total: 0,
            state: STATE_QUEUED.to_string(),
            error: None,
            account_identity: "test_acct".into(),
        }
    }

    #[test]
    fn task_json_is_camel_case_and_secret_free() {
        let json = serde_json::to_value(sample_task()).unwrap();
        assert_eq!(json["requestQuality"], Value::Null);
        assert!(json.get("request_quality").is_none());
        assert!(json.get("error").is_none());
        assert_eq!(json["state"], "QUEUED");
        assert_eq!(json["track"]["id"], "xmly:123");
        for forbidden in ["headers", "token", "cookie", "device_id", "deviceId"] {
            assert!(json.get(forbidden).is_none());
            assert!(json["track"].get(forbidden).is_none());
        }
        let text = serde_json::to_string(&sample_task()).unwrap();
        assert!(!text.contains("\"null\""));
    }

    #[test]
    fn task_deserialize_never_reads_string_null() {
        let v = json!({
            "track": {
                "id": "xmly:123",
                "number": "123",
                "title": "t"
            },
            "path": "D:\\dl\\a.m4a",
            "request_quality": "null",
            "state": "BOGUS",
            "error": "null"
        });
        let task: DownloadTask = serde_json::from_value(v).unwrap();
        assert_eq!(task.request_quality, None);
        assert_eq!(task.error, None);
        assert_eq!(task.state, STATE_QUEUED);
        assert_eq!(task.quality, "");
        assert_eq!(task.received, 0);
    }

    #[test]
    fn content_range_parsing() {
        assert_eq!(
            parse_content_range("bytes 100-999/1000"),
            Some((100, Some(1000)))
        );
        assert_eq!(parse_content_range("bytes 0-9/*"), Some((0, None)));
        assert_eq!(parse_content_range("items 0-9/10"), None);
    }
}
