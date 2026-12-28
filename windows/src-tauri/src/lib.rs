pub mod api;
pub mod auto_download;
pub mod backup;
pub mod download;
pub mod download_options;
pub mod engine;
pub mod error;
pub mod history_sync;
pub mod ledger;
pub mod local_server;
pub mod logging;
pub mod model;
pub mod mp3;
pub mod runtime;
pub mod secrets;
pub mod session;
pub mod sidecar;
pub mod storage;
pub mod ui_state;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use engine::{Engine, PlayStartDto};
use error::AppError;
use model::{Credentials, Track};
use storage::AppStorage;

async fn blocking<T, F>(f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::new("task_join", e.to_string(), false))?
}

fn num_param(params: &Value, key: &str) -> Option<i64> {
    params.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
    })
}

fn clean_id(value: &str) -> String {
    let v = value
        .trim()
        .trim_start_matches("xmly:")
        .trim_start_matches("album:");
    v.to_string()
}

// ------------------------------------------------------------- playback & state

#[tauri::command]
fn get_state(engine: State<'_, Arc<Engine>>) -> Value {
    engine.ui_state()
}

#[tauri::command]
fn report_playback(engine: State<'_, Arc<Engine>>, input: Value) {
    let playing = input
        .get("playing")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let buffering = input
        .get("buffering")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let position_ms = input
        .get("positionMs")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0);
    let track_id = input
        .get("trackId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let was_playing = engine
        .playback
        .lock()
        .map(|p| p.is_playing)
        .unwrap_or(false);

    if let Ok(mut pb) = engine.playback.lock() {
        pb.is_playing = playing;
        pb.is_buffering = buffering;
        if !track_id.is_empty() {
            let same = pb
                .playing
                .as_ref()
                .map(|t| t.id == track_id || t.number == clean_id(&track_id))
                .unwrap_or(false);
            if same {
                pb.resume_position_ms = position_ms;
            }
        }
    }
    if let Ok(mut r) = engine.reported.lock() {
        r.playing = playing;
        r.buffering = buffering;
        r.position_ms = position_ms;
        if !track_id.is_empty() {
            r.track_id = track_id.clone();
        }
        r.updated_at_ms = chrono::Utc::now().timestamp_millis();
    }

    if was_playing && !playing {
        engine.sync_progress_now();
        if let Some(track) = engine.playback.lock().ok().and_then(|p| p.playing.clone()) {
            let tid = if track_id.is_empty() {
                track.id.clone()
            } else {
                format!("xmly:{}", clean_id(&track_id))
            };
            if tid == track.id {
                engine.record_history(&track, position_ms);
                let (q_snap, q_idx, quality) = {
                    let pb = engine.playback.lock().unwrap();
                    (pb.queue.clone(), pb.queue_index, "auto")
                };
                session::save_play_session(
                    &engine.store,
                    &track,
                    &q_snap,
                    q_idx,
                    position_ms,
                    quality,
                );
            }
        }
        let settings = ui_state::settings_json(&engine.store);
        if settings
            .get("pauseDownloadWithPlayback")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            if !track_id.is_empty() {
                engine
                    .downloads
                    .pause(&[format!("xmly:{}", clean_id(&track_id))]);
            }
        }
    }
}

#[tauri::command]
async fn play_queue(
    engine: State<'_, Arc<Engine>>,
    tracks: Vec<Track>,
    index: usize,
    resume_position_ms: Option<i64>,
) -> Result<Option<PlayStartDto>, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let r = eng.play_queue(tracks, index, resume_position_ms.unwrap_or(0), false)?;
        if let Some(start) = &r {
            let pb = eng.playback.lock().unwrap();
            session::save_play_session(
                &eng.store,
                &start.track,
                &pb.queue,
                pb.queue_index,
                start.start_position_ms,
                "auto",
            );
        }
        Ok(r)
    })
    .await
}

#[tauri::command]
async fn play_in_album(
    engine: State<'_, Arc<Engine>>,
    track: Track,
    resume_position_ms: Option<i64>,
) -> Result<Option<PlayStartDto>, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let r = eng.play_in_album(track, resume_position_ms.unwrap_or(0))?;
        if let Some(start) = &r {
            let (q, idx) = {
                let pb = eng.playback.lock().unwrap();
                (pb.queue.clone(), pb.queue_index)
            };
            session::save_play_session(
                &eng.store,
                &start.track,
                &q,
                idx,
                start.start_position_ms,
                "auto",
            );
        }
        Ok(r)
    })
    .await
}
#[tauri::command]
async fn on_track_ended(engine: State<'_, Arc<Engine>>) -> Result<Option<PlayStartDto>, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let (sleep_end, play_mode, cur_index, queue_len) = {
            let pb = eng.playback.lock().unwrap();
            (
                pb.sleep_at_track_end,
                pb.play_mode.clone(),
                pb.queue_index,
                pb.queue.len(),
            )
        };
        if sleep_end {
            if let Ok(mut pb) = eng.playback.lock() {
                pb.sleep_at_track_end = false;
                pb.is_playing = false;
            }
            let _ = eng.ledger.stop_watch();
            return Ok(None);
        }
        if play_mode == "single" {
            let q = eng.playback.lock().unwrap().queue.clone();
            let idx = cur_index.min(q.len().saturating_sub(1));
            let _ = eng.ledger.stop_watch();
            return eng.play_queue(q, idx, 0, true);
        }
        // Ensure more tracks loaded when advancing past current queue end.
        let album_id = eng.playback.lock().unwrap().album_id.clone();
        if cur_index + 1 >= queue_len && !album_id.is_empty() {
            let _ = append_album_page(&eng, &album_id);
        }
        let next = {
            let mut pb = eng.playback.lock().unwrap();
            if cur_index + 1 < pb.queue.len() {
                pb.bump_seq();
                Some(cur_index + 1)
            } else if play_mode == "list" && !pb.queue.is_empty() {
                pb.bump_seq();
                Some(0)
            } else {
                pb.is_playing = false;
                None
            }
        };
        let _ = eng.ledger.stop_watch();
        match next {
            Some(idx) => {
                let q = eng.playback.lock().unwrap().queue.clone();
                eng.play_queue(q, idx, 0, true)
            }
            None => Ok(None),
        }
    })
    .await
}

fn append_album_page(eng: &Arc<Engine>, album_id: &str) -> Result<usize, AppError> {
    let (next_page, cur_len) = {
        let pb = eng.playback.lock().unwrap();
        let page_size = 50usize;
        let next_page = (pb.queue.len() / page_size) + 1;
        (next_page, pb.queue.len())
    };
    let client = eng.active_client()?;
    let p = client.album(album_id, next_page as i32, 50, true)?;
    let mut added = 0usize;
    if let Ok(mut pb) = eng.playback.lock() {
        for t in p.tracks {
            if !pb.queue.iter().any(|x| x.id == t.id) {
                pb.queue.push(t);
                added += 1;
            }
        }
        pb.queue_all_total = (p.total as usize).max(pb.queue.len());
        if added > 0 {
            pb.queue_loaded_range = Some((1, pb.queue.len()));
        }
        let _ = cur_len;
    }
    Ok(added)
}

