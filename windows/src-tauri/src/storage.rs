use crate::error::AppError;
use fs2::FileExt;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

pub const MAX_STATE_BYTES: u64 = 64 * 1024 * 1024;

const SECRET_KEYS: [&str; 9] = [
    "token",
    "device_id",
    "deviceId",
    "cookie",
    "cookie2",
    "x-tk",
    "headers",
    "password",
    "verificationCode",
];

fn open_directories() -> &'static Mutex<HashSet<String>> {
    static REGISTRY: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashSet::new()))
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn directory_key(dir: &Path) -> String {
    let text = dir.to_string_lossy().replace('/', "\\");
    text.trim_end_matches('\\').to_lowercase()
}

struct StorageInner {
    current: Value,
    serialized: String,
    closed: bool,
    lock_file: Option<File>,
}

/// Single-writer JSON state store matching Android `AppStorage`.
pub struct AppStorage {
    dir: PathBuf,
    state_file: PathBuf,
    inner: Mutex<StorageInner>,
}

impl AppStorage {
    pub fn open(dir: &Path) -> Result<Arc<Self>, AppError> {
        if !dir.is_absolute() {
            return Err(AppError::new("directory", "请选择绝对路径的资料目录", true));
        }
        fs::create_dir_all(dir)
            .map_err(|e| AppError::transient("io", format!("资料目录创建失败: {}", e)))?;
        let canonical = fs::canonicalize(dir)
            .map_err(|e| AppError::transient("io", format!("资料目录不可用: {}", e)))?;
        let key = directory_key(&canonical);
        {
            let mut open = lock_unpoisoned(open_directories());
            if !open.insert(key.clone()) {
                return Err(AppError::new("locked", "数据目录已被另一实例使用", true));
            }
        }

        let result = Self::open_locked(&canonical);
        if result.is_err() {
            lock_unpoisoned(open_directories()).remove(&key);
        }
        result
    }

    fn open_locked(canonical: &Path) -> Result<Arc<Self>, AppError> {
        let lock_path = canonical.join("state.lock");
        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|e| AppError::transient("io", format!("无法打开资料锁: {}", e)))?;
        lock_file
            .try_lock_exclusive()
            .map_err(|_| AppError::new("locked", "数据目录已被另一实例使用", true))?;

        let state_file = canonical.join("state.json");
        let state = if state_file.is_file() {
            Self::read_state(&state_file)?
        } else if canonical.join("state.backup").is_file() {
            return Err(AppError::new(
                "recovery_required",
                "资料提交未完成，请保留资料目录并恢复备份",
                true,
            ));
        } else {
            Self::default_state()
        };

