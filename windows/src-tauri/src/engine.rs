use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::api::{XmlyClient, XmlyLogin};
use crate::auto_download::AutoDownloadManager;
use crate::download::{DownloadCallbacks, DownloadManager};

use crate::error::AppError;
use crate::history_sync::HistorySync;
use crate::ledger::{is_hard_billing_stop, QuotaSource, UsageLedger};
use crate::local_server::LocalServer;
use crate::logging;
use crate::model::{Credentials, Quota, ResolvedAudio, Track};
use crate::runtime::PlaybackCore;
use crate::secrets::SecretStore;
use crate::session;
use crate::storage::AppStorage;
use crate::ui_state;

pub const APP_VERSION: &str = "0.1.1";

/// Bridges ledger quota calls to the right per-account XmlyClient.
struct ApiQuotaSource {
    clients: Arc<Mutex<HashMap<String, XmlyClient>>>,
    secrets: Arc<SecretStore>,
    store: Arc<AppStorage>,
}

impl ApiQuotaSource {
    fn client(&self, identity: &str) -> Result<XmlyClient, AppError> {
        if let Ok(map) = self.clients.lock() {
            if let Some(c) = map.get(identity) {
                return Ok(c.clone());
            }
        }
        let creds = self
            .secrets
            .get(identity)
            .ok_or_else(|| AppError::new("login_required", "请先登录喜马拉雅账号", true))?;
        let client = XmlyClient::new(Some(creds))?;
        if let Ok(mut map) = self.clients.lock() {
            map.insert(identity.to_string(), client.clone());
        }
        Ok(client)
    }
}

impl QuotaSource for ApiQuotaSource {
    fn quota(&self, identity: &str) -> Result<Quota, AppError> {
        let client = self.client(identity)?;
        let q = client.get_quota()?;
        let id = identity.to_string();
        let _ = self.store.transaction(|s| {
            if let Some(acct) = s.get_mut("accounts").and_then(|a| a.get_mut(&id)) {
                acct["quota"] =
                    json!({ "remainingSeconds": q.remaining_seconds, "newDevice": q.new_device });
            }
            Ok(())
        });
        Ok(q)
    }

