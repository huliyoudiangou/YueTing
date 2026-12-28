use crate::error::AppError;
use crate::model::Credentials;
use serde_json::{json, Value};

/// Compatible with Android BackupManager.kt: `{ app: "YueTing"|"XMPro", version, exportedAt, state, accounts? }`
/// and raw `state.json` payloads.

pub struct ParsedBackup {
    pub state: Value,
    pub credentials: Vec<Credentials>,
}

pub fn parse_backup_text(text: &str) -> Result<ParsedBackup, AppError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| AppError::new("corrupt", "备份文件不是有效的 JSON", true))?;
    let obj = value
        .as_object()
        .ok_or_else(|| AppError::new("corrupt", "备份文件格式不正确", true))?;

    let (state, creds_arr) = if let Some(inner) = obj.get("state") {
        if let Some(app) = obj.get("app").and_then(|v| v.as_str()) {
            if app != "YueTing" && app != "XMPro" {
                return Err(AppError::new("corrupt", "不是 YueTing 的备份文件", true));
            }
        }
        (
            inner.clone(),
            obj.get("accounts")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default(),
        )
    } else if obj.get("schemaVersion").is_some() {
        (value.clone(), Vec::new())
    } else {
        return Err(AppError::new("corrupt", "不是 YueTing 的备份文件", true));
    };

    let sobj = state
        .as_object()
        .ok_or_else(|| AppError::new("corrupt", "备份缺少资料数据", true))?;
    if sobj.get("schemaVersion").and_then(|v| v.as_i64()) != Some(1) {
        return Err(AppError::new("corrupt", "备份版本不受支持", true));
    }

    let mut credentials = Vec::new();
    for item in creds_arr {
        let token = item.get("token").and_then(|v| v.as_str()).unwrap_or("");
        let device = item
            .get("deviceId")
            .or_else(|| item.get("device_id"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if token.is_empty() || device.is_empty() {
            continue;
        }
        if let Ok(creds) = Credentials::new(token, device) {
            if !credentials
                .iter()
                .any(|c: &Credentials| c.identity() == creds.identity())
            {
                credentials.push(creds);
            }
        }
    }

    Ok(ParsedBackup { state, credentials })
}

/// Adapts a restored state tree for Windows:
/// - keeps this PC's active download tasks (Android file paths are meaningless here);
/// - maps Android's nested `settings.appearance` / `settings.playback` into `appSettings`;
/// - drops Android-only SAF tree reference while keeping cover/ABS/naming flags;
/// - chooses an activeAccountId that has (or will have) credentials on this machine.
pub fn adapt_state_for_windows(
    mut state: Value,
    current_store_state: &Value,
    current_app_settings: &Value,
    available_identities: &[String],
) -> Value {
    // Preserve PC download queue so in-memory DownloadManager stays consistent.
    let pc_downloads = current_store_state
        .get("downloads")
        .cloned()
        .unwrap_or_else(|| json!([]));
    state["downloads"] = if pc_downloads.is_array() {
        pc_downloads
    } else {
        json!([])
    };

    if !state
        .get("settings")
        .map(|v| v.is_object())
        .unwrap_or(false)
    {
        state["settings"] = json!({});
    }
    if !state
        .get("accounts")
        .map(|v| v.is_object())
        .unwrap_or(false)
    {
        state["accounts"] = json!({});
    }
    if !state.get("library").map(|v| v.is_object()).unwrap_or(false) {
        state["library"] = json!({});
    }
    if !state.get("queue").map(|v| v.is_object()).unwrap_or(false) {
        state["queue"] = json!({});
    }
    if !state
        .get("officialProgress")
        .map(|v| v.is_object())
        .unwrap_or(false)
    {
        state["officialProgress"] = json!({});
    }

    let mut app_settings = current_app_settings
        .as_object()
        .cloned()
        .unwrap_or_default();
    let s = state["settings"].clone();

    if let Some(app) = s.get("appearance").and_then(|v| v.as_object()) {
        if let Some(seed) = app.get("seedColor").and_then(|v| v.as_i64()) {
            app_settings.insert("seedColor".into(), json!(seed & 0xffffff));
        }
        if let Some(tm) = app.get("themeMode").and_then(|v| v.as_str()) {
            app_settings.insert("themeMode".into(), Value::String(tm.to_string()));
        }
    }
    if let Some(pb) = s.get("playback").and_then(|v| v.as_object()) {
        for (src, dst) in [
            ("skipTrim", "skipTrim"),
            ("skipMode", "skipMode"),
            ("introSeconds", "introSeconds"),
            ("outroSeconds", "outroSeconds"),
            ("speed", "speed"),
            ("danmaku", "danmaku"),
            ("quality", "quality"),
            ("effect", "effect"),
            ("effectStrength", "effectStrength"),
            ("playVolume", "volume"),
            ("volume", "volume"),
            ("playMode", "playMode"),
        ] {
            if let Some(val) = pb.get(src) {
                app_settings.insert(dst.to_string(), val.clone());
            }
        }
    }
    if let Some(so) = s.as_object() {
        for (src, dst) in [
            ("quality", "quality"),
            ("pauseDownloadWithPlayback", "pauseDownloadWithPlayback"),
            ("continueDownloadAfterSleep", "continueDownloadAfterSleep"),
            ("syncHistory", "historySync"),
            ("historySync", "historySync"),
            ("autoClaim", "autoClaim"),
            ("listeningTabOrder", "listeningTabOrder"),
            ("effect", "effect"),
            ("effectStrength", "effectStrength"),
        ] {
            if let Some(val) = so.get(src) {
                app_settings.insert(dst.to_string(), val.clone());
            }
        }
    }

    // Also align legacy settings used elsewhere on Android (`settings.playback` speed/quality etc.)
    state["settings"]["appSettings"] = Value::Object(app_settings);

    // Drop Android-only SAF uri key from download settings cleanly (harmless if left, remove for clarity).
    if state["settings"].get("download").is_some() {
        if let Some(dobj) = state["settings"]["download"].as_object_mut() {
            dobj.remove("safTree");
            dobj.remove("folder");
        }
    }

    // Pick an activeAccountId for which credentials actually exist after import.
    let cur_active = state
        .get("activeAccountId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let chosen_active = match cur_active {
        Some(a) if available_identities.contains(&a) => Some(a),
        _ => available_identities.first().cloned(),
    };
    state["activeAccountId"] = match chosen_active {
        Some(v) => Value::String(v),
        None => Value::Null,
    };
    if !state
        .get("primaryAccountId")
        .map(|v| v.is_string() || v.is_null())
        .unwrap_or(false)
    {
        state["primaryAccountId"] = state.get("activeAccountId").cloned().unwrap_or(Value::Null);
    }

    state
}

pub fn build_backup_envelope(store_state: &Value, credentials: &[Credentials]) -> Value {
    let accounts: Vec<Value> = credentials
        .iter()
        .map(|c| {
            json!({
                "identity": c.identity(),
                "token": c.token,
                "deviceId": c.device_id,
            })
        })
        .collect();
    json!({
        "app": "YueTing",
        "version": 1,
        "exportedAt": chrono::Utc::now().timestamp_millis(),
        "state": store_state,
        "accounts": accounts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::AppStorage;
    use std::sync::Arc;

    fn sample_android_envelope() -> String {
        json!({
            "app": "YueTing",
            "version": 1,
            "exportedAt": 1798186096550_i64,
            "state": {
                "schemaVersion": 1,
                "activeAccountId": "abc123identity",
                "primaryAccountId": "abc123identity",
                "settings": {
                    "appearance": { "seedColor": -12409355, "themeMode": "dark" },
                    "playback": { "skipTrim": true, "skipMode": "smart", "introSeconds": 20, "outroSeconds": 15, "speed": 1.25, "danmaku": false },
                    "homeChannels": { "order": [2, 4], "hidden": [] },
                    "download": { "albumFolder": true, "downloadCover": true, "absMetadata": true, "nameTemplate": "{order:4}-{title}", "parallelism": 2, "format": "original", "mp3Bitrate": 96, "embedTags": true, "embedCover": true, "safTree": "content://android" }
                },
                "accounts": { "abc123identity": { "uid": "465957126", "nickname": "test_user" } },
                "downloads": [],
                "library": {},
                "officialProgress": {},
                "queue": {}
            },
            "accounts": [
                { "identity": "abc123identity", "token": "465957126&tok_example123", "deviceId": "dev123" }
            ]
        }).to_string()
    }

    #[test]
    fn parses_android_envelope_and_maps_settings_without_leaking_secrets() {
        let parsed = parse_backup_text(&sample_android_envelope()).expect("parse envelope");
        assert_eq!(parsed.credentials.len(), 1);
        let cred_identity = parsed.credentials[0].identity();

        let current_store = json!({ "downloads": [{ "track": { "number": "1" }, "path": "C:\\keep.m4a", "state": "DONE" }] });
        let cur_app = crate::ui_state::default_settings();
        let avail = vec![cred_identity.clone()];
        let mut adapted = adapt_state_for_windows(parsed.state, &current_store, &cur_app, &avail);
        adapted["activeAccountId"] = Value::String(cred_identity.clone());

        // State must pass AppStorage validation (schema + secret-key ban).
        AppStorage::validate(&adapted).expect("adapted state valid");
        let serialized = adapted.to_string();
        assert!(
            !serialized.contains("tok_example123"),
            "token must never enter state.json"
        );

        assert_eq!(
            adapted["downloads"][0]["path"], "C:\\keep.m4a",
            "PC downloads preserved"
        );
        assert_eq!(adapted["settings"]["appSettings"]["themeMode"], "dark");
        assert_eq!(adapted["settings"]["appSettings"]["introSeconds"], 20);
        assert_eq!(adapted["settings"]["appSettings"]["speed"], 1.25);
        assert_eq!(adapted["settings"]["appSettings"]["danmaku"], false);
        assert_eq!(adapted["settings"]["download"]["downloadCover"], true);
        assert!(adapted["settings"]["download"].get("safTree").is_none());
    }

    #[test]
    fn rejects_non_backup_and_supports_roundtrip_envelope() {
        assert!(parse_backup_text("{\"hello\":1}").is_err());
        assert!(parse_backup_text("not json").is_err());

        let creds = Credentials::new("465957126&tok_roundtrip", "devXYZ").unwrap();
        let st = crate::storage::AppStorage::default_state();
        let env = build_backup_envelope(&st, &[creds.clone()]);
        let text = serde_json::to_string(&env).unwrap();
        let parsed = parse_backup_text(&text).expect("roundtrip parse");
        assert_eq!(parsed.credentials.len(), 1);
        assert_eq!(parsed.credentials[0].token, creds.token);
        let adapted = adapt_state_for_windows(
            parsed.state,
            &st,
            &crate::ui_state::default_settings(),
            &[creds.identity()],
        );
        assert!(AppStorage::validate(&adapted).is_ok());
        let _unused: Arc<()> = Arc::new(());
    }

    #[test]
    fn real_fixture_env_hook_if_provided() {
        if let Ok(path) = std::env::var("YUETING_BACKUP_FIXTURE") {
            let text = std::fs::read_to_string(&path).expect("read fixture");
            let parsed = parse_backup_text(&text).expect("real fixture parses");
            assert!(
                !parsed.credentials.is_empty(),
                "real fixture should carry accounts"
            );
            let st = crate::storage::AppStorage::default_state();
            let ids: Vec<String> = parsed.credentials.iter().map(|c| c.identity()).collect();
            let adapted = adapt_state_for_windows(
                parsed.state,
                &st,
                &crate::ui_state::default_settings(),
                &ids,
            );
            AppStorage::validate(&adapted)
                .expect("real fixture adapted state passes AppStorage validate");
            println!(
                "REAL FIXTURE OK: {} credentials, active={:?}",
                ids.len(),
                adapted.get("activeAccountId")
            );
        }
    }
}