        Self::sweep_session_directories(canonical);
        let serialized = serde_json::to_string(&state)
            .map_err(|e| AppError::transient("json", e.to_string()))?;
        Ok(Arc::new(Self {
            dir: canonical.to_path_buf(),
            state_file,
            inner: Mutex::new(StorageInner {
                current: state,
                serialized,
                closed: false,
                lock_file: Some(lock_file),
            }),
        }))
    }

    pub fn state(&self) -> Value {
        let inner = lock_unpoisoned(&self.inner);
        inner.current.clone()
    }

    pub fn transaction<F>(&self, update: F) -> Result<(), AppError>
    where
        F: FnOnce(&mut Value) -> Result<(), AppError>,
    {
        let mut inner = lock_unpoisoned(&self.inner);
        if inner.closed {
            return Err(AppError::new("closed", "资料目录已关闭", true));
        }
        let mut next = inner.current.clone();
        update(&mut next)?;
        Self::validate(&next)?;
        let serialized = serde_json::to_string(&next)
            .map_err(|e| AppError::new("corrupt", format!("资料无法序列化: {}", e), true))?;
        // A no-op transaction must not fsync the state file again.
        if serialized == inner.serialized {
            return Ok(());
        }
        let bytes = serialized.as_bytes();
        if bytes.len() as u64 > MAX_STATE_BYTES {
            return Err(AppError::new(
                "too_large",
                "资料超过大小限制，未保存更改",
                true,
            ));
        }

        let temporary = self.dir.join(format!("state.{}.tmp", uuid::Uuid::new_v4()));
        let write_result = (|| -> std::io::Result<()> {
            {
                let mut file = File::create(&temporary)?;
                file.write_all(bytes)?;
                file.flush()?;
                file.sync_all()?;
            }
            fs::rename(&temporary, &self.state_file)?;
            Ok(())
        })();

        if let Err(error) = write_result {
            if temporary.exists() {
                let _ = fs::remove_file(&temporary);
            }
            return Err(AppError::new(
                "write_failed",
                format!("资料保存失败，原有资料未被替换 ({})", error),
                false,
            ));
        }
        let _ = fs::remove_file(&temporary);
        inner.current = next;
        inner.serialized = serialized;
        Ok(())
    }

    /// Path to the persisted `state.json` file.
    pub fn path(&self) -> PathBuf {
        self.state_file.clone()
    }

    pub fn directory(&self) -> PathBuf {
        self.dir.clone()
    }

    pub fn close(&self) {
        let mut inner = lock_unpoisoned(&self.inner);
        if inner.closed {
            return;
        }
        inner.closed = true;
        if let Some(file) = inner.lock_file.take() {
            let _ = file.unlock();
            drop(file);
        }
        lock_unpoisoned(open_directories()).remove(&directory_key(&self.dir));
    }

    pub fn default_state() -> Value {
        json!({
            "schemaVersion": 1,
            "activeAccountId": Value::Null,
            "primaryAccountId": Value::Null,
            "settings": {},
            "accounts": {},
            "downloads": [],
            "library": {},
            "officialProgress": {},
            "queue": {},
        })
    }

    pub fn validate(value: &Value) -> Result<(), AppError> {
        let Some(obj) = value.as_object() else {
            return Err(invalid_state_error());
        };
        let schema_ok = obj.get("schemaVersion").and_then(Value::as_i64) == Some(1);
        let settings_ok = obj.get("settings").map_or(false, Value::is_object);
        let accounts_ok = obj.get("accounts").map_or(false, Value::is_object);
        let downloads_ok = obj.get("downloads").map_or(false, Value::is_array);
        let library_ok = obj.get("library").map_or(false, Value::is_object);
        let queue_ok = obj.get("queue").map_or(false, Value::is_object);
        let history_ok = obj.get("history").map_or(true, Value::is_object);
        let official_progress_ok = obj.get("officialProgress").map_or(true, Value::is_object);
        let active_ok = matches!(
            obj.get("activeAccountId"),
            Some(Value::Null) | Some(Value::String(_))
        );
        let primary_ok = matches!(
            obj.get("primaryAccountId"),
            Some(Value::Null) | Some(Value::String(_))
        );
        if !(schema_ok
            && settings_ok
            && accounts_ok
            && downloads_ok
            && library_ok
            && queue_ok
            && history_ok
            && official_progress_ok
            && active_ok
            && primary_ok)
        {
            return Err(invalid_state_error());
        }
        Self::inspect(value)
    }

    fn inspect(node: &Value) -> Result<(), AppError> {
        match node {
            Value::Object(map) => {
                for (key, child) in map {
                    if SECRET_KEYS.contains(&key.as_str()) {
                        return Err(AppError::new(
                            "secret_in_state",
                            "登录秘密不能写入资料文件",
                            true,
                        ));
                    }
                    Self::inspect(child)?;
                }
            }
            Value::Array(items) => {
                for item in items {
                    Self::inspect(item)?;
                }
            }
            Value::Number(n) => {
                if n.as_f64().map_or(false, |v| !v.is_finite()) {
                    return Err(invalid_state_error());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn read_state(file: &Path) -> Result<Value, AppError> {
        let meta = fs::metadata(file).map_err(|_| corrupt_state_error())?;
        if meta.len() > MAX_STATE_BYTES {
            return Err(corrupt_state_error());
        }
        let bytes = fs::read(file).map_err(|_| corrupt_state_error())?;
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| corrupt_state_error())?;
        Self::validate(&value).map_err(|_| corrupt_state_error())?;
        Ok(value)
    }

    fn sweep_session_directories(directory: &Path) {
        for name in ["captcha", "playback-cache"] {
            let target = directory.join(name);
            if target.is_dir() {
                let _ = fs::remove_dir_all(&target);
            } else if target.exists() {
                let _ = fs::remove_file(&target);
            }
        }
    }
}

impl std::fmt::Debug for AppStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppStorage")
            .field("dir", &self.dir)
            .finish()
    }
}

impl Drop for AppStorage {
    fn drop(&mut self) {
        self.close();
    }
}

fn invalid_state_error() -> AppError {
    AppError::new("corrupt", "资料格式无效，未保存更改", true)
}

fn corrupt_state_error() -> AppError {
    AppError::new(
        "corrupt",
        "资料文件损坏，请恢复备份或选择其他资料目录",
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "yueting-storage-{}-{}-{}",
                tag,
                std::process::id(),
                nanos
            ));
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn persists_transactions_and_releases_lock_on_close() {
        let root = TempDir::new("persist");
        let storage = AppStorage::open(&root.0).unwrap();
        let second = AppStorage::open(&root.0).unwrap_err();
        assert_eq!(second.code, "locked");
        storage
            .transaction(|state| {
                state["activeAccountId"] = Value::String("account-1".into());
                Ok(())
            })
            .unwrap();
        assert_eq!(storage.state()["activeAccountId"], "account-1");
        storage.close();
        let reopened = AppStorage::open(&root.0).unwrap();
        assert_eq!(reopened.state()["activeAccountId"], "account-1");
    }

    #[test]
    fn rejects_secrets_and_corrupt_state() {
        let root = TempDir::new("secret");
        let storage = AppStorage::open(&root.0).unwrap();
        let err = storage
            .transaction(|state| {
                state["accounts"]["a"] = json!({ "token": "1&abc" });
                Ok(())
            })
            .unwrap_err();
        assert_eq!(err.code, "secret_in_state");
        assert!(storage.state()["accounts"]["a"].is_null());
        storage.close();

        fs::write(root.0.join("state.json"), "{ not json").unwrap();
        assert_eq!(AppStorage::open(&root.0).unwrap_err().code, "corrupt");
    }
}
