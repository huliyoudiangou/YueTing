use crate::error::AppError;
use crate::model::Credentials;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Windows DPAPI-protected per-account credentials store.
///
/// Mirrors Android's EncryptedSharedPreferences role: login tokens never touch
/// `state.json`. File contents are DPAPI-encrypted for the current Windows user.
pub struct SecretStore {
    file: PathBuf,
    inner: Mutex<BTreeMap<String, Credentials>>, // key = identity
}

impl SecretStore {
    pub fn open(dir: &std::path::Path) -> Result<Arc<Self>, AppError> {
        std::fs::create_dir_all(dir)?;
        let file = dir.join("secrets.dat");
        let mut map = BTreeMap::new();
        if file.is_file() {
            if let Ok(blob) = std::fs::read(&file) {
                if let Some(plain) = unprotect(&blob) {
                    if let Ok(saved) =
                        serde_json::from_slice::<BTreeMap<String, Credentials>>(&plain)
                    {
                        map = saved;
                    }
                }
            }
        }
        Ok(Arc::new(Self {
            file,
            inner: Mutex::new(map),
        }))
    }

    pub fn put(&self, creds: &Credentials) -> Result<(), AppError> {
        let mut g = self
            .inner
            .lock()
            .map_err(|_| AppError::new("lock", "凭据存储锁异常", false))?;
        g.insert(creds.identity(), creds.clone());
        self.flush_locked(&g)
    }

    pub fn remove(&self, identity: &str) -> Result<(), AppError> {
        let mut g = self
            .inner
            .lock()
            .map_err(|_| AppError::new("lock", "凭据存储锁异常", false))?;
        g.remove(identity);
        self.flush_locked(&g)
    }

    pub fn get(&self, identity: &str) -> Option<Credentials> {
        self.inner.lock().ok()?.get(identity).cloned()
    }

    pub fn all(&self) -> Vec<Credentials> {
        self.inner
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn clear_all(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.clear();
            let _ = self.flush_locked(&g);
        }
    }

    fn flush_locked(&self, map: &BTreeMap<String, Credentials>) -> Result<(), AppError> {
        let bytes =
            serde_json::to_vec(map).map_err(|e| AppError::new("json", e.to_string(), false))?;
        let encrypted =
            protect(&bytes).ok_or_else(|| AppError::new("dpapi", "凭据加密失败", true))?;
        let tmp = self.file.with_extension("dat.tmp");
        std::fs::write(&tmp, encrypted)?;
        std::fs::rename(&tmp, &self.file)?;
        Ok(())
    }
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&input, None, None, None, None, 0, &mut output).is_ok() {
            let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
                output.pbData as *mut _,
            ));
            Some(out)
        } else {
            None
        }
    }
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        if CryptUnprotectData(&input, None, None, None, None, 0, &mut output).is_ok() {
            let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
                output.pbData as *mut _,
            ));
            Some(out)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn protect(data: &[u8]) -> Option<Vec<u8>> {
    Some(data.to_vec())
}
#[cfg(not(windows))]
fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    Some(data.to_vec())
}