#[tauri::command]
async fn step_queue(
    engine: State<'_, Arc<Engine>>,
    delta: i32,
) -> Result<Option<PlayStartDto>, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let album_id = eng.playback.lock().unwrap().album_id.clone();
        let need_more = {
            let pb = eng.playback.lock().unwrap();
            let cur = pb
                .playing
                .as_ref()
                .and_then(|p| pb.queue.iter().position(|t| t.id == p.id))
                .unwrap_or(pb.queue_index);
            if delta > 0 {
                cur + (delta as usize) >= pb.queue.len()
            } else {
                cur == 0
            }
        };
        if need_more && !album_id.is_empty() {
            let _ = append_album_page(&eng, &album_id);
        }
        let target = {
            let pb = eng.playback.lock().unwrap();
            if pb.queue.is_empty() {
                return Ok(None);
            }
            let len = pb.queue.len() as isize;
            let cur = pb
                .playing
                .as_ref()
                .and_then(|p| pb.queue.iter().position(|t| t.id == p.id))
                .unwrap_or(pb.queue_index);
            let t = cur as isize + delta as isize;
            let idx = (((t % len) + len) % len) as usize;
            Some(idx)
        };
        let _ = eng.ledger.stop_watch();
        match target {
            Some(idx) => {
                let q = eng.playback.lock().unwrap().queue.clone();
                let safe_idx = idx.min(q.len().saturating_sub(1));
                eng.play_queue(q, safe_idx, 0, true)
            }
            None => Ok(None),
        }
    })
    .await
}
#[tauri::command]
async fn load_more_queue(
    engine: State<'_, Arc<Engine>>,
    from: Option<usize>,
    to: Option<usize>,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let (album_id, target_count) = {
            let pb = eng.playback.lock().unwrap();
            (pb.album_id.clone(), to.or(from).unwrap_or(100).max(50))
        };
        if album_id.is_empty() {
            return Ok(());
        }
        let _ = target_count;
        // Fetch pages until queue has enough rows or album end.
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 40 {
                break;
            }
            let need = {
                let pb = eng.playback.lock().unwrap();
                pb.queue.len() < target_count.min(pb.queue_all_total.max(target_count))
                    && pb.queue.len() < pb.queue_all_total.max(target_count)
                    && (pb.queue_all_total == 0 || pb.queue.len() < pb.queue_all_total)
            };
            let cur_len = eng.playback.lock().unwrap().queue.len();
            if !need && cur_len >= target_count {
                break;
            }
            let added = append_album_page(&eng, &album_id)?;
            let total_now = eng.playback.lock().unwrap().queue_all_total;
            if added == 0 || cur_len + added >= total_now || cur_len >= target_count {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok(())
    })
    .await
}

#[tauri::command]
async fn set_speed(engine: State<'_, Arc<Engine>>, speed: f64) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let v = speed.clamp(0.5, 3.0);
        eng.playback.lock().unwrap().speed = v;
        ui_state::set_setting(&eng.store, "speed", json!(v))
    })
    .await
}

#[tauri::command]
async fn set_volume(engine: State<'_, Arc<Engine>>, volume: f64) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let v = volume.clamp(0.0, 1.0);
        eng.playback.lock().unwrap().volume = v;
        ui_state::set_setting(&eng.store, "volume", json!(v))
    })
    .await
}

#[tauri::command]
async fn set_effect(
    engine: State<'_, Arc<Engine>>,
    mode: String,
    strength: i64,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        ui_state::set_setting(&eng.store, "effect", Value::String(mode))?;
        ui_state::set_setting(&eng.store, "effectStrength", json!(strength.clamp(0, 100)))
    })
    .await
}

#[tauri::command]
async fn set_quality(engine: State<'_, Arc<Engine>>, quality: String) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        eng.downloads.set_default_quality(quality.clone());
        ui_state::set_setting(&eng.store, "quality", Value::String(quality))
    })
    .await
}

#[tauri::command]
async fn set_play_mode(engine: State<'_, Arc<Engine>>, play_mode: String) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let m = match play_mode.as_str() {
            "repeat" | "list" => "list",
            "single" => "single",
            "shuffle" | "random" => "random",
            other => other,
        };
        eng.playback.lock().unwrap().play_mode = m.to_string();
        ui_state::set_setting(&eng.store, "playMode", Value::String(m.to_string()))
    })
    .await
}

#[tauri::command]
async fn sleep_timer(
    engine: State<'_, Arc<Engine>>,
    minutes: Option<i32>,
    track_end: bool,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let mut pb = eng.playback.lock().unwrap();
        if track_end {
            pb.sleep_at_track_end = true;
            pb.sleep_at_millis = None;
        } else if let Some(m) = minutes {
            if m > 0 {
                pb.sleep_at_millis =
                    Some(chrono::Utc::now().timestamp_millis() + (m as i64) * 60_000);
                pb.sleep_at_track_end = false;
            } else {
                pb.sleep_at_millis = None;
                pb.sleep_at_track_end = false;
            }
        } else {
            pb.sleep_at_millis = None;
            pb.sleep_at_track_end = false;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
async fn set_skip_trim(
    engine: State<'_, Arc<Engine>>,
    enabled: bool,
    mode: String,
    intro_seconds: i32,
    outro_seconds: i32,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        ui_state::set_setting(&eng.store, "skipTrim", Value::Bool(enabled))?;
        ui_state::set_setting(
            &eng.store,
            "skipMode",
            Value::String(if mode == "manual" {
                "manual".into()
            } else {
                "smart".into()
            }),
        )?;
        ui_state::set_setting(
            &eng.store,
            "introSeconds",
            json!(intro_seconds.clamp(0, 180)),
        )?;
        ui_state::set_setting(
            &eng.store,
            "outroSeconds",
            json!(outro_seconds.clamp(0, 180)),
        )
    })
    .await
}

#[tauri::command]
async fn set_danmaku(engine: State<'_, Arc<Engine>>, enabled: bool) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || ui_state::set_setting(&eng.store, "danmaku", Value::Bool(enabled))).await
}

// ------------------------------------------------------------- downloads

#[tauri::command]
async fn download_tracks(
    engine: State<'_, Arc<Engine>>,
    tracks: Vec<Track>,
    quality: Option<String>,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        eng.download_tracks(tracks, quality);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn download_album(
    engine: State<'_, Arc<Engine>>,
    album_id: String,
    from: Option<i32>,
    to: Option<i32>,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || eng.download_album(&album_id, from, to).map(|_| ())).await
}

#[tauri::command]
async fn pause_downloads(engine: State<'_, Arc<Engine>>, ids: Vec<String>) -> Result<(), AppError> {
    let ids = ids
        .iter()
        .map(|s| format!("xmly:{}", clean_id(s)))
        .collect::<Vec<_>>();
    engine.downloads.pause(&ids);
    Ok(())
}

#[tauri::command]
async fn resume_downloads(
    engine: State<'_, Arc<Engine>>,
    ids: Vec<String>,
) -> Result<(), AppError> {
    let ids = ids
        .iter()
        .map(|s| format!("xmly:{}", clean_id(s)))
        .collect::<Vec<_>>();
    let tasks = engine.downloads.tasks();
    engine.downloads.resume(&ids);
    for t in tasks {
        if ids.iter().any(|id| id == t.id()) {
            let _ = engine.billing_tx.send(t.track);
        }
    }
    Ok(())
}

#[tauri::command]
async fn remove_downloads(
    engine: State<'_, Arc<Engine>>,
    ids: Vec<String>,
) -> Result<(), AppError> {
    let ids = ids
        .iter()
        .map(|s| format!("xmly:{}", clean_id(s)))
        .collect::<Vec<_>>();
    engine.downloads.remove(&ids);
    Ok(())
}

#[tauri::command]
fn clear_finished_downloads(engine: State<'_, Arc<Engine>>) {
    engine.downloads.clear_finished();
}

