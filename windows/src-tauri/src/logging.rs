use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static INNER: OnceLock<Mutex<Logger>> = OnceLock::new();

struct Logger {
    lines: VecDeque<String>,
    dir: Option<PathBuf>,
    file_bytes: u64,
}

fn inner() -> &'static Mutex<Logger> {
    INNER.get_or_init(|| {
        Mutex::new(Logger {
            lines: VecDeque::new(),
            dir: None,
            file_bytes: 0,
        })
    })
}

pub fn init(dir: PathBuf) {
    let _ = fs::create_dir_all(&dir);
    if let Ok(mut guard) = inner().lock() {
        guard.dir = Some(dir);
    }
    info("app", "YueTing Windows process started");
}

pub fn log(level: &str, tag: &str, msg: &str) {
    let now = chrono::Local::now()
        .format("%m-%d %H:%M:%S%.3f")
        .to_string();
    let clean = msg.replace(['\r', '\n'], " ");
    let line = format!("{} {} [{}] {}", now, level, tag, clean);
    if let Ok(mut g) = inner().lock() {
        g.lines.push_back(line.clone());
        while g.lines.len() > 2000 {
            g.lines.pop_front();
        }
        if let Some(dir) = g.dir.clone() {
            let path = dir.join("yueting.log");
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
                let _ = writeln!(f, "{}", line);
            }
            if let Ok(meta) = fs::metadata(&path) {
                g.file_bytes = meta.len();
                if g.file_bytes > 4 * 1024 * 1024 {
                    let rotated = dir.join("yueting.log.old");
                    let _ = fs::rename(&path, &rotated);
                    g.file_bytes = 0;
                }
            }
        }
    }
}

pub fn info(tag: &str, msg: &str) {
    log("I", tag, msg);
}
pub fn warn(tag: &str, msg: &str) {
    log("W", tag, msg);
}
pub fn error(tag: &str, msg: &str) {
    log("E", tag, msg);
}
pub fn debug(tag: &str, msg: &str) {
    log("D", tag, msg);
}

pub fn snapshot() -> Vec<String> {
    inner()
        .lock()
        .map(|g| g.lines.iter().cloned().collect())
        .unwrap_or_default()
}

pub fn clear() {
    if let Ok(mut g) = inner().lock() {
        g.lines.clear();
    }
}

pub fn export_text() -> String {
    inner()
        .lock()
        .map(|g| g.lines.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}
