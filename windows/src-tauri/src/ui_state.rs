use crate::download_options::DownloadOptions;
use crate::ledger::UsageLedger;
use crate::model::Track;
use crate::session;
use crate::storage::AppStorage;
use serde_json::{json, Value};
use std::sync::Arc;

pub const DEFAULT_LISTENING_TAB_ORDER: [&str; 5] = [
    "history",
    "favorites",
    "updates",
    "subscriptions",
    "bookmarks",
];

pub fn default_settings() -> Value {
    json!({
        "themeMode": "system",
        "seedColor": 0x0a84ff,
        "quality": "auto",
        "speed": 1.0,
        "volume": 1.0,
        "effect": "off",
        "effectStrength": 50,
        "skipTrim": false,
        "skipMode": "smart",
        "introSeconds": 15,
        "outroSeconds": 15,
        "danmaku": true,
        "playMode": "list",
        "autoClaim": true,
        "pauseDownloadWithPlayback": false,
        "continueDownloadAfterSleep": true,
        "historySync": true,
        "listeningTabOrder": DEFAULT_LISTENING_TAB_ORDER,
    })
}

fn normalize_seed_color(v: Option<&Value>) -> i64 {
    let raw = v.and_then(|x| x.as_i64()).unwrap_or(-12409355);
    // Android seedColor is signed ARGB Int (-16777216 & 0xff); mask to RGB positive int.
    let rgb = raw & 0xffffff;
    rgb
}

pub fn settings_json(store: &Arc<AppStorage>) -> Value {
    let defaults = default_settings();
    let stored = store
        .state()
        .get("settings")
        .and_then(|s| s.get("appSettings"))
        .and_then(|s| s.as_object())
        .cloned();
    let mut out = defaults.clone();
    if let Some(obj) = stored {
        for (k, v) in obj {
            if defaults.get(&k).is_some() || k == "themeMode" {
                out[&k] = v;
            }
        }
    }
    let mut settings = out;
    settings["seedColor"] = json!(normalize_seed_color(settings.get("seedColor")));
    let order = settings
        .get("listeningTabOrder")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .filter(|s| DEFAULT_LISTENING_TAB_ORDER.contains(s))
                .map(|s| Value::String(s.to_string()))
                .collect::<Vec<_>>()
        })
        .filter(|v: &Vec<Value>| !v.is_empty());
    if let Some(o) = order {
        let mut full = o;
        for key in DEFAULT_LISTENING_TAB_ORDER {
            let kv = Value::String(key.to_string());
            if !full.contains(&kv) {
                full.push(kv);
            }
        }
        settings["listeningTabOrder"] = Value::Array(full);
    }
    settings
}

pub fn set_setting(
    store: &Arc<AppStorage>,
    key: &str,
    value: Value,
) -> Result<(), crate::error::AppError> {
    let k = key.to_string();
    store.transaction(|s| {
        if !s.get("settings").map(|v| v.is_object()).unwrap_or(false) {
            s["settings"] = json!({});
        }
        if !s["settings"]
            .get("appSettings")
            .map(|v| v.is_object())
            .unwrap_or(false)
        {
            s["settings"]["appSettings"] = json!({});
        }
        s["settings"]["appSettings"][&k] = value.clone();
        Ok(())
    })
}

pub fn load_download_options(
    store: &Arc<AppStorage>,
    default_dir: &std::path::Path,
) -> DownloadOptions {
    let st = store.state();
    let node = st
        .get("settings")
        .and_then(|s| s.get("download"))
        .cloned()
        .unwrap_or(Value::Null);
    let mut opts: DownloadOptions = if node.is_null() {
        DownloadOptions::default()
    } else {
        serde_json::from_value(node).unwrap_or_default()
    };
    opts.name_template = crate::download_options::from_stored_template(Some(&opts.name_template));
    let _ = default_dir;
    opts
}

pub fn save_download_options(
    store: &Arc<AppStorage>,
    opts: &DownloadOptions,
) -> Result<(), crate::error::AppError> {
    let mut val = serde_json::to_value(opts)
        .map_err(|e| crate::error::AppError::new("json", e.to_string(), false))?;
    val["nameTemplate"] = Value::String(crate::download_options::from_stored_template(
        val.get("nameTemplate").and_then(|v| v.as_str()),
    ));
    store.transaction(|s| {
        if !s.get("settings").map(|v| v.is_object()).unwrap_or(false) {
            s["settings"] = json!({});
        }
        s["settings"]["download"] = val.clone();
        Ok(())
    })
}

pub fn download_options_json(store: &Arc<AppStorage>, default_dir: &std::path::Path) -> Value {
    let opts = load_download_options(store, default_dir);
    let mut val = serde_json::to_value(&opts).unwrap_or_else(|_| json!({}));
    val["defaultDir"] = Value::String(default_dir.to_string_lossy().to_string());
    val
}

pub fn accounts_json(store: &Arc<AppStorage>, ledger: &Arc<UsageLedger>) -> Vec<Value> {
    let st = store.state();
    let active = st
        .get("activeAccountId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let primary = st
        .get("primaryAccountId")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let auto_claim_global = settings_json(store)
        .get("autoClaim")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let mut list = Vec::new();
    if let Some(obj) = st.get("accounts").and_then(|v| v.as_object()) {
        for (identity, node) in obj {
            let summary = ledger.summary(identity);
            let quota_remaining = node
                .get("quota")
                .and_then(|q| q.get("remainingSeconds"))
                .and_then(|v| v.as_i64());
            list.push(json!({
                "identity": identity,
                "uid": node.get("uid").and_then(|v| v.as_str()).unwrap_or(""),
                "nickname": node.get("nickname").and_then(|v| v.as_str()).unwrap_or("喜马拉雅用户"),
                "avatar": node.get("avatarUrl").or_else(|| node.get("avatar")).and_then(|v| v.as_str()),
                "isActive": active.as_deref() == Some(identity.as_str()),
                "isPrimary": primary.as_deref() == Some(identity.as_str()),
                "remainingSeconds": quota_remaining,
                "debtSeconds": summary.get("debtSeconds").and_then(|v| v.as_f64()).unwrap_or(0.0),
                "pending": summary.get("pending").and_then(|v| v.as_bool()).unwrap_or(false),
                "uncertain": summary.get("uncertain").and_then(|v| v.as_bool()).unwrap_or(false),
                "autoClaim": node.get("autoClaim").and_then(|v| v.as_bool()).unwrap_or(auto_claim_global),
            }));
        }
    }
    list
}

pub fn history_tracks_json(store: &Arc<AppStorage>, identity: &str) -> Vec<Track> {
    session::local_history(store, identity)
        .into_iter()
        .map(|(t, _)| t)
        .collect()
}

pub fn active_quota(store: &Arc<AppStorage>, identity: &str) -> (Option<i64>, bool) {
    if identity.is_empty() {
        return (None, false);
    }
    let st = store.state();
    let q = st
        .get("accounts")
        .and_then(|a| a.get(identity))
        .and_then(|a| a.get("quota"));
    let rem = q
        .and_then(|q| q.get("remainingSeconds"))
        .and_then(|v| v.as_i64());
    let nd = q
        .and_then(|q| q.get("newDevice"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    (rem, nd)
}