#[tauri::command]
async fn set_download_options(
    engine: State<'_, Arc<Engine>>,
    options: Value,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let mut opts = ui_state::load_download_options(&eng.store, &eng.default_dir);
        if let Some(v) = options.get("albumFolder").and_then(|v| v.as_bool()) {
            opts.album_folder = v;
        }
        if let Some(v) = options.get("nameTemplate").and_then(|v| v.as_str()) {
            let err = download_options::validate_template(v);
            if !err.is_empty() {
                return Err(AppError::new("invalid_template", err, false));
            }
            opts.name_template = v.to_string();
        }
        if let Some(v) = options.get("parallelism").and_then(|v| v.as_u64()) {
            opts.parallelism = (v as usize).clamp(1, 3);
        }
        if let Some(v) = options.get("format").and_then(|v| v.as_str()) {
            opts.format = if v == "mp3" {
                "mp3".into()
            } else {
                "original".into()
            };
        }
        if let Some(v) = options.get("mp3Bitrate").and_then(|v| v.as_i64()) {
            opts.mp3_bitrate = v as i32;
        }
        if let Some(v) = options.get("embedTags").and_then(|v| v.as_bool()) {
            opts.embed_tags = v;
        }
        if let Some(v) = options.get("embedCover").and_then(|v| v.as_bool()) {
            opts.embed_cover = v;
        }
        if let Some(v) = options.get("downloadCover").and_then(|v| v.as_bool()) {
            opts.download_cover = v;
        }
        if let Some(v) = options.get("absMetadata").and_then(|v| v.as_bool()) {
            opts.abs_metadata = v;
        }
        ui_state::save_download_options(&eng.store, &opts)
    })
    .await
}

#[tauri::command]
async fn pick_download_folder(
    app: AppHandle,
    engine: State<'_, Arc<Engine>>,
) -> Result<Option<String>, AppError> {
    let folder = app.dialog().file().blocking_pick_folder();
    let Some(fp) = folder else {
        return Ok(None);
    };
    let path = fp
        .as_path()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| fp.to_string());
    let eng = engine.inner().clone();
    let saved = path.clone();
    blocking(move || {
        let mut opts = ui_state::load_download_options(&eng.store, &eng.default_dir);
        opts.folder_path = saved;
        ui_state::save_download_options(&eng.store, &opts)?;
        Ok(Some(path))
    })
    .await
}

#[tauri::command]
fn reveal_download_folder(engine: State<'_, Arc<Engine>>, path: Option<String>) {
    let opts = ui_state::load_download_options(&engine.store, &engine.default_dir);
    let default_target = if !opts.folder_path.is_empty() {
        PathBuf::from(&opts.folder_path)
    } else {
        engine.default_dir.clone()
    };
    let target_str = path
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| default_target.to_string_lossy().to_string());
    let p = PathBuf::from(&target_str);
    if p.is_file() {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", target_str))
            .spawn();
    } else if p.is_dir() {
        let _ = std::process::Command::new("explorer").arg(&p).spawn();
    } else {
        let _ = std::process::Command::new("explorer")
            .arg(&default_target)
            .spawn();
    }
}

#[tauri::command]
async fn set_auto_download_album(
    engine: State<'_, Arc<Engine>>,
    album_id: String,
    enabled: bool,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let identity = eng.active_identity();
        if identity.is_empty() {
            return Err(AppError::new("login_required", "请先登录账号", true));
        }
        let clean = clean_id(&album_id);
        let client = eng.client_for(&identity)?;
        eng.auto_download
            .set_enabled(&identity, &clean, enabled, || {
                let mut ids = Vec::new();
                for page in 1..=20 {
                    let p = client.album(&clean, page, 200, true)?;
                    let n = p.tracks.len();
                    for t in p.tracks {
                        ids.push(t.id);
                    }
                    if n < 200 || ids.len() as i32 >= p.total {
                        break;
                    }
                }
                Ok(ids)
            })
    })
    .await
}

#[tauri::command]
fn get_auto_download_albums(engine: State<'_, Arc<Engine>>) -> Vec<String> {
    engine.auto_download.albums(&engine.active_identity())
}

// ------------------------------------------------------------- accounts & billing

#[tauri::command]
async fn import_cookie(
    engine: State<'_, Arc<Engine>>,
    cookie_text: String,
) -> Result<Value, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let creds = Credentials::parse(&cookie_text)?;
        let client = crate::api::XmlyClient::new(Some(creds.clone()))?;
        client.get_quota().map_err(|e| {
            AppError::new(
                if e.code.is_empty() {
                    "login_expired"
                } else {
                    &e.code
                },
                format!("Cookie 验证未通过：{}", e.message),
                true,
            )
        })?;
        eng.add_credentials(creds, "", None)?;
        Ok(eng.ui_state())
    })
    .await
}

#[tauri::command]
async fn verify_sms(
    engine: State<'_, Arc<Engine>>,
    challenge_id: String,
    code: String,
) -> Result<Value, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let result = eng
            .login_client
            .lock()
            .map_err(|_| AppError::new("lock", "登录锁异常", false))?
            .verify_sms(&challenge_id, &code)?;
        eng.add_credentials(
            result.credentials,
            &result.nickname,
            result.avatar_url.as_deref(),
        )?;
        Ok(eng.ui_state())
    })
    .await
}

#[tauri::command]
async fn run_geetest(
    app: AppHandle,
    engine: State<'_, Arc<Engine>>,
    captcha_id: Option<String>,
) -> Result<BTreeMap<String, String>, AppError> {
    let id = captcha_id.unwrap_or_else(|| api::CAPTCHA_ID.to_string());
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    engine.local_server.set_geetest_sender(Some(tx));
    let url_str = engine.local_server.geetest_url(&id);
    let url = url::Url::parse(&url_str).map_err(|e| AppError::new("url", e.to_string(), false))?;
    if let Some(existing) = app.get_webview_window("geetest") {
        let _ = existing.close();
    }
    let window =
        tauri::WebviewWindowBuilder::new(&app, "geetest", tauri::WebviewUrl::External(url))
            .title("安全验证")
            .inner_size(420.0, 560.0)
            .resizable(false)
            .center()
            .build()
            .map_err(|e| AppError::new("window", format!("无法打开验证窗口: {}", e), false))?;

    let received =
        tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(180)))
            .await;
    engine.local_server.set_geetest_sender(None);
    let _ = app.get_webview_window("geetest").map(|w| w.close());

    let value = match received {
        Ok(Ok(v)) => v,
        _ => {
            return Err(AppError::new(
                "captcha_cancelled",
                "安全验证超时未完成",
                false,
            ))
        }
    };
    let kind = value.get("_kind").and_then(|v| v.as_str()).unwrap_or("");
    if kind != "success" {
        return Err(AppError::new(
            "captcha_cancelled",
            "安全验证已取消或未通过",
            false,
        ));
    }
    let mut map = BTreeMap::new();
    for key in [
        "captcha_id",
        "lot_number",
        "pass_token",
        "gen_time",
        "captcha_output",
    ] {
        if let Some(s) = value.get(key).and_then(|v| v.as_str()) {
            map.insert(key.to_string(), s.to_string());
        }
    }
    if map.len() != 5 {
        return Err(AppError::new(
            "invalid_captcha",
            "安全验证结果字段不完整，请重试",
            false,
        ));
    }
    let _ = window;
    Ok(map)
}