    fn debit(&self, identity: &str, seconds: i32, operation_id: &str) -> Result<Quota, AppError> {
        let client = self.client(identity)?;
        client.debit_quota(seconds, operation_id)
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PlayStartDto {
    pub track: Track,
    pub url: String,
    #[serde(rename = "isLocal")]
    pub is_local: bool,
    #[serde(rename = "startPositionMs")]
    pub start_position_ms: i64,
    pub label: String,
    #[serde(rename = "requiresReward")]
    pub requires_reward: bool,
}

pub struct ReportedPlayback {
    pub track_id: String,
    pub position_ms: i64,
    pub updated_at_ms: i64,
    pub playing: bool,
    pub buffering: bool,
}

#[derive(Default, Clone)]
pub struct SessionCtx {
    pub track: Option<Track>,
    pub identity: Option<String>,
    pub started_at_ms: i64,
    pub last_sync_ms: i64,
}
pub struct Engine {
    pub store: Arc<AppStorage>,
    pub secrets: Arc<SecretStore>,
    pub ledger: Arc<UsageLedger>,
    pub history_sync: Arc<HistorySync>,
    pub downloads: Arc<DownloadManager>,
    pub auto_download: Arc<AutoDownloadManager>,
    pub local_server: Arc<LocalServer>,
    pub clients: Arc<Mutex<HashMap<String, XmlyClient>>>,
    pub playback: Arc<Mutex<PlaybackCore>>,
    pub reported: Arc<Mutex<ReportedPlayback>>,
    pub default_dir: PathBuf,
    pub data_dir: PathBuf,
    pub force_pause_seq: AtomicU64,
    pub session_ctx: Mutex<SessionCtx>,
    pub history_flushing: std::sync::atomic::AtomicBool,
    pub album_fill_album: Mutex<String>,
    pub cloud_hist_cache: Mutex<(i64, Vec<(Track, f64, i64)>)>,
    pub cloud_hist_fetch_lock: Mutex<()>,
    pub last_billing_error: Mutex<String>,
    pub billing_tx: std::sync::mpsc::Sender<Track>,
    pub app_handle: Mutex<Option<tauri::AppHandle>>,
    pub login_client: Mutex<XmlyLogin>,
}

impl Engine {
    pub fn init(data_dir: PathBuf) -> Result<Arc<Self>, AppError> {
        let data_dir = std::env::var("YUETING_DATA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or(data_dir);
        std::fs::create_dir_all(&data_dir)?;
        let default_dir = dirs::download_dir()
            .map(|d| d.join("YueTing"))
            .unwrap_or_else(|| data_dir.join("audio"));
        std::fs::create_dir_all(&default_dir)?;
        let log_dir = data_dir.join("logs");
        logging::init(log_dir);

        let store = AppStorage::open(&data_dir)?;
        let secrets = SecretStore::open(&data_dir)?;
        let clients: Arc<Mutex<HashMap<String, XmlyClient>>> = Arc::new(Mutex::new(HashMap::new()));

        // Prebuild clients for restored credentials.
        for creds in secrets.all() {
            if let Ok(c) = XmlyClient::new(Some(creds.clone())) {
                if let Ok(mut map) = clients.lock() {
                    map.insert(creds.identity(), c);
                }
            }
        }

        let quota_source = Arc::new(ApiQuotaSource {
            clients: clients.clone(),
            secrets: secrets.clone(),
            store: store.clone(),
        });
        let ledger = UsageLedger::new(store.clone(), quota_source);
        let _ = ledger.recover_all();

        let history_sync = HistorySync::new(store.clone());
        let local_server = LocalServer::start();

        let store_cb = store.clone();
        let default_cb = default_dir.clone();
        let clients_cb = clients.clone();
        let secrets_cb = secrets.clone();

        let callbacks = DownloadCallbacks {
            resolve: Arc::new(move |track: &Track, quality: &str, task_identity: &str| {
                let active = store_cb
                    .state()
                    .get("activeAccountId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let effective =
                    if !task_identity.is_empty() && secrets_cb.get(task_identity).is_some() {
                        task_identity.to_string()
                    } else {
                        active
                    };
                let client = resolve_client_for(&clients_cb, &secrets_cb, &effective)?;
                let q = if quality.is_empty() { "auto" } else { quality };
                let mut last_err: Option<AppError> = None;
                for attempt in 0..3 {
                    match client.resolve(&track.number, q) {
                        Ok(r) => return Ok(r),
                        Err(e) => {
                            if !crate::api::http::is_transient_resolve_error(&e) {
                                return Err(e);
                            }
                            let wait = if e.code == "rate_limited" {
                                e.retry_after.unwrap_or(0).clamp(1, 15) * 1000
                            } else {
                                500 * (attempt as u64 + 1)
                            };
                            last_err = Some(e);
                            std::thread::sleep(Duration::from_millis(wait.max(300)));
                        }
                    }
                }
                Err(last_err
                    .unwrap_or_else(|| AppError::transient("resolve_failed", "音频解析失败")))
            }),
            options: Arc::new({
                let store = store.clone();
                let default_dir = default_dir.clone();
                move || ui_state::load_download_options(&store, &default_dir)
            }),
            default_dir: Arc::new(move || default_cb.clone()),
            on_running: Arc::new(|_| {}),
            on_changed: Arc::new(|| {}),
            album_info: Arc::new(move |album_id: &str| {
                let client = XmlyClient::anonymous();
                let page = client.album(album_id, 1, 1, true)?;
                Ok(page.album)
            }),
        };

        let initial_tasks = store
            .state()
            .get("downloads")
            .cloned()
            .and_then(|v| serde_json::from_value::<Vec<crate::download::DownloadTask>>(v).ok())
            .unwrap_or_default();
        let downloads = DownloadManager::new(callbacks, initial_tasks);
        downloads.attach_storage(store.clone());
        downloads.set_default_quality(
            ui_state::settings_json(&store)
                .get("quality")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string(),
        );

        // AutoDownload catalogue fetcher needs engine-less client resolution.
        let fetch_clients = clients.clone();
        let fetch_secrets = secrets.clone();
        let auto_download = AutoDownloadManager::new(
            store.clone(),
            Arc::new(move |identity, album_id| {
                let client = resolve_client_for(&fetch_clients, &fetch_secrets, identity)?;
                let mut tracks = Vec::new();
                let mut page = 1;
                while page <= 50 {
                    let p = client.album(album_id, page, 200, true)?;
                    let got = p.tracks.len();
                    tracks.extend(p.tracks);
                    if got < 200 || tracks.len() as i32 >= p.total {
                        break;
                    }
                    page += 1;
                }
                Ok(tracks)
            }),
        );

        let playback = PlaybackCore {
            speed: 1.0,
            volume: 1.0,
            play_mode: ui_state::settings_json(&store)
                .get("playMode")
                .and_then(|v| v.as_str())
                .unwrap_or("list")
                .to_string(),
            ..Default::default()
        };
        let settings = ui_state::settings_json(&store);

        let (billing_tx, billing_rx) = std::sync::mpsc::channel::<Track>();

        // Restore last session paused (never auto-start audio).
        let mut pb = playback;
        if let Some((track, rows, idx, pos)) = session::load_play_session(&store) {
            pb.playing = Some(track);
            pb.queue = rows;
            pb.queue_index = idx;
            pb.resume_position_ms = pos;
            pb.is_playing = false;
        }
        pb.speed = settings
            .get("speed")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        pb.volume = settings
            .get("volume")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);

        let engine = Arc::new(Self {
            store,
            secrets,
            ledger,
            history_sync,
            downloads,
            auto_download,
            local_server,
            clients,
            playback: Arc::new(Mutex::new(pb)),
            reported: Arc::new(Mutex::new(ReportedPlayback {
                track_id: String::new(),
                position_ms: 0,
                updated_at_ms: 0,
                playing: false,
                buffering: false,
            })),
            default_dir,
            data_dir,
            force_pause_seq: AtomicU64::new(0),
            session_ctx: Mutex::new(SessionCtx::default()),
            history_flushing: std::sync::atomic::AtomicBool::new(false),
            album_fill_album: Mutex::new(String::new()),
            cloud_hist_cache: Mutex::new((0, Vec::new())),
            cloud_hist_fetch_lock: Mutex::new(()),
            last_billing_error: Mutex::new(String::new()),
            billing_tx,
            app_handle: Mutex::new(None),
            login_client: Mutex::new(XmlyLogin::default_client()),
        });

        // Serial download billing worker (same pattern that fixed Android 0.3.8).
        {
            let eng = Arc::downgrade(&engine);
            std::thread::Builder::new()
                .name("download-billing".into())
                .spawn(move || {
                    while let Ok(track) = billing_rx.recv() {
                        let Some(engine) = eng.upgrade() else {
                            break;
                        };
                        engine.bill_download_track(&track);
                    }
                })
                .ok();
        }

        // Metering + housekeeping thread (1s tick).
        {
            let eng = Arc::downgrade(&engine);
            std::thread::Builder::new()
                .name("meter-tick".into())
                .spawn(move || {
                    let mut tick = 0u64;
                    loop {
                        std::thread::sleep(Duration::from_secs(1));
                        tick += 1;
                        let Some(engine) = eng.upgrade() else {
                            break;
                        };
                        engine.meter_tick(tick);
                    }
                })
                .ok();
        }

        // Periodic history sync + auto reward + auto download thread.
        {
            let eng = Arc::downgrade(&engine);
            std::thread::Builder::new()
                .name("housekeep".into())
                .spawn(move || {
                    let mut tick = 0u64;
                    loop {
                        std::thread::sleep(Duration::from_secs(5));
                        tick += 5;
                        let Some(engine) = eng.upgrade() else {
                            break;
                        };
                        engine.housekeeping_tick(tick);
                    }
                })
                .ok();
        }

        Ok(engine)
    }

    pub fn client_for(&self, identity: &str) -> Result<XmlyClient, AppError> {
        resolve_client_for(&self.clients, &self.secrets, identity)
    }

    pub fn active_identity(&self) -> String {
        self.store
            .state()
            .get("activeAccountId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    }

    pub fn active_client(&self) -> Result<XmlyClient, AppError> {
        let id = self.active_identity();
        if id.is_empty() {
            return Ok(XmlyClient::anonymous());
        }
        self.client_for(&id)
    }

    pub fn add_credentials(
        &self,
        creds: Credentials,
        nickname: &str,
        avatar: Option<&str>,
    ) -> Result<String, AppError> {
        let identity = creds.identity();
        let client = XmlyClient::new(Some(creds.clone()))?;
        if let Ok(mut map) = self.clients.lock() {
            map.insert(identity.clone(), client.clone());
        }
        self.secrets.put(&creds)?;

        // Refresh profile best-effort.
        let mut nick = nickname.to_string();
        let mut av = avatar.map(|s| s.to_string());
        let mut quota_json: Option<Value> = None;
        if let Ok(p) = client.profile() {
            if nick.is_empty() {
                nick = p
                    .get("nickname")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
            }
            if av.is_none() {
                av = p
                    .get("avatarUrl")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
        }
        if let Ok(q) = client.get_quota() {
            quota_json =
                Some(json!({ "remainingSeconds": q.remaining_seconds, "newDevice": q.new_device }));
        }
        let id_c = identity.clone();
        self.store.transaction(|s| {
            if !s.get("accounts").map(|v| v.is_object()).unwrap_or(false) { s["accounts"] = json!({}); }
            let existed = s["accounts"].get(&id_c).cloned().unwrap_or(json!({}));
            let final_nick = if nick.is_empty() {
                existed.get("nickname").and_then(|v| v.as_str()).filter(|n| !n.is_empty() && !n.starts_with("喜马拉雅用户")).unwrap_or("").to_string()
            } else { nick.clone() };
            s["accounts"][&id_c] = json!({
                "uid": creds.uid(),
                "nickname": if final_nick.is_empty() { "喜马拉雅用户" } else { final_nick.as_str() },
                "avatarUrl": av.clone(),
                "quota": quota_json.clone().unwrap_or_else(|| existed.get("quota").cloned().unwrap_or(json!({}))),
            });
            let is_first = s.get("activeAccountId").map(|v| v.is_null()).unwrap_or(true);
            s["activeAccountId"] = Value::String(id_c.clone());
            if is_first || s.get("primaryAccountId").map(|v| v.is_null()).unwrap_or(false) {
                s["primaryAccountId"] = Value::String(id_c.clone());
            }
            Ok(())
        })?;
        logging::info(
            "account",
            &format!("account added/switched uid={}", creds.uid()),
        );
        Ok(identity)
    }

    /// Plays a track inside its album page (history / search / bookmarks), so the queue
    /// belongs to that album instead of the unrelated feed list.
    pub fn play_in_album(
        self: &Arc<Self>,
        track: Track,
        resume_ms: i64,
    ) -> Result<Option<PlayStartDto>, AppError> {
        let album_id = track.album_id.clone();
        if album_id.is_empty() {
            return self.play_queue_internal(vec![track], 0, resume_ms, false, None);
        }
        let hint = track
            .order_no
            .or(track.episode)
            .or_else(|| episode_hint(&track.title));
        // Album lookup is best-effort: on network/auth/lookup failure fall back to
        // playing the tapped episode alone so playback is never blocked by lookup.
        let page = match self.active_client() {
            Ok(client) => client
                .album_page_with(&album_id, &track.id, hint, 40)
                .ok()
                .flatten(),
            Err(_) => None,
        };
        match page {
            Some(p) => {
                let idx = p.tracks.iter().position(|t| t.id == track.id);
                if let Some(i) = idx {
                    let total = if p.total > 0 {
                        Some(p.total as usize)
                    } else {
                        None
                    };
                    return self.play_queue_internal(p.tracks, i, resume_ms, false, total);
                }
                self.play_queue_internal(vec![track], 0, resume_ms, false, None)
            }
            None => self.play_queue_internal(vec![track], 0, resume_ms, false, None),
        }
    }

    /// Expands the queue in the background to cover the whole album (Android ensureFullAlbumQueue).
    fn ensure_full_album_queue(self: &Arc<Self>, album_id: &str, play_seq: u64) {
        let album_clean = album_id.trim_start_matches("xmly:").to_string();
        if album_clean.is_empty() {
            return;
        }
        {
            let pb = self.playback.lock().unwrap();
            let cur_album = pb.album_id.trim_start_matches("xmly:");
            if cur_album == album_clean
                && pb.queue_all_total > 0
                && pb.queue.len() >= pb.queue_all_total
            {
                // Queue already holds the full album.
                return;
            }
        }
        {
            let mut running = match self.album_fill_album.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if running.as_str() == album_clean {
                // A fill for this album is already running; reuse it instead of
                // restarting from page 1 on every track advance.
                return;
            }
            *running = album_clean.clone();
        }
        let eng = self.clone();
        std::thread::Builder::new()
            .name("album-queue-fill".into())
            .spawn(move || {
                struct FillGuard {
                    eng: Arc<Engine>,
                    album: String,
                }
                impl Drop for FillGuard {
                    fn drop(&mut self) {
                        if let Ok(mut g) = self.eng.album_fill_album.lock() {
                            if g.as_str() == self.album {
                                g.clear();
                            }
                        }
                    }
                }
                let _guard = FillGuard {
                    eng: eng.clone(),
                    album: album_clean.clone(),
                };
                let client = match eng.active_client() {
                    Ok(c) => c,
                    Err(_) => return,
                };
                let is_valid = |eng: &Arc<Engine>| -> bool {
                    let pb = eng
                        .playback
                        .lock()
                        .map(|p| p.album_id.clone())
                        .unwrap_or_default();
                    pb.trim_start_matches("xmly:") == album_clean
                };
                if !is_valid(&eng) {
                    return;
                }

                let first = match client.album(&album_clean, 1, 200, true) {
                    Ok(p) => p,
                    Err(_) => return,
                };
                let page_size = if first.page_size > 0 {
                    first.page_size
                } else {
                    200
                };
                let total = first.total.max(0) as usize;
                if total == 0 {
                    return;
                }
                let max_pages =
                    (((total + page_size as usize - 1) / page_size as usize).min(40)).max(1) as i32;

                let mut pages: std::collections::BTreeMap<i32, Vec<Track>> =
                    std::collections::BTreeMap::new();
                pages.insert(1, first.tracks);
                merge_and_apply_album_queue(&eng, &album_clean, &pages, total, play_seq);
                if !is_valid(&eng) {
                    return;
                }

                let mut page = 2i32;
                while page <= max_pages {
                    if !is_valid(&eng) {
                        return;
                    }
                    let end = (page + 2).min(max_pages + 1);
                    for idx in page..end {
                        if let Ok(p) = client.album(&album_clean, idx, page_size, true) {
                            pages.insert(idx, p.tracks);
                        }
                    }
                    merge_and_apply_album_queue(&eng, &album_clean, &pages, total, play_seq);
                    page = end;
                    std::thread::sleep(Duration::from_millis(200));
                }
            })
            .ok();
    }
    pub fn bill_download_track(&self, track: &Track) {
        // Skip if task is already DONE or removed.
        let task = self
            .downloads
            .tasks()
            .into_iter()
            .find(|t| t.id() == track.id);
        let Some(task) = task else {
            return;
        };
        if task.state == "DONE" {
            return;
        }

        // Bind billing to the account that owns the download task.
        let task_acct = task.account_identity.clone();
        let identity = if !task_acct.is_empty() && self.secrets.get(&task_acct).is_some() {
            task_acct
        } else {
            self.active_identity()
        };
        let client_res = self.client_for(&identity).or_else(|_| self.active_client());
        let audio = match client_res {
            Ok(c) => match c.resolve(&track.number, "auto") {
                Ok(a) => a,
                Err(e) => {
                    logging::warn(
                        "download",
                        &format!("billing resolve failed track={} {}", track.id, e.message),
                    );
                    if e.definitive && e.code != "rate_limited" {
                        self.downloads.pause(&[track.id.clone()]);
                        self.set_message(&e.message);
                    }
                    return;
                }
            },
            Err(e) => {
                logging::warn("download", &format!("billing client failed: {}", e.message));
                return;
            }
        };
        if !audio.requires_reward {
            return;
        }

        if identity.is_empty() {
            self.downloads.pause(&[track.id.clone()]);
            self.set_message("请先登录后再下载付费剧集");
            return;
        }
        let _ = self.ledger.settle_for_download(&identity);
        match self.ledger.prepay_simple(&identity, &track.id, &audio) {
            Ok(_) => logging::info(
                "billing",
                &format!("download prepaid ok track={}", track.id),
            ),
            Err(e) => {
                logging::warn(
                    "download",
                    &format!(
                        "billing failed track={} hard={} {}",
                        track.id,
                        is_hard_billing_stop(&e.code),
                        e.message
                    ),
                );
                if is_hard_billing_stop(&e.code) || e.code == "login_required" {
                    self.downloads.pause(&[track.id.clone()]);
                    self.set_message(&e.message);
                }
            }
        }
    }

    pub fn set_message(&self, msg: &str) {
        let _ = self.store.transaction(|s| {
            s["settings"]["lastMessage"] =
                Value::String(format!("{}:{}", chrono::Utc::now().timestamp_millis(), msg));
            Ok(())
        });
    }

    pub fn download_tracks(&self, tracks: Vec<Track>, quality: Option<String>) {
        if tracks.is_empty() {
            return;
        }
        let added = self
            .downloads
            .enqueue(tracks.clone(), quality, &self.active_identity());
        for t in &tracks {
            let _ = self.billing_tx.send(t.clone());
        }
        logging::info(
            "download",
            &format!(
                "download_tracks requested={} queued/requeued={}",
                tracks.len(),
                added
            ),
        );
        self.set_message(&format!("已加入或继续 {} 集下载", added.max(tracks.len())));
    }

    pub fn download_album(
        &self,
        album_id: &str,
        from: Option<i32>,
        to: Option<i32>,
    ) -> Result<usize, AppError> {
        let client = self.active_client()?;
        let clean_id = crate::model::xmly_identifier(album_id)?;
        let mut page = 1;
        let mut collected = Vec::new();
        let mut total = 0i32;
        loop {
            let p = client.album(&clean_id, page, 200, true)?;
            if page == 1 {
                total = p.total;
            }
            let got = p.tracks.len();
            for t in p.tracks {
                let ord = t.order_no.or(t.episode).unwrap_or(0);
                let in_range = match (from, to) {
                    (Some(f), Some(to_v)) => ord >= f && ord <= to_v,
                    (None, Some(to_v)) => ord <= to_v,
                    (Some(f), None) => ord >= f,
                    (None, None) => true,
                };
                if in_range && ord > 0 {
                    collected.push(t);
                }
            }
            page += 1;
            let reached_total = page > 1 && ((page as i32 - 1) * 200 >= total);
            if got == 0 || reached_total || page > 100 {
                break;
            }
            if from.is_none() && to.is_none() && collected.len() as i32 >= total {
                break;
            }
            if let Some(to_v) = to {
                if (page as i32 - 1) * 200 >= to_v {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let count = collected.len();
        self.download_tracks(collected, None);
        logging::info(
            "download",
            &format!(
                "album {} range {:?}-{:?} enqueued {} tracks",
                clean_id, from, to, count
            ),
        );
        Ok(count)
    }

    fn effective_skip_start(&self, _track: &Track, duration_ms: i64, resume_ms: i64) -> i64 {
        if resume_ms > 0 {
            return resume_ms;
        }
        let s = ui_state::settings_json(&self.store);
        if !s.get("skipTrim").and_then(|v| v.as_bool()).unwrap_or(false) {
            return 0;
        }
        let mode = s
            .get("skipMode")
            .and_then(|v| v.as_str())
            .unwrap_or("smart");
        if mode == "manual" {
            let intro = s.get("introSeconds").and_then(|v| v.as_i64()).unwrap_or(15) * 1000;
            if intro <= 0 {
                return 0;
            }
            return if duration_ms > 0 {
                intro.min((duration_ms - 2000).max(0))
            } else {
                intro
            };
        }
        0
    }

    pub fn play_queue(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        index: usize,
        resume_ms: i64,
        auto_advance: bool,
    ) -> Result<Option<PlayStartDto>, AppError> {
        self.play_queue_internal(tracks, index, resume_ms, auto_advance, None)
    }

    fn play_queue_internal(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        index: usize,
        resume_ms: i64,
        auto_advance: bool,
        known_total: Option<usize>,
    ) -> Result<Option<PlayStartDto>, AppError> {
        if tracks.is_empty() || index >= tracks.len() {
            return Ok(None);
        }
        let track = tracks[index].clone();
        let seq;
        {
            let mut pb = self.playback.lock().unwrap();
            seq = pb.bump_seq();
            pb.queue = tracks;
            pb.queue_index = index;
            pb.queue_all_total = if auto_advance {
                known_total.unwrap_or(pb.queue_all_total.max(pb.queue.len()))
            } else {
                known_total.unwrap_or(pb.queue.len())
            };
            pb.queue_loaded_range = Some((1, pb.queue.len()));
            pb.album_id = track.album_id.clone();
            pb.album_title = track.album.clone();
            pb.set_track(track.clone(), resume_ms);
            pb.is_playing = true;
        }
        self.ensure_full_album_queue(&track.album_id, seq);
        let result = self.resolve_for_play(&track, resume_ms);
        match &result {
            Ok(Some(start)) => {
                self.note_play_started(&track);
                if !auto_advance {
                    self.record_history(&track, start.start_position_ms);
                }
                let identity = self.active_identity();
                if !identity.is_empty() {
                    let prepaid = start.is_local;
                    let requires_reward = !start.is_local && !start.label.starts_with("本地");
                    // For non-paid free audio (label from resolve quality, requiresReward false) start_watch handles guard.
                    let is_paid_reward = start.requires_reward;
                    let reward = if prepaid {
                        false
                    } else {
                        requires_reward || is_paid_reward
                    };
                    match self.ledger.start_watch(
                        &identity,
                        &track.id,
                        reward,
                        prepaid,
                        start_speed(self),
                    ) {
                        Ok(_) => {}
                        Err(e) => {
                            logging::warn(
                                "billing",
                                &format!("start watch failed {} {}", track.id, e.message),
                            );
                            let mut pb = self.playback.lock().unwrap();
                            pb.is_playing = false;
                            self.set_message(&e.message);
                            return Err(e);
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(ref e) => {
                logging::warn(
                    "play",
                    &format!("playQueue failed {} {}", track.id, e.message),
                );
                let mut pb = self.playback.lock().unwrap();
                pb.is_playing = false;
            }
        }
        Ok(result?)
    }

    fn resolve_for_play(
        self: &Arc<Self>,
        track: &Track,
        resume_ms: i64,
    ) -> Result<Option<PlayStartDto>, AppError> {
        let identity = self.active_identity();
        let duration_ms = (track.duration * 1000.0) as i64;
        // 1. Local downloaded file wins.
        if let Some(path) = self.downloads.local_path(&track.id) {
            let url = self.local_server.local_file_url(&path);
            let start_ms = if resume_ms > 0 {
                resume_ms
            } else {
                let picked = self.pick_resume_position(track);
                if picked > 0 {
                    picked
                } else {
                    self.effective_skip_start(track, duration_ms, resume_ms)
                }
            };
            logging::info("play", &format!("play local track={}", track.id));
            return Ok(Some(PlayStartDto {
                track: track.clone(),
                url,
                is_local: true,
                start_position_ms: start_ms,
                label: "本地文件".into(),
                requires_reward: false,
            }));
        }
        if identity.is_empty() {
            // Anonymous preview allowed for non-paid tracks if client.resolve allows; otherwise ask login.
        }
        let client = self.active_client()?;
        let quality = ui_state::settings_json(&self.store)
            .get("quality")
            .and_then(|v| v.as_str())
            .unwrap_or("auto")
            .to_string();
        let mut resolved: Option<ResolvedAudio> = None;
        let mut last_err: Option<AppError> = None;
        for attempt in 0..3 {
            match client.resolve(&track.number, &quality) {
                Ok(r) => {
                    resolved = Some(r);
                    break;
                }
                Err(e) => {
                    if !crate::api::http::is_transient_resolve_error(&e) {
                        return Err(e);
                    }
                    let wait = if e.code == "rate_limited" {
                        e.retry_after.unwrap_or(0).clamp(1, 15) * 1000
                    } else {
                        800 * (attempt as u64 + 1)
                    };
                    last_err = Some(e);
                    std::thread::sleep(Duration::from_millis(wait.max(300)));
                }
            }
        }
        let resolved = resolved.ok_or_else(|| {
            last_err.unwrap_or_else(|| AppError::transient("resolve_failed", "无法解析音频地址"))
        })?;
        let url = self.local_server.stream_url(&resolved.url);
        let start_ms = if resume_ms > 0 {
            resume_ms
        } else if identity.is_empty() {
            self.effective_skip_start(track, duration_ms, resume_ms)
        } else {
            let picked = self.pick_resume_position(track);
            if picked > 0 {
                picked
            } else {
                self.effective_skip_start(track, duration_ms, resume_ms)
            }
        };
        Ok(Some(PlayStartDto {
            track: track.clone(),
            url,
            is_local: false,
            start_position_ms: start_ms,
            label: resolved.actual_quality,
            requires_reward: resolved.requires_reward,
        }))
    }

    /// Reads cached cloud history rows (never blocks on network); populated by background/history refresh.
    pub fn cached_cloud_history(&self) -> Vec<(Track, f64, i64)> {
        self.cloud_hist_cache
            .lock()
            .map(|c| c.1.clone())
            .unwrap_or_default()
    }

    /// Fetches newest cloud listening history (at most once per 20s unless forced).
    pub fn cloud_history_rows(self: &Arc<Self>, force: bool) -> Vec<(Track, f64, i64)> {
        let now = chrono::Utc::now().timestamp_millis();
        if !force {
            if let Ok(c) = self.cloud_hist_cache.lock() {
                if !c.1.is_empty() && now - c.0 < 20_000 {
                    return c.1.clone();
                }
            }
        }
        let Ok(_guard) = self.cloud_hist_fetch_lock.lock() else {
            return Vec::new();
        };
        // Double-check after acquiring fetch lock.
        if !force {
            if let Ok(c) = self.cloud_hist_cache.lock() {
                if !c.1.is_empty() && chrono::Utc::now().timestamp_millis() - c.0 < 20_000 {
                    return c.1.clone();
                }
            }
        }
        if self.active_identity().is_empty() {
            return Vec::new();
        }
        let client = match self.active_client() {
            Ok(c) => c,
            Err(_) => return Vec::new(),
        };
        match client.history_newest(100) {
            Ok(h) => {
                let mut out: Vec<(Track, f64, i64)> = Vec::new();
                if let Some(list) = h.get("list").and_then(|v| v.as_array()) {
                    for row in list {
                        let tval = row.get("track").cloned().unwrap_or(Value::Null);
                        let track = serde_json::from_value::<Track>(tval.clone())
                            .ok()
                            .or_else(|| crate::api::track_from_api(&tval, ""));
                        if let Some(track) = track {
                            let pos = row
                                .get("positionSeconds")
                                .and_then(|v| v.as_f64())
                                .unwrap_or(0.0);
                            let at = row.get("updatedAt").and_then(|v| v.as_i64()).unwrap_or(0);
                            out.push((track, pos, at));
                        }
                    }
                }
                if let Ok(mut c) = self.cloud_hist_cache.lock() {
                    *c = (now, out.clone());
                }
                out
            }
            Err(e) => {
                logging::warn(
                    "history",
                    &format!("cloud history refresh failed: {}", e.message),
                );
                self.cached_cloud_history()
            }
        }
    }

    /// Cloud record for this track: (position_ms, updated_at_ms).
    pub fn cloud_position_for_track(self: &Arc<Self>, track: &Track) -> Option<(i64, i64)> {
        let rows = self.cloud_history_rows(false);
        rows.into_iter()
            .find(|(t, _, _)| t.number == track.number)
            .map(|(_, sec, at)| ((sec * 1000.0).round() as i64, at))
    }

    /// Chooses resume position for a track when caller did not specify an explicit offset.
    pub fn pick_resume_position(self: &Arc<Self>, track: &Track) -> i64 {
        let identity = self.active_identity();
        if identity.is_empty() {
            return 0;
        }
        let local = session::position_with_time(&self.store, &identity, &track.number);
        let settings = ui_state::settings_json(&self.store);
        let sync_on = settings
            .get("historySync")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let cloud = if sync_on {
            self.cloud_position_for_track(track)
        } else {
            None
        };
        let (chosen_ms, source) = choose_resume_ms(local, cloud);
        if chosen_ms > 0 {
            logging::info(
                "play",
                &format!(
                    "resume {} {} pos={}ms source={}",
                    track.number, track.id, chosen_ms, source
                ),
            );
            chosen_ms
        } else {
            0
        }
    }

    pub fn record_history(&self, track: &Track, position_ms: i64) {
        let identity = self.active_identity();
        if identity.is_empty() {
            return;
        }
        session::add_local_history(&self.store, &identity, track, position_ms);
        session::remember_position(&self.store, &identity, track, position_ms as f64 / 1000.0);
    }

    /// Switches the listening session to a new track, syncing the outgoing session first.
    pub fn note_play_started(self: &Arc<Self>, track: &Track) {
        self.sync_progress_now();
        let now = chrono::Utc::now().timestamp_millis();
        let identity = self.active_identity();
        if let Ok(mut ctx) = self.session_ctx.lock() {
            ctx.track = Some(track.clone());
            ctx.identity = if identity.is_empty() {
                None
            } else {
                Some(identity)
            };
            ctx.started_at_ms = now;
            ctx.last_sync_ms = now;
        }
    }

    /// Records current position snapshot into durable pendingHistory queue and schedules upload.
    pub fn sync_progress_now(self: &Arc<Self>) {
        let (track, identity, started_at, _last_sync) = {
            let ctx = match self.session_ctx.lock() {
                Ok(c) => c,
                Err(_) => return,
            };
            let track = ctx.track.clone();
            (
                track,
                ctx.identity.clone(),
                ctx.started_at_ms,
                ctx.last_sync_ms,
            )
        };
        let Some(track) = track else {
            return;
        };
        let now = chrono::Utc::now().timestamp_millis();
        if started_at <= 0 {
            return;
        }

        let (rep_track_id, rep_pos) = match self.reported.lock() {
            Ok(r) => (r.track_id.clone(), r.position_ms),
            Err(_) => (String::new(), 0),
        };
        let core_pos = self
            .playback
            .lock()
            .map(|p| p.resume_position_ms)
            .unwrap_or(0);
        let pos_ms =
            (if rep_track_id.is_empty() || rep_track_id == track.id || rep_track_id == track.number
            {
                if rep_pos > 0 {
                    rep_pos
                } else {
                    core_pos
                }
            } else {
                core_pos
            })
            .max(0);
        let pos_sec = pos_ms as f64 / 1000.0;

        // Local position & history always kept.
        session::remember_position(
            &self.store,
            &identity.clone().unwrap_or_else(|| self.active_identity()),
            &track,
            pos_sec,
        );
        if let Some(id) = identity.clone().or_else(|| {
            let a = self.active_identity();
            if a.is_empty() {
                None
            } else {
                Some(a)
            }
        }) {
            session::add_local_history(&self.store, &id, &track, pos_ms);
        }

        if let Ok(mut ctx) = self.session_ctx.lock() {
            ctx.started_at_ms = now;
            ctx.last_sync_ms = now;
        }

        let sync_enabled = ui_state::settings_json(&self.store)
            .get("historySync")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let Some(acc_id) = identity else {
            return;
        };
        if !sync_enabled || self.secrets.get(&acc_id).is_none() {
            return;
        }

        let started = started_at.max(1).min(now);
        if let Err(e) = self
            .history_sync
            .record(&acc_id, &track, pos_sec, started, now)
        {
            logging::warn(
                "history",
                &format!("historySync record failed: {}", e.message),
            );
            return;
        }
        self.schedule_history_flush(&acc_id);
    }

    fn schedule_history_flush(self: &Arc<Self>, identity: &str) {
        use std::sync::atomic::Ordering as AtomicOrdering;
        if self.history_flushing.swap(true, AtomicOrdering::SeqCst) {
            return;
        }
        let eng = self.clone();
        let id = identity.to_string();
        std::thread::spawn(move || {
            for (idx, delay_ms) in [0u64, 3_000, 12_000, 30_000].iter().enumerate() {
                if *delay_ms > 0 {
                    std::thread::sleep(Duration::from_millis(*delay_ms));
                }
                let sync_on = ui_state::settings_json(&eng.store)
                    .get("historySync")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if !sync_on {
                    break;
                }
                if let Ok(client) = eng.client_for(&id) {
                    let _ = eng
                        .history_sync
                        .flush(&id, &|track, pos_sec, start_ms, end_ms| {
                            client.history_sync(track, pos_sec, start_ms, end_ms)
                        });
                }
                if eng.history_sync.pending_count(&id) == 0 {
                    break;
                }
                let _ = idx;
            }
            eng.history_flushing.store(false, AtomicOrdering::SeqCst);
        });
    }

    fn meter_tick(self: &Arc<Self>, tick: u64) {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let (playing, buffering, speed) = {
            let pb = self.playback.lock().unwrap();
            (pb.is_playing, pb.is_buffering, pb.speed)
        };
        let (pos_ms, track_id) = {
            match self.reported.lock() {
                Ok(r) => (r.position_ms, r.track_id.clone()),
                Err(_) => (0, String::new()),
            }
        };
        // Update position in playback core from reports.
        if let Ok(mut pb) = self.playback.lock() {
            if !track_id.is_empty() {
                let matches = pb
                    .playing
                    .as_ref()
                    .map(|t| t.id == track_id)
                    .unwrap_or(false);
                if matches {
                    pb.resume_position_ms = pos_ms.max(0);
                }
            }
        }

        // Sleep timer check.
        let sleep_hit = {
            let pb = self.playback.lock().unwrap();
            pb.sleep_at_millis.map(|at| now_ms >= at).unwrap_or(false)
        };
        if sleep_hit {
            if let Ok(mut pb) = self.playback.lock() {
                pb.is_playing = false;
                pb.sleep_at_millis = None;
            }
            let cont_dl = ui_state::settings_json(&self.store)
                .get("continueDownloadAfterSleep")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !cont_dl {
                if let Some(p) = self.playback.lock().unwrap().playing.clone() {
                    self.downloads.pause(&[p.id]);
                }
            }
            self.force_pause_seq.fetch_add(1, Ordering::Relaxed);
        }

        // Metering observation.
        if self.ledger.active_watch() {
            let r = if tick % 20 == 0 {
                self.ledger.observe(playing, buffering, Some(speed))
            } else {
                self.ledger
                    .record_playback_state(playing, buffering, Some(speed))
            };
            if let Err(e) = r {
                logging::warn(
                    "billing",
                    &format!("meter observe failed code={} {}", e.code, e.message),
                );
                if is_hard_billing_stop(&e.code) {
                    self.force_pause_seq.fetch_add(1, Ordering::Relaxed);
                    if let Ok(mut pb) = self.playback.lock() {
                        pb.is_playing = false;
                    }
                }
                self.set_message(&e.message);
            }
        }

        // Periodic position persist every 15s.
        if tick % 15 == 0 {
            let track = self.playback.lock().unwrap().playing.clone();
            if let Some(t) = track {
                if pos_ms > 0 {
                    self.record_history(&t, pos_ms);
                }
                if tick % 60 == 0 {
                    self.sync_progress_now();
                }
            }
        }
    }

    pub fn housekeeping_tick(self: &Arc<Self>, tick: u64) {
        let settings = ui_state::settings_json(&self.store);
        let identities: Vec<String> = self
            .store
            .state()
            .get("accounts")
            .and_then(|v| v.as_object())
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();

        // Flush listening history queue for accounts.
        if settings
            .get("historySync")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
        {
            for identity in &identities {
                if self.history_sync.pending_count(identity) == 0 {
                    continue;
                }
                if let Ok(client) = self.client_for(identity) {
                    let _ =
                        self.history_sync
                            .flush(identity, &|track, pos_sec, start_ms, end_ms| {
                                client.history_sync(track, pos_sec, start_ms, end_ms)
                            });
                }
            }
        }

        // Keep cloud history cache warm so UI and resume checks never block on network.
        if tick % 20 == 0 && !self.active_identity().is_empty() {
            let _ = self.cloud_history_rows(false);
        }

        // Auto claim rewards every ~5 minutes.
        if tick % 300 == 0
            && settings
                .get("autoClaim")
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        {
            if let Ok(client) = self.active_client() {
                if client.account_available() {
                    let _ = client.auto_claim_rewards();
                }
            }
        }

        // Auto download scan every ~15 minutes.
        if tick % 900 == 0 {
            let eng = self.downloads.clone();
            for identity in &identities {
                for album_id in self.auto_download.albums(identity) {
                    let _ = self.auto_download.scan(
                        identity,
                        &album_id,
                        |tid| eng.tasks().iter().any(|t| t.id() == tid),
                        |tracks| {
                            self.download_tracks(tracks, None);
                            Ok(())
                        },
                    );
                }
            }
        }
        let _ = tick;
    }

    pub fn ui_state(&self) -> Value {
        let store = &self.store;
        let active_id = store
            .state()
            .get("activeAccountId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let identity = self.active_identity();
        let (quota_rem, quota_nd) = ui_state::active_quota(store, &identity);
        let pb_val = self.playback.lock().unwrap().snapshot_fields();
        let mut msg = self
            .last_billing_error
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        if let Some(last) = store
            .state()
            .get("settings")
            .and_then(|s| s.get("lastMessage"))
            .and_then(|v| v.as_str())
        {
            if let Some((_, text)) = last.split_once(':') {
                if text.len() > 0 {
                    msg = text.to_string();
                }
            }
        }
        let settings = ui_state::settings_json(store);
        let mut obj = serde_json::Map::new();
        obj.insert(
            "accounts".into(),
            Value::Array(ui_state::accounts_json(store, &self.ledger)),
        );
        obj.insert(
            "activeAccountId".into(),
            active_id
                .as_ref()
                .map(|s| Value::String(s.clone()))
                .unwrap_or(Value::Null),
        );
        obj.insert(
            "primaryAccountId".into(),
            store
                .state()
                .get("primaryAccountId")
                .cloned()
                .unwrap_or(Value::Null),
        );
        obj.insert("activeIdentity".into(), Value::String(identity));
        obj.insert(
            "quotaRemaining".into(),
            quota_rem
                .map(|v| Value::Number(v.into()))
                .unwrap_or(Value::Null),
        );
        obj.insert("quotaNewDevice".into(), Value::Bool(quota_nd));
        obj.insert("settings".into(), settings);
        obj.insert(
            "downloadOptions".into(),
            ui_state::download_options_json(store, &self.default_dir),
        );
        obj.insert(
            "downloads".into(),
            serde_json::to_value(self.downloads.tasks()).unwrap_or(Value::Array(vec![])),
        );
        obj.insert(
            "downloadsTotalBytes".into(),
            json!(self.downloads.total_bytes()),
        );
        {
            let mut map: std::collections::HashMap<String, (Track, i64, i64)> =
                std::collections::HashMap::new();
            for (t, pos_ms) in session::local_history(store, &active_id_str(&active_id)) {
                map.insert(t.id.clone(), (t, pos_ms, 0));
            }
            for (t, sec, at) in self.cached_cloud_history() {
                map.insert(t.id.clone(), (t, (sec * 1000.0).round() as i64, at));
            }
            let mut list: Vec<(Track, i64, i64)> = map.into_values().collect();
            list.sort_by(|a, b| b.2.cmp(&a.2));
            list.truncate(100);
            let vals: Vec<Value> = list
                .into_iter()
                .map(|(t, pos_ms, _)| {
                    let mut v = serde_json::to_value(&t).unwrap_or(json!({}));
                    if let Some(o) = v.as_object_mut() {
                        o.insert("positionMs".into(), json!(pos_ms));
                    }
                    v
                })
                .collect();
            obj.insert("history".into(), Value::Array(vals));
        }
        obj.insert(
            "message".into(),
            if msg.is_empty() {
                Value::Null
            } else {
                Value::String(msg)
            },
        );
        obj.insert("appVersion".into(), Value::String(APP_VERSION.into()));
        obj.insert(
            "forcePauseSeq".into(),
            json!(self.force_pause_seq.load(Ordering::Relaxed)),
        );
        if let Some(pb_obj) = pb_val.as_object() {
            for (k, v) in pb_obj {
                obj.insert(k.clone(), v.clone());
            }
        }
        Value::Object(obj)
    }
}

fn active_id_str(a: &Option<String>) -> String {
    a.clone().unwrap_or_default()
}

fn start_speed(eng: &Engine) -> f64 {
    eng.playback.lock().map(|p| p.speed).unwrap_or(1.0)
}

fn resolve_client_for(
    clients: &Arc<Mutex<HashMap<String, XmlyClient>>>,
    secrets: &Arc<SecretStore>,
    identity: &str,
) -> Result<XmlyClient, AppError> {
    if identity.is_empty() {
        return Ok(XmlyClient::anonymous());
    }
    if let Ok(map) = clients.lock() {
        if let Some(c) = map.get(identity) {
            return Ok(c.clone());
        }
    }
    let creds = secrets
        .get(identity)
        .ok_or_else(|| AppError::new("login_required", "请先登录喜马拉雅账号", true))?;
    let client = XmlyClient::new(Some(creds))?;
    if let Ok(mut map) = clients.lock() {
        map.insert(identity.to_string(), client.clone());
    }
    Ok(client)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_init_and_ui_state_smoke() {
        let dir =
            std::env::temp_dir().join(format!("yueting-engine-smoke-{}", uuid::Uuid::new_v4()));
        let engine = Engine::init(dir.clone()).expect("engine init");
        let v = engine.ui_state();
        assert!(v.get("settings").and_then(|s| s.get("themeMode")).is_some());
        assert!(v.get("downloads").and_then(|d| d.as_array()).is_some());
        assert!(v.get("accounts").and_then(|a| a.as_array()).is_some());
        assert_eq!(v.get("appVersion").and_then(|s| s.as_str()), Some("0.1.0"));
        engine.store.close();
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub fn merge_history_rows(
    cloud: Vec<(Track, f64, i64)>,
    pending: Vec<crate::history_sync::HistoryRecord>,
    cleared_before_ms: i64,
) -> Vec<(Track, f64, i64)> {
    let mut map: std::collections::HashMap<String, (Track, f64, i64)> =
        std::collections::HashMap::new();
    for (t, p, at) in cloud {
        if at <= cleared_before_ms {
            continue;
        }
        map.insert(t.id.clone(), (t, p, at));
    }
    for rec in pending {
        let at = rec.updated_at;
        if at <= cleared_before_ms {
            continue;
        }
        let key = rec.track.id.clone();
        let keep = map
            .get(&key)
            .map(|(_, _, cur_at)| at > *cur_at)
            .unwrap_or(true);
        if keep {
            map.insert(key, (rec.track, rec.position_seconds, at));
        }
    }
    let mut out: Vec<(Track, f64, i64)> = map.into_values().collect();
    out.sort_by(|a, b| b.2.cmp(&a.2));
    out.truncate(200);
    out
}
#[cfg(test)]
mod history_merge_tests {
    use super::*;

    fn tr(n: &str) -> Track {
        Track {
            id: format!("xmly:{}", n),
            number: n.into(),
            title: format!("t{}", n),
            album_id: "88".into(),
            ..Default::default()
        }
    }

    #[test]
    fn merge_combines_newer_pending_and_sorts_by_time() {
        let cloud = vec![(tr("1"), 10.0, 1000), (tr("2"), 20.0, 3000)];
        let pending = vec![
            crate::history_sync::HistoryRecord {
                track: tr("1"),
                position_seconds: 55.0,
                updated_at: 2000,
            },
            crate::history_sync::HistoryRecord {
                track: tr("3"),
                position_seconds: 5.0,
                updated_at: 4000,
            },
            crate::history_sync::HistoryRecord {
                track: tr("2"),
                position_seconds: 9.0,
                updated_at: 1500,
            },
        ];
        let merged = merge_history_rows(cloud, pending, 0);
        let ids: Vec<&str> = merged.iter().map(|(t, _, _)| t.number.as_str()).collect();
        assert_eq!(ids, vec!["3", "2", "1"]);
        assert!(
            (merged[1].1 - 20.0).abs() < 0.01,
            "cloud newer row for track2 wins"
        );
        assert!(
            (merged[2].1 - 55.0).abs() < 0.01,
            "pending newer row for track1 wins"
        );
        let after_clear = merge_history_rows(vec![(tr("1"), 10.0, 1000)], vec![], 1000);
        assert!(after_clear.is_empty());
    }
}

fn episode_hint(title: &str) -> Option<i32> {
    // Match Android episodeHint: 第\s*(\d{1,6})\s*[集话回期]
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"第\s*(\d{1,6})\s*[集话回期]").unwrap());
    re.captures(title)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<i32>().ok())
        .filter(|n| *n > 0)
}

fn merge_and_apply_album_queue(
    eng: &Arc<Engine>,
    album_id: &str,
    pages: &std::collections::BTreeMap<i32, Vec<Track>>,
    total: usize,
    _play_seq: u64,
) {
    let mut seen = std::collections::HashSet::new();
    let mut merged: Vec<Track> = Vec::new();
    for (_k, list) in pages {
        for t in list {
            if seen.insert(t.id.clone()) {
                merged.push(t.clone());
            }
        }
    }
    if merged.is_empty() {
        return;
    }
    if let Ok(mut pb) = eng.playback.lock() {
        let anchor_id = pb
            .playing
            .as_ref()
            .map(|t| t.id.clone())
            .unwrap_or_default();
        if !pb.album_id.is_empty() && pb.album_id.trim_start_matches("xmly:") != album_id {
            return;
        }
        let Some(idx) = merged.iter().position(|t| t.id == anchor_id) else {
            // Do not swap queue until the playing episode is present in the merged pages.
            pb.queue_all_total = pb.queue_all_total.max(total);
            return;
        };
        pb.queue = merged;
        pb.queue_index = idx;
        pb.queue_all_total = total.max(pb.queue.len());
        pb.queue_loaded_range = Some((1, pb.queue.len()));
    }
}
#[cfg(test)]
mod album_queue_tests {
    use super::*;

    #[test]
    fn episode_hint_extracts_chapter_number() {
        assert_eq!(episode_hint("【明谋和暗战篇】第126集 以乱止乱"), Some(126));
        assert_eq!(episode_hint("第 42 话 标题"), Some(42));
        assert_eq!(episode_hint("无编号标题"), None);
    }

    #[test]
    fn merge_never_replaces_queue_without_playing_anchor() {
        let dir = std::env::temp_dir().join(format!("yueting-q-test-{}", uuid::Uuid::new_v4()));
        let engine = Engine::init(dir.clone()).unwrap();
        let cur = Track {
            id: "xmly:126".into(),
            number: "126".into(),
            title: "第126集".into(),
            album_id: "500".into(),
            ..Default::default()
        };
        {
            let mut pb = engine.playback.lock().unwrap();
            pb.playing = Some(cur.clone());
            pb.album_id = "500".into();
            pb.queue = vec![cur.clone()];
            pb.queue_index = 0;
            pb.queue_all_total = 1;
        }
        let seq = engine.playback.lock().unwrap().play_request_seq;
        let mut pages = std::collections::BTreeMap::new();
        // Page 1 contains ep 1..2 but NOT 126 yet -> must not clobber queue.
        pages.insert(
            1,
            vec![
                Track {
                    id: "xmly:1".into(),
                    number: "1".into(),
                    album_id: "500".into(),
                    ..Default::default()
                },
                Track {
                    id: "xmly:2".into(),
                    number: "2".into(),
                    album_id: "500".into(),
                    ..Default::default()
                },
            ],
        );
        merge_and_apply_album_queue(&engine, "500", &pages, 300, seq);
        assert_eq!(engine.playback.lock().unwrap().queue.len(), 1);
        assert_eq!(engine.playback.lock().unwrap().queue_all_total, 300);

        // Add page containing 126 -> queue swaps and index points at 126.
        pages.insert(
            2,
            vec![
                Track {
                    id: "xmly:125".into(),
                    number: "125".into(),
                    album_id: "500".into(),
                    ..Default::default()
                },
                cur.clone(),
                Track {
                    id: "xmly:127".into(),
                    number: "127".into(),
                    album_id: "500".into(),
                    ..Default::default()
                },
            ],
        );
        merge_and_apply_album_queue(&engine, "500", &pages, 300, seq);
        {
            let pb = engine.playback.lock().unwrap();
            assert_eq!(pb.queue.len(), 5);
            assert_eq!(pb.queue_index, 3, "index points at xmly:126 in merged list");
            assert_eq!(pb.queue[pb.queue_index].id, "xmly:126");
            assert_eq!(pb.queue_all_total, 300);
        }
        engine.store.close();
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn play_in_album_falls_back_to_single_track_when_lookup_fails() {
        let dir = std::env::temp_dir().join(format!("yueting-pia-test-{}", uuid::Uuid::new_v4()));
        let engine = Engine::init(dir.clone()).unwrap();
        let track = Track {
            id: "xmly:123456".into(),
            number: "123456".into(),
            title: "第3集 测试".into(),
            album_id: "invalid_album_id".into(),
            ..Default::default()
        };
        let res = engine.play_in_album(track.clone(), 0);
        let q_len = engine.playback.lock().unwrap().queue.len();
        assert_eq!(
            q_len,
            1,
            "lookup failure must still queue the tapped track, err={:?}",
            res.err().map(|e| e.code)
        );
        engine.store.close();
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub fn choose_resume_ms(
    local: Option<(i64, i64)>,
    cloud: Option<(i64, i64)>,
) -> (i64, &'static str) {
    let (local_ms, local_at) = local.unwrap_or((0, 0));
    if let Some((c_ms, c_at)) = cloud {
        if c_ms >= 0 && (local_at == 0 || c_at > local_at) {
            return (c_ms, "cloud");
        }
    }
    if local_ms > 0 {
        (local_ms, "local")
    } else {
        (0, "none")
    }
}
#[cfg(test)]
mod resume_choice_tests {
    use super::*;

    #[test]
    fn chooses_cloud_when_phone_listened_more_recently() {
        let local = Some((120_000, 1000)); // local 2min at t=1000
        let cloud = Some((480_000, 2000)); // phone 8min at t=2000 (newer)
        assert_eq!(choose_resume_ms(local, cloud), (480_000, "cloud"));
        // Local listened later than cloud -> keep local.
        let local2 = Some((600_000, 3000));
        assert_eq!(choose_resume_ms(local2, cloud), (600_000, "local"));
        // No local -> use cloud.
        assert_eq!(choose_resume_ms(None, cloud), (480_000, "cloud"));
        // Neither -> 0.
        assert_eq!(choose_resume_ms(None, None), (0, "none"));
    }
}

/// Computes 1-based inclusive album API page range to fetch for natural episode
/// ordinals [from, to] when requesting pages in the given display order.
pub fn album_range_page_span(
    from: i32,
    to: i32,
    total: i32,
    page_size: i32,
    ascending: bool,
) -> (i32, i32) {
    let size = page_size.max(1);
    let total = total.max(1);
    let f = from.clamp(1, total);
    let t = to.clamp(f, total);
    let first = if ascending { f - 1 } else { total - t };
    let last = if ascending { t - 1 } else { total - f };
    ((first.max(0) / size) + 1, (last.max(0) / size) + 1)
}
#[cfg(test)]
mod album_order_tests {
    use super::*;

    #[test]
    fn range_pages_for_descending_and_default_desc_albums() {
        // total=500, size=200, window 1..100 in ascending display -> page 1.
        assert_eq!(album_range_page_span(1, 100, 500, 200, true), (1, 1));
        // window 401..500 in ascending display -> page 3.
        assert_eq!(album_range_page_span(401, 500, 500, 200, true), (3, 3));
        // window 1..100 natural ordinals fetched via descending pages -> tail pages 3..3
        // (positions 401..500 map to official ordinals 100..1).
        assert_eq!(album_range_page_span(1, 100, 500, 200, false), (3, 3));
        // window 401..500 natural ordinals via descending pages -> page 1 (ordinals 500..301).
        assert_eq!(album_range_page_span(401, 500, 500, 200, false), (1, 1));
    }
}