#[tauri::command]
async fn sign_out_account(
    engine: State<'_, Arc<Engine>>,
    identity: Option<String>,
) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let target = identity.unwrap_or_else(|| eng.active_identity());
        eng.secrets.remove(&target)?;
        eng.ledger.remove_account(&target)?;
        let remaining: Vec<String> = eng
            .store
            .state()
            .get("accounts")
            .and_then(|v| v.as_object())
            .map(|o| {
                o.keys()
                    .filter(|k| k.as_str() != target && eng.secrets.get(k).is_some())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        eng.store.transaction(|s| {
            if let Some(obj) = s.get_mut("accounts").and_then(|a| a.as_object_mut()) {
                obj.remove(&target);
            }
            if s.get("activeAccountId").and_then(|v| v.as_str()) == Some(&target) {
                s["activeAccountId"] = remaining
                    .first()
                    .cloned()
                    .map(Value::String)
                    .unwrap_or(Value::Null);
            }
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn remove_account(engine: State<'_, Arc<Engine>>, identity: String) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        eng.secrets.remove(&identity)?;
        eng.ledger.remove_account(&identity)?;
        if let Ok(mut map) = eng.clients.lock() {
            map.remove(&identity);
        }
        let next_active = {
            let st = eng.store.state();
            let cur = st
                .get("activeAccountId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let others: Vec<String> = st
                .get("accounts")
                .and_then(|v| v.as_object())
                .map(|o| {
                    o.keys()
                        .filter(|k| k.as_str() != identity && eng.secrets.get(k).is_some())
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if cur == identity {
                others.first().cloned()
            } else {
                None
            }
        };
        eng.store.transaction(|s| {
            if let Some(obj) = s.get_mut("accounts").and_then(|a| a.as_object_mut()) {
                obj.remove(&identity);
            }
            if let Some(n) = next_active {
                s["activeAccountId"] = Value::String(n);
            }
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn switch_account(engine: State<'_, Arc<Engine>>, identity: String) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        if eng.secrets.get(&identity).is_none() {
            return Err(AppError::new(
                "login_required",
                "该账号凭据不存在，请重新登录",
                true,
            ));
        }
        let _ = eng.ledger.stop_watch();
        eng.store.transaction(|s| {
            s["activeAccountId"] = Value::String(identity);
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn set_primary_account(
    engine: State<'_, Arc<Engine>>,
    identity: String,
) -> Result<(), AppError> {
    engine.store.transaction(|s| {
        s["primaryAccountId"] = Value::String(identity);
        Ok(())
    })
}

#[tauri::command]
async fn rename_account(
    engine: State<'_, Arc<Engine>>,
    identity: String,
    nickname: String,
) -> Result<(), AppError> {
    let nick = nickname.trim().to_string();
    engine.store.transaction(|s| {
        if s.get("accounts").and_then(|a| a.get(&identity)).is_some() {
            s["accounts"][&identity]["nickname"] = Value::String(nick);
        }
        Ok(())
    })
}

#[tauri::command]
async fn sync_profile(engine: State<'_, Arc<Engine>>) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let identity = eng.active_identity();
        if identity.is_empty() { return Err(AppError::new("login_required", "请先登录账号", true)); }
        let client = eng.client_for(&identity)?;
        let profile = client.profile()?;
        let quota = client.get_quota()?;
        eng.store.transaction(|s| {
            if s.get("accounts").and_then(|a| a.get(&identity)).is_some() {
                if let Some(n) = profile.get("nickname").and_then(|v| v.as_str()) { s["accounts"][&identity]["nickname"] = Value::String(n.to_string()); }
                if let Some(av) = profile.get("avatarUrl").and_then(|v| v.as_str()) { s["accounts"][&identity]["avatarUrl"] = Value::String(av.to_string()); }
                s["accounts"][&identity]["quota"] = json!({ "remainingSeconds": quota.remaining_seconds, "newDevice": quota.new_device });
            }
            Ok(())
        })?;
        // Merge cloud history into local history for cross-device continuity.
        if let Ok(h) = client.history_newest(50) {
            if let Some(list) = h.get("list").and_then(|v| v.as_array()) {
                for row in list.iter().rev() {
                    if let Some(t) = row.get("track") {
                        if let Ok(track) = serde_json::from_value::<Track>(t.clone()) {
                            session::add_local_history(&eng.store, &identity, &track, (row.get("positionSeconds").and_then(|v| v.as_f64()).unwrap_or(0.0) * 1000.0) as i64);
                        }
                    }
                }
            }
        }
        Ok(())
    }).await
}

#[tauri::command]
async fn query_quota(engine: State<'_, Arc<Engine>>) -> Result<i64, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let identity = eng.active_identity();
        if identity.is_empty() {
            return Err(AppError::new("login_required", "请先登录账号", true));
        }
        let client = eng.client_for(&identity)?;
        let q = client.get_quota()?;
        eng.store.transaction(|s| {
            if s.get("accounts").and_then(|a| a.get(&identity)).is_some() {
                s["accounts"][&identity]["quota"] =
                    json!({ "remainingSeconds": q.remaining_seconds, "newDevice": q.new_device });
            }
            Ok(())
        })?;
        Ok(q.remaining_seconds)
    })
    .await
}

#[tauri::command]
async fn claim_reward_once(engine: State<'_, Arc<Engine>>) -> Result<String, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let client = eng.active_client()?;
        let r = client.reward_claim_default()?;
        let q = client.get_quota().ok();
        if let Some(q) = &q {
            let identity = eng.active_identity();
            if !identity.is_empty() {
                let _ = eng.store.transaction(|s| {
                    if s.get("accounts").and_then(|a| a.get(&identity)).is_some() {
                        s["accounts"][&identity]["quota"] = json!({ "remainingSeconds": q.remaining_seconds, "newDevice": q.new_device });
                    }
                    Ok(())
                });
            }
        }
        let msg = r.get("data").and_then(|d| d.get("msg").or_else(|| d.get("message")).or_else(|| d.get("tip"))).and_then(|v| v.as_str()).map(|s| s.to_string());
        Ok(msg.unwrap_or_else(|| match q { Some(q) => format!("领取完成，当前剩余听时 {} 秒", q.remaining_seconds), None => "领取请求已提交".into() }))
    }).await
}

#[tauri::command]
async fn set_auto_claim(engine: State<'_, Arc<Engine>>, enabled: bool) -> Result<(), AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        ui_state::set_setting(&eng.store, "autoClaim", Value::Bool(enabled))?;
        eng.store.transaction(|s| {
            if let Some(obj) = s.get_mut("accounts").and_then(|a| a.as_object_mut()) {
                for (_, v) in obj.iter_mut() {
                    v["autoClaim"] = Value::Bool(enabled);
                }
            }
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn resume_rewards(engine: State<'_, Arc<Engine>>) -> Result<String, AppError> {
    let eng = engine.inner().clone();
    blocking(move || {
        let client = eng.active_client()?;
        let r = client.auto_claim_rewards()?;
        let last = r
            .get("lastError")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !last.is_empty() {
            Ok(last)
        } else {
            Ok("领取完成，已无可领取档位".into())
        }
    })
    .await
}

#[tauri::command]
async fn quota_diagnostics(engine: State<'_, Arc<Engine>>) -> Result<String, AppError> {
    let eng = engine.inner().clone();
    blocking(move || eng.active_client()?.quota_diagnostics()).await
}

// ------------------------------------------------------------- settings / logs / backup

#[tauri::command]
async fn set_theme_mode(
    engine: State<'_, Arc<Engine>>,
    theme_mode: String,
) -> Result<(), AppError> {
    ui_state::set_setting(&engine.store, "themeMode", Value::String(theme_mode))
}

#[tauri::command]
async fn set_seed_color(engine: State<'_, Arc<Engine>>, seed_color: i64) -> Result<(), AppError> {
    ui_state::set_setting(&engine.store, "seedColor", json!(seed_color & 0xffffff))
}

#[tauri::command]
async fn set_history_sync(engine: State<'_, Arc<Engine>>, enabled: bool) -> Result<(), AppError> {
    ui_state::set_setting(&engine.store, "historySync", Value::Bool(enabled))
}

#[tauri::command]
async fn set_pause_download_with_playback(
    engine: State<'_, Arc<Engine>>,
    enabled: bool,
) -> Result<(), AppError> {
    ui_state::set_setting(
        &engine.store,
        "pauseDownloadWithPlayback",
        Value::Bool(enabled),
    )
}

#[tauri::command]
async fn set_continue_download_after_sleep(
    engine: State<'_, Arc<Engine>>,
    enabled: bool,
) -> Result<(), AppError> {
    ui_state::set_setting(
        &engine.store,
        "continueDownloadAfterSleep",
        Value::Bool(enabled),
    )
}

#[tauri::command]
fn get_logs() -> Vec<String> {
    logging::snapshot()
}

#[tauri::command]
fn clear_logs() {
    logging::clear();
}

#[tauri::command]
async fn export_logs(app: AppHandle) -> Result<String, AppError> {
    let fname = format!(
        "yueting-log-{}.txt",
        chrono::Local::now().format("%Y%m%d-%H%M")
    );
    let picked = app
        .dialog()
        .file()
        .set_file_name(&fname)
        .add_filter("日志文本", &["txt"])
        .blocking_save_file();
    let Some(fp) = picked else {
        return Err(AppError::new("cancelled", "已取消导出", false));
    };
    let path = fp
        .as_path()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from(fp.to_string()));
    std::fs::write(&path, logging::export_text())?;
    Ok(path.to_string_lossy().to_string())
}

pub fn perform_import_text(eng: &Arc<Engine>, text: &str) -> Result<String, AppError> {
    let parsed = crate::backup::parse_backup_text(text)?;
    let before = eng.store.state();
    let cur_app = ui_state::settings_json(&eng.store);
    let existing_secrets: Vec<String> = eng.secrets.all().iter().map(|c| c.identity()).collect();
    let mut all_identities: Vec<String> = parsed.credentials.iter().map(|c| c.identity()).collect();
    for id in existing_secrets {
        if !all_identities.contains(&id) {
            all_identities.push(id);
        }
    }

    let mut adapted =
        crate::backup::adapt_state_for_windows(parsed.state, &before, &cur_app, &all_identities);
    // Validate before touching secrets or current state.
    AppStorage::validate(&adapted)?;
    let _ = eng.ledger.stop_watch();

    for creds in &parsed.credentials {
        eng.secrets.put(creds)?;
        if let Ok(client) = crate::api::XmlyClient::new(Some(creds.clone())) {
            if let Ok(mut map) = eng.clients.lock() {
                map.insert(creds.identity(), client);
            }
        }
        let id = creds.identity();
        if !adapted
            .get("accounts")
            .map(|v| v.is_object())
            .unwrap_or(false)
        {
            adapted["accounts"] = json!({});
        }
        if adapted.get("accounts").and_then(|a| a.get(&id)).is_none() {
            adapted["accounts"][&id] = json!({ "uid": creds.uid(), "nickname": "喜马拉雅用户" });
        }
    }

    let preferred = adapted
        .get("activeAccountId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let chosen = preferred
        .clone()
        .filter(|s| eng.secrets.get(s).is_some())
        .or_else(|| parsed.credentials.first().map(|c| c.identity()))
        .or_else(|| preferred.filter(|s| eng.secrets.get(s).is_some()));
    adapted["activeAccountId"] = chosen.clone().map(Value::String).unwrap_or(Value::Null);
    if let Some(p) = chosen {
        let prim = adapted
            .get("primaryAccountId")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if prim
            .as_deref()
            .map(|s| eng.secrets.get(s).is_none())
            .unwrap_or(true)
        {
            adapted["primaryAccountId"] = Value::String(p);
        }
    }
    AppStorage::validate(&adapted)?;

    eng.store.transaction(|s| {
        let keys: Vec<String> = s
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        if let Some(obj) = s.as_object_mut() {
            for k in keys {
                obj.remove(&k);
            }
            if let Some(nobj) = adapted.as_object() {
                for (k, v) in nobj {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
        Ok(())
    })?;
    logging::info(
        "backup",
        &format!(
            "backup imported with {} credentials",
            parsed.credentials.len()
        ),
    );

    // Refresh nickname/avatar/quota asynchronously so restore returns instantly.
    let eng_bg = eng.clone();
    let ids: Vec<String> = if !parsed.credentials.is_empty() {
        parsed.credentials.iter().map(|c| c.identity()).collect()
    } else {
        let cur = eng.active_identity();
        if cur.is_empty() {
            Vec::new()
        } else {
            vec![cur]
        }
    };
    std::thread::spawn(move || {
        for id in ids {
            if let Ok(client) = eng_bg.client_for(&id) {
                let profile = client.profile().ok();
                let quota = client.get_quota().ok();
                let _ = eng_bg.store.transaction(|s| {
                    if s.get("accounts").and_then(|a| a.get(&id)).is_some() {
                        if let Some(p) = &profile {
                            if let Some(n) = p.get("nickname").and_then(|v| v.as_str()).filter(|n| !n.is_empty()) {
                                s["accounts"][&id]["nickname"] = Value::String(n.to_string());
                            }
                            if let Some(av) = p.get("avatarUrl").and_then(|v| v.as_str()) {
                                s["accounts"][&id]["avatarUrl"] = Value::String(av.to_string());
                            }
                        }
                        if let Some(q) = &quota {
                            s["accounts"][&id]["quota"] = json!({ "remainingSeconds": q.remaining_seconds, "newDevice": q.new_device });
                        }
                    }
                    Ok(())
                });
            }
        }
    });

    Ok(format!(
        "已恢复备份（恢复 {} 个账号）",
        parsed.credentials.len()
    ))
}

#[tauri::command]
async fn export_backup(app: AppHandle, engine: State<'_, Arc<Engine>>) -> Result<String, AppError> {
    let picked = app
        .dialog()
        .file()
        .set_file_name("yueting-backup.json")
        .add_filter("备份文件", &["json"])
        .blocking_save_file();
    let Some(fp) = picked else {
        return Err(AppError::new("cancelled", "已取消导出", false));
    };
    let path = fp
        .as_path()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from(fp.to_string()));
    let payload =
        crate::backup::build_backup_envelope(&engine.store.state(), &engine.secrets.all());
    let text = serde_json::to_string_pretty(&payload)
        .map_err(|e| AppError::new("json", e.to_string(), false))?;
    std::fs::write(&path, text)?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn import_backup(app: AppHandle, engine: State<'_, Arc<Engine>>) -> Result<String, AppError> {
    let picked = app
        .dialog()
        .file()
        .add_filter("备份文件", &["json"])
        .blocking_pick_file();
    let Some(fp) = picked else {
        return Err(AppError::new("cancelled", "已取消导入", false));
    };
    let path = fp
        .as_path()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from(fp.to_string()));
    let text = std::fs::read_to_string(&path)?;
    let eng = engine.inner().clone();
    blocking(move || perform_import_text(&eng, &text)).await
}

#[tauri::command]
async fn clear_audio_cache(engine: State<'_, Arc<Engine>>) -> Result<u64, AppError> {
    let dir = engine.data_dir.join("stream-cache");
    let mut freed = 0u64;
    if dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                if let Ok(m) = e.metadata() {
                    freed += m.len();
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok(freed)
}

// ------------------------------------------------------------- generic client_api

#[tauri::command]
async fn client_api(
    engine: State<'_, Arc<Engine>>,
    action: String,
    params: Value,
) -> Result<Value, AppError> {
    let eng = engine.inner().clone();
    blocking(move || dispatch_client_api(&eng, &action, &params)).await
}

fn extract_track_array(v: &Value, keys: &[&str]) -> Vec<Value> {
    for k in keys {
        if let Some(arr) = v.get(*k).and_then(|x| x.as_array()) {
            return arr.clone();
        }
    }
    if let Some(arr) = v.as_array() {
        return arr.clone();
    }
    if let Some(inner) = v.get("data").or_else(|| v.get("result")) {
        for k in keys {
            if let Some(arr) = inner.get(*k).and_then(|x| x.as_array()) {
                return arr.clone();
            }
        }
    }
    Vec::new()
}

fn dispatch_client_api(eng: &Arc<Engine>, action: &str, params: &Value) -> Result<Value, AppError> {
    match action {
        "send_sms" => {
            let mobile = params
                .get("mobile")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let map: BTreeMap<String, String> = params
                .get("geetest")
                .cloned()
                .map(|v| serde_json::from_value(v).unwrap_or_default())
                .unwrap_or_default();
            let login = eng
                .login_client
                .lock()
                .map_err(|_| AppError::new("lock", "登录锁异常", false))?;
            let challenge = login.send_sms(&mobile, &map)?;
            Ok(Value::String(challenge))
        }
        "home_channels" => {
            let st = eng.store.state();
            let saved = st
                .get("settings")
                .and_then(|s| s.get("homeChannels"))
                .cloned();
            if let Some(s) = saved {
                let order = s
                    .get("order")
                    .cloned()
                    .unwrap_or(json!([2, 22, 4, 6, 7, 8]));
                let hidden = s.get("hidden").cloned().unwrap_or(json!([]));
                return Ok(json!({ "order": order, "hidden": hidden }));
            }
            let mut order = vec![2, 22, 4, 6, 7, 8];
            if let Ok(ch) = eng.active_client()?.channels() {
                if let Some(list) = ch.get("list").and_then(|v| v.as_array()) {
                    for item in list {
                        if let Some(id) = item.get("pageId").and_then(|v| v.as_i64()) {
                            if !order.contains(&id) {
                                order.push(id);
                            }
                        }
                    }
                }
            }
            Ok(json!({ "order": order, "hidden": [] }))
        }
        "set_home_channels" => {
            let order = params.get("order").cloned().unwrap_or(json!([]));
            let hidden = params.get("hidden").cloned().unwrap_or(json!([]));
            eng.store.transaction(|s| {
                s["settings"]["homeChannels"] = json!({ "order": order, "hidden": hidden });
                Ok(())
            })?;
            Ok(json!({ "ok": true }))
        }
        "home_recommend" => {
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let client = eng.active_client()?;
            let mut page_id = 2i32;
            if let Ok(ch) = client.channels() {
                let items = ch
                    .get("list")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                // Prefer the 推荐 channel when present; otherwise first channel.
                let rec = items
                    .iter()
                    .find(|it| {
                        it.get("title")
                            .and_then(|t| t.as_str())
                            .unwrap_or("")
                            .contains("推荐")
                    })
                    .or_else(|| items.first());
                if let Some(pid) = rec.and_then(|it| it.get("pageId")).and_then(|v| v.as_i64()) {
                    page_id = pid as i32;
                }
            }
            let base = client.home(page_id, None)?;
            if page <= 1 {
                return Ok(base);
            }
            let tabs = base
                .get("tabs")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if tabs.is_empty() {
                return Ok(base);
            }
            let idx = ((page - 1) as usize).min(tabs.len() - 1);
            let tab_id = tabs
                .get(idx)
                .and_then(|t| t.get("tabId"))
                .and_then(|v| v.as_i64())
                .map(|n| n as i32);
            match tab_id {
                Some(tid) => client.home(page_id, Some(tid)).or(Ok(base)),
                None => Ok(base),
            }
        }
        "home_categories" => eng.active_client()?.categories(),
        "home_rank" => {
            let client = eng.active_client()?;
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let rank_filter = num_param(params, "rankId");
            let lists = client.ranking_lists()?;
            let items = lists
                .get("list")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let mut boards = Vec::new();
            for item in items.into_iter().take(8) {
                let id = item.get("id").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                if id == 0 {
                    continue;
                }
                if let Some(rf) = rank_filter {
                    if rf != id as i64 {
                        continue;
                    }
                }
                let key = item
                    .get("key")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("排行榜")
                    .to_string();
                if let Ok(r) = client.ranking_albums(id, &key, page, 30) {
                    let albums = r.get("albums").cloned().unwrap_or(Value::Array(vec![]));
                    boards.push(json!({ "title": title, "rankName": title, "list": albums }));
                }
            }
            Ok(Value::Array(boards))
        }
        "category_albums" => {
            let category_id = num_param(params, "categoryId").unwrap_or(1) as i32;
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let sort_str = params.get("sort").and_then(|v| v.as_str()).unwrap_or("");
            let sort = if sort_str.contains("new") || sort_str.contains("更新") || sort_str == "2"
            {
                2
            } else {
                1
            };
            eng.active_client()?
                .category_albums(category_id, None, sort, page, 40)
        }
        "search" => {
            let keyword = params
                .get("keyword")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let kind = params.get("kind").and_then(|v| v.as_str()).unwrap_or("all");
            let client = eng.active_client()?;
            if kind == "track" || kind == "album" {
                return Ok(
                    serde_json::to_value(client.search(&keyword, kind, page, 30)?)
                        .unwrap_or(json!({})),
                );
            }
            let t_res = client.search(&keyword, "track", page, 20);
            let a_res = client.search(&keyword, "album", page, 20);
            let (tracks, t_total) = match t_res {
                Ok(p) => (p.tracks, p.total),
                Err(_) => (Vec::new(), 0),
            };
            let (albums, a_total) = match a_res {
                Ok(p) => (p.albums, p.total),
                Err(_) => (Vec::new(), 0),
            };
            Ok(
                json!({ "tracks": tracks, "albums": albums, "page": page, "pageSize": 20, "total": t_total + a_total, "kind": "all" }),
            )
        }
        "album_page" => {
            let id = clean_id(params.get("albumId").and_then(|v| v.as_str()).unwrap_or(""));
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let page_size = num_param(params, "pageSize").unwrap_or(200).clamp(1, 200) as i32;
            let asc = params
                .get("ascending")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let mut p = eng.active_client()?.album(&id, page, page_size, asc)?;
            if p.album.cover_url.is_none() {
                p.album.cover_url = p.tracks.iter().find_map(|t| t.cover_url.clone());
            }
            Ok(serde_json::to_value(p).unwrap_or(json!({})))
        }
        "album_detail" => {
            let id = clean_id(params.get("albumId").and_then(|v| v.as_str()).unwrap_or(""));
            let mut p = eng.active_client()?.album(&id, 1, 1, true)?;
            if p.album.cover_url.is_none() {
                p.album.cover_url = p.tracks.iter().find_map(|t| t.cover_url.clone());
            }
            let mut val = serde_json::to_value(&p.album).unwrap_or(json!({}));
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "categoryTitle".into(),
                    p.album
                        .raw
                        .get("categoryTitle")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                obj.insert(
                    "isSubscribed".into(),
                    p.album
                        .raw
                        .get("isSubscribed")
                        .cloned()
                        .unwrap_or(Value::Bool(false)),
                );
            }
            Ok(val)
        }
        "track_detail" => {
            let id = clean_id(params.get("trackId").and_then(|v| v.as_str()).unwrap_or(""));
            let t = eng.active_client()?.track(&id)?;
            Ok(serde_json::to_value(t).unwrap_or(Value::Null))
        }
        "track_comments" => {
            let id = clean_id(params.get("trackId").and_then(|v| v.as_str()).unwrap_or(""));
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            eng.active_client()?.track_comments(&id, page, 20)
        }
        "danmaku" => {
            // Like Android CoverDanmaku, barrage pills come from hot track comments.
            let id = clean_id(params.get("trackId").and_then(|v| v.as_str()).unwrap_or(""));
            let raw = eng.active_client()?.track_comments(&id, 1, 40)?;
            let comments = raw
                .get("comments")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let items: Vec<Value> = comments
                .iter()
                .map(|c| {
                    let text = c
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let idv = c
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let likes = c.get("likes").and_then(|v| v.as_i64()).unwrap_or(0);
                    json!({ "id": idv, "text": text, "content": text, "highlighted": likes >= 20 })
                })
                .collect();
            Ok(Value::Array(items))
        }
        "subscribe_album" => {
            let id = clean_id(params.get("albumId").and_then(|v| v.as_str()).unwrap_or(""));
            let sub = params
                .get("subscribe")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            eng.active_client()?.set_subscribed_default(&id, sub)?;
            Ok(json!({ "ok": true }))
        }
        "is_subscribed" => {
            let id = clean_id(params.get("albumId").and_then(|v| v.as_str()).unwrap_or(""));
            let client = eng.active_client()?;
            if let Ok(p) = client.album(&id, 1, 1, true) {
                if let Some(b) = p.album.raw.get("isSubscribed").and_then(|v| v.as_bool()) {
                    return Ok(Value::Bool(b));
                }
            }
            if let Ok(s) = client.subscriptions_default(1) {
                let items = s
                    .get("items")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                for it in items {
                    let aid = it
                        .get("album")
                        .and_then(|a| a.get("id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    if aid == id {
                        return Ok(Value::Bool(true));
                    }
                }
            }
            Ok(Value::Bool(false))
        }
        "toggle_like_track" => {
            let id = clean_id(params.get("trackId").and_then(|v| v.as_str()).unwrap_or(""));
            let like = params.get("like").and_then(|v| v.as_bool()).unwrap_or(true);
            eng.active_client()?.set_liked(&id, like)?;
            let identity = eng.active_identity();
            if !identity.is_empty() {
                let key = format!("xmly:{}", id);
                let _ = eng.store.transaction(|s| {
                    if !s.get("library").map(|v| v.is_object()).unwrap_or(false) {
                        s["library"] = json!({});
                    }
                    if !s["library"]
                        .get(&identity)
                        .map(|v| v.is_object())
                        .unwrap_or(false)
                    {
                        s["library"][&identity] = json!({});
                    }
                    let mut arr = s["library"][&identity]
                        .get("likedIds")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    arr.retain(|v| v.as_str() != Some(&key));
                    if like {
                        arr.push(Value::String(key));
                    }
                    s["library"][&identity]["likedIds"] = Value::Array(arr);
                    Ok(())
                });
            }
            Ok(json!({ "ok": true }))
        }
        "is_liked_track" => {
            let id = clean_id(params.get("trackId").and_then(|v| v.as_str()).unwrap_or(""));
            let key = format!("xmly:{}", id);
            let identity = eng.active_identity();
            if identity.is_empty() {
                return Ok(Value::Bool(false));
            }
            let st = eng.store.state();
            let found = st
                .get("library")
                .and_then(|l| l.get(&identity))
                .and_then(|l| l.get("likedIds"))
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().any(|v| v.as_str() == Some(&key)))
                .unwrap_or(false);
            Ok(Value::Bool(found))
        }
        "add_bookmark" => {
            let id_str = clean_id(params.get("trackId").and_then(|v| v.as_str()).unwrap_or(""));
            let identity = eng.active_identity();
            if identity.is_empty() {
                return Err(AppError::new("login_required", "请先登录账号", true));
            }
            let track = {
                let pb = eng.playback.lock().unwrap();
                pb.playing
                    .clone()
                    .filter(|t| t.number == id_str)
                    .or_else(|| pb.queue.iter().find(|t| t.number == id_str).cloned())
            };
            let track = match track {
                Some(t) => t,
                None => eng.active_client()?.track(&id_str)?,
            };
            let pos = eng.playback.lock().unwrap().resume_position_ms;
            session::add_bookmark(&eng.store, &identity, &track, pos);
            Ok(json!({ "ok": true }))
        }
        "listening_tab_data" => {
            let tab = params
                .get("tab")
                .and_then(|v| v.as_str())
                .unwrap_or("favorites");
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let identity = eng.active_identity();
            if tab == "bookmarks" {
                let list = if identity.is_empty() {
                    Vec::new()
                } else {
                    session::local_bookmarks(&eng.store, &identity)
                };
                return Ok(Value::Array(
                    list.iter()
                        .map(|t| serde_json::to_value(t).unwrap_or(Value::Null))
                        .collect(),
                ));
            }
            if tab == "history" {
                let list = if identity.is_empty() {
                    Vec::new()
                } else {
                    ui_state::history_tracks_json(&eng.store, &identity)
                };
                return Ok(Value::Array(
                    list.iter()
                        .map(|t| serde_json::to_value(t).unwrap_or(Value::Null))
                        .collect(),
                ));
            }
            if identity.is_empty() {
                return Err(AppError::new(
                    "login_required",
                    "请先登录后查看该内容",
                    true,
                ));
            }
            let client = eng.client_for(&identity)?;
            match tab {
                "favorites" => {
                    let r = client.favorites(page, 30)?;
                    Ok(Value::Array(extract_track_array(
                        &r,
                        &["items", "tracks", "list"],
                    )))
                }
                "updates" => {
                    let r = client.updates(None, 30)?;
                    let items = extract_track_array(&r, &["items", "list"]);
                    let tracks: Vec<Value> = items
                        .iter()
                        .filter_map(|it| it.get("track").cloned().or_else(|| Some(it.clone())))
                        .collect();
                    Ok(Value::Array(tracks))
                }
                _ => Ok(Value::Array(Vec::new())),
            }
        }
        "listening_subscriptions" => {
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let identity = eng.active_identity();
            if identity.is_empty() {
                return Err(AppError::new("login_required", "请先登录后查看订阅", true));
            }
            let r = eng.client_for(&identity)?.subscriptions(page, 30)?;
            let items = r
                .get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let albums: Vec<Value> = items
                .iter()
                .filter_map(|it| it.get("album").cloned())
                .collect();
            let has_more = r.get("hasMore").and_then(|v| v.as_bool()).unwrap_or(false);
            Ok(json!({ "albums": albums, "hasMore": has_more }))
        }
        "history_merged" => {
            let identity = eng.active_identity();
            let cleared_before = eng
                .store
                .state()
                .get("settings")
                .and_then(|s| s.get("historyClearedAt"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if identity.is_empty() {
                return Ok(Value::Array(Vec::new()));
            }
            let pending = eng.history_sync.pending(&identity);
            let cloud: Vec<(Track, f64, i64)> = eng.cloud_history_rows(false);
            let merged = crate::engine::merge_history_rows(cloud, pending, cleared_before);
            let arr: Vec<Value> = merged
                .into_iter()
                .map(|(t, pos_sec, _at)| {
                    let mut v = serde_json::to_value(&t).unwrap_or(json!({}));
                    if let Some(o) = v.as_object_mut() {
                        o.insert(
                            "positionMs".into(),
                            json!((pos_sec * 1000.0).round() as i64),
                        );
                    }
                    v
                })
                .collect();
            Ok(Value::Array(arr))
        }
        "cloud_history" => eng.active_client()?.history_newest(100),
        "delete_cloud_history" => {
            let ids: Vec<String> = params
                .get("trackIds")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(clean_id))
                        .collect()
                })
                .unwrap_or_default();
            let client = eng.active_client()?;
            if let Ok(h) = client.history_records() {
                if let Some(list) = h.get("list").and_then(|v| v.as_array()) {
                    for row in list {
                        let t = row.get("track");
                        let tnum = t
                            .and_then(|x| x.get("number"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if ids.iter().any(|i| i == tnum) {
                            let aid = t
                                .and_then(|x| x.get("albumKey"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            if !aid.is_empty() {
                                let _ = client.history_delete(aid, tnum);
                            }
                        }
                    }
                }
            }
            Ok(json!({ "ok": true }))
        }
        "clear_local_history" => {
            let identity = eng.active_identity();
            session::clear_local_history(&eng.store, &identity);
            let now_ms = chrono::Utc::now().timestamp_millis();
            let id_c = identity.clone();
            eng.store.transaction(|s| {
                s["settings"]["historyClearedAt"] = json!(now_ms);
                if !id_c.is_empty() {
                    if let Some(lib) = s.get_mut("library").and_then(|l| l.get_mut(&id_c)) {
                        lib["pendingHistory"] = json!({});
                    }
                }
                Ok(())
            })?;
            Ok(json!({ "ok": true }))
        }
        "user_profile" => {
            let uid = clean_id(params.get("uid").and_then(|v| v.as_str()).unwrap_or(""));
            eng.active_client()?.user_page(&uid)
        }
        "user_tracks" => {
            let uid = clean_id(params.get("uid").and_then(|v| v.as_str()).unwrap_or(""));
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let r = eng.active_client()?.user_tracks(&uid, page, 30)?;
            Ok(Value::Array(extract_track_array(&r, &["items", "tracks"])))
        }
        "user_albums" => {
            let uid = clean_id(params.get("uid").and_then(|v| v.as_str()).unwrap_or(""));
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            let r = eng.active_client()?.user_albums(&uid, page, 30)?;
            Ok(Value::Array(extract_track_array(&r, &["items", "albums"])))
        }
        "user_subscriptions" => {
            let page = num_param(params, "page").unwrap_or(1).max(1) as i32;
            // Public anchor subscriptions: reuse user_page albums or subscriptions list.
            let r = eng.active_client()?.subscriptions(page, 30)?;
            let items = extract_track_array(&r, &["items"]);
            let albums: Vec<Value> = items
                .iter()
                .filter_map(|it| it.get("album").cloned())
                .collect();
            Ok(Value::Array(albums))
        }
        "set_listening_tab_order" => {
            ui_state::set_setting(
                &eng.store,
                "listeningTabOrder",
                params.get("order").cloned().unwrap_or(json!([])),
            )?;
            Ok(json!({ "ok": true }))
        }
        "clear_danmaku_cache" => Ok(json!({ "ok": true })),
        other => Err(AppError::new(
            "unknown_action",
            format!("不支持的接口操作: {}", other),
            true,
        )),
    }
}

use std::path::PathBuf;

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
            let engine = Engine::init(dir).map_err(|e| e.message)?;
            if let Ok(mut slot) = engine.app_handle.lock() {
                *slot = Some(app.handle().clone());
            }
            app.manage(engine);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            report_playback,
            play_queue,
            play_in_album,
            on_track_ended,
            step_queue,
            load_more_queue,
            set_speed,
            set_volume,
            set_effect,
            set_quality,
            set_play_mode,
            sleep_timer,
            set_skip_trim,
            set_danmaku,
            download_tracks,
            download_album,
            pause_downloads,
            resume_downloads,
            remove_downloads,
            clear_finished_downloads,
            set_download_options,
            pick_download_folder,
            reveal_download_folder,
            set_auto_download_album,
            get_auto_download_albums,
            import_cookie,
            verify_sms,
            run_geetest,
            sign_out_account,
            switch_account,
            set_primary_account,
            rename_account,
            remove_account,
            sync_profile,
            query_quota,
            claim_reward_once,
            set_auto_claim,
            resume_rewards,
            quota_diagnostics,
            set_theme_mode,
            set_seed_color,
            set_history_sync,
            set_pause_download_with_playback,
            set_continue_download_after_sleep,
            get_logs,
            clear_logs,
            export_logs,
            export_backup,
            import_backup,
            clear_audio_cache,
            client_api,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|handle, event| {
        if let tauri::RunEvent::ExitRequested { .. } = event {
            let eng = handle.state::<Arc<Engine>>().inner().clone();
            eng.sync_progress_now();
        }
    });
}

#[cfg(test)]
mod backup_tests {
    use super::*;
    use crate::engine::Engine;

    #[test]
    fn engine_import_real_or_sample_backup_end_to_end() {
        let sample = r#"{"app":"YueTing","version":1,"exportedAt":1,"state":{"schemaVersion":1,"activeAccountId":null,"primaryAccountId":null,"settings":{"appearance":{"seedColor":-12409355,"themeMode":"system"},"playback":{"skipTrim":true,"skipMode":"smart","introSeconds":18,"outroSeconds":15,"speed":1,"danmaku":true},"download":{"albumFolder":true,"downloadCover":true,"nameTemplate":"{order:4}-{title}","parallelism":2}},"accounts":{},"downloads":[{"track":{"id":"xmly:1","number":"1","title":"t"},"path":"/storage/emulated/0/old.m4a","state":"DONE"}],"library":{},"officialProgress":{},"queue":{}},"accounts":[{"identity":"x","token":"465957126&token_sample_abc","deviceId":"dev_fixture_1"}]}"#;

        let fixture_text = std::env::var("YUETING_BACKUP_FIXTURE")
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok());
        let text = fixture_text.as_deref().unwrap_or(sample);

        let dir =
            std::env::temp_dir().join(format!("yueting-import-test-{}", uuid::Uuid::new_v4()));
        let eng = Engine::init(dir.clone()).expect("engine init");
        // Seed a PC download before import to verify preservation.
        eng.store.transaction(|s| {
            s["downloads"] = json!([{ "track": { "id": "xmly:999", "number": "999", "title": "pc" }, "path": "C:\\pc.m4a", "state": "PAUSED" }]);
            Ok(())
        }).unwrap();

        let msg = perform_import_text(&eng, text).expect("import succeeds");
        println!(
            "IMPORT RESULT: {} | accounts={} active={}",
            msg,
            eng.ui_state()["accounts"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0),
            eng.ui_state()["activeIdentity"]
        );

        let st = eng.ui_state();
        assert!(
            st["activeIdentity"].as_str().unwrap_or("").len() > 10,
            "active identity set from credentials"
        );
        assert_eq!(st["settings"]["skipTrim"], true);
        assert_eq!(st["downloadOptions"]["nameTemplate"], "{order:4}-{title}");
        assert_eq!(st["downloadOptions"]["downloadCover"], true);
        assert_eq!(
            eng.downloads.tasks().len(),
            0,
            "in-memory download tasks not clobbered by import"
        );
        assert_eq!(
            eng.store.state()["downloads"][0]["path"],
            "C:\\pc.m4a",
            "store PC downloads preserved, phone path not imported"
        );
        // Token must be in DPAPI secret store, never in state.json.
        let raw_state = serde_json::to_string(&eng.store.state()).unwrap();
        assert!(!raw_state.contains("token_sample_abc"));
        assert!(!raw_state.contains("465957126&"));
        assert!(!eng.secrets.all().is_empty());

        eng.store.close();
        drop(eng);
        std::thread::sleep(Duration::from_millis(100));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
