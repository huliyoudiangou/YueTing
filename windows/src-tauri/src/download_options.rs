use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

use crate::model::Track;

pub const DEFAULT_TEMPLATE: &str = "{order:4}-{title}";
const LEGACY_TEMPLATE: &str = "{number}";

pub const FORMAT_ORIGINAL: &str = "original";
pub const FORMAT_MP3: &str = "mp3";
pub const MP3_BITRATES: [i32; 5] = [32, 64, 96, 128, 192];
pub const MAX_PARALLEL: usize = 3;

const MAX_NAME: usize = 120;
const MAX_FOLDER: usize = 60;

fn token_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\{(number|order|episode|title|album|artist)(?::(\d{1,3}))?\}").unwrap()
    })
}

fn illegal_char_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"[\\/:*?"<>|\p{Cntrl}]"#).unwrap())
}

fn default_name_template() -> String {
    DEFAULT_TEMPLATE.to_string()
}

fn default_parallelism() -> usize {
    2
}

fn de_parallelism<'de, D>(deserializer: D) -> Result<usize, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(usize::deserialize(deserializer)?.clamp(1, MAX_PARALLEL))
}

/// User-tunable shape of the download queue.
///
/// Unlike Android, there is no SAF tree on Windows: `folder_path` is an ordinary
/// Windows directory picked in the native folder dialog. Empty means the app's
/// default download directory. Audio files and sidecars are written there once.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadOptions {
    pub album_folder: bool,
    pub name_template: String,
    #[serde(default = "default_parallelism", deserialize_with = "de_parallelism")]
    pub parallelism: usize,
    pub format: String,
    pub mp3_bitrate: i32,
    pub embed_tags: bool,
    pub embed_cover: bool,
    pub download_cover: bool,
    pub abs_metadata: bool,
    pub folder_path: String,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            album_folder: true,
            name_template: default_name_template(),
            parallelism: 2,
            format: FORMAT_ORIGINAL.to_string(),
            mp3_bitrate: 96,
            embed_tags: true,
            embed_cover: true,
            download_cover: false,
            abs_metadata: false,
            folder_path: String::new(),
        }
    }
}

impl DownloadOptions {
    /// Parallel transfers always stay within 1..=3 even when constructed in code.
    pub fn effective_parallelism(&self) -> usize {
        self.parallelism.clamp(1, MAX_PARALLEL)
    }
}

/// Answers with the reason a template is unusable, or an empty string.
///
/// Colons inside known tokens (`{order:4}`) are padding syntax, not path
/// separators, so tokens are stripped before checking literal characters.
pub fn validate_template(value: &str) -> String {
    let literal = token_regex().replace_all(value, "");
    if value.trim().is_empty() {
        return "文件名格式不能为空".to_string();
    }
    if literal.chars().any(|c| {
        matches!(
            c,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t'
        )
    }) {
        return "文件名格式不能包含路径或非法字符".to_string();
    }
    if token_regex().find(value).is_none() {
        return "文件名格式需包含变量，例如 {order:4} 或 {title}".to_string();
    }
    if value.chars().count() > MAX_NAME {
        return "文件名格式过长".to_string();
    }
    String::new()
}

/// Stored value of `name_template`, upgraded when it is still the old default.
pub fn from_stored_template(value: Option<&str>) -> String {
    match value {
        Some(stored) if !stored.trim().is_empty() => {
            if stored == LEGACY_TEMPLATE {
                DEFAULT_TEMPLATE.to_string()
            } else {
                stored.to_string()
            }
        }
        _ => DEFAULT_TEMPLATE.to_string(),
    }
}

fn sanitize(value: &str, limit: usize) -> String {
    let replaced = illegal_char_regex().replace_all(value, "_");
    let trimmed = replaced.trim();
    let dots_trimmed = trimmed.trim_matches('.');
    dots_trimmed.chars().take(limit).collect()
}

fn pad_value(value: &str, width: usize) -> String {
    let len = value.chars().count();
    if len >= width {
        value.to_string()
    } else {
        format!("{}{}", "0".repeat(width - len), value)
    }
}

/// Renders `template` for `track`, always safe to use as one file name.
pub fn render(track: &Track, template: &str) -> String {
    let base = if template.trim().is_empty() {
        DEFAULT_TEMPLATE
    } else {
        template
    };
    let rendered = token_regex().replace_all(base, |caps: &regex::Captures<'_>| {
        let value = match &caps[1] {
            "number" => track.number.clone(),
            "order" => track
                .order_no
                .or(track.episode)
                .map(|v| v.to_string())
                .unwrap_or_else(|| track.number.clone()),
            "episode" => track
                .episode
                .or(track.order_no)
                .map(|v| v.to_string())
                .unwrap_or_else(|| track.number.clone()),
            "title" => track.title.clone(),
            "album" => track.album.clone(),
            "artist" => track.artist.clone(),
            _ => caps[0].to_string(),
        };
        let width = caps
            .get(2)
            .and_then(|m| m.as_str().parse::<usize>().ok())
            .unwrap_or(0);
        // Padding only makes sense for numeric tokens.
        if (1..=12).contains(&width) && value.chars().all(|c| c.is_ascii_digit()) {
            pad_value(&value, width)
        } else {
            value
        }
    });
    let cleaned = sanitize(&rendered, MAX_NAME);
    if cleaned.is_empty() {
        track.number.clone()
    } else {
        cleaned
    }
}

/// Album folder name, or None when the track has neither album title nor album key.
pub fn folder_name(track: &Track) -> Option<String> {
    let name = sanitize(&track.album, MAX_FOLDER);
    if !name.is_empty() {
        return Some(name);
    }
    if !track.album_id.is_empty() {
        return Some(format!("album-{}", track.album_id));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            id: "xmly:123".to_string(),
            number: "123".to_string(),
            title: "第67集 惺惺相惜".to_string(),
            artist: "主播".to_string(),
            album: "专辑名".to_string(),
            album_id: "456".to_string(),
            order_no: Some(67),
            episode: Some(66),
            ..Default::default()
        }
    }

    #[test]
    fn default_template_validates() {
        assert_eq!(validate_template(DEFAULT_TEMPLATE), "");
        assert_eq!(validate_template("{title}"), "");
        assert_eq!(validate_template("{number} - {title}"), "");
    }

    #[test]
    fn invalid_templates_have_chinese_reasons() {
        assert_eq!(validate_template("   "), "文件名格式不能为空");
        assert_eq!(
            validate_template("{title}/{number}"),
            "文件名格式不能包含路径或非法字符"
        );
        assert_eq!(
            validate_template("a:b{title}"),
            "文件名格式不能包含路径或非法字符"
        );
        assert_eq!(
            validate_template("第{n}集"),
            "文件名格式需包含变量，例如 {order:4} 或 {title}"
        );
        assert_eq!(
            validate_template("固定名字"),
            "文件名格式需包含变量，例如 {order:4} 或 {title}"
        );
        let long = format!("{}{{title}}", "长".repeat(130));
        assert_eq!(validate_template(&long), "文件名格式过长");
    }

    #[test]
    fn stored_template_upgrades_legacy() {
        assert_eq!(from_stored_template(None), DEFAULT_TEMPLATE);
        assert_eq!(from_stored_template(Some("")), DEFAULT_TEMPLATE);
        assert_eq!(from_stored_template(Some("{number}")), DEFAULT_TEMPLATE);
        assert_eq!(from_stored_template(Some("{title}")), "{title}");
    }

    #[test]
    fn renders_padded_order_and_fallbacks() {
        assert_eq!(render(&track(), DEFAULT_TEMPLATE), "0067-第67集 惺惺相惜");
        let mut t = track();
        t.order_no = None;
        assert_eq!(render(&t, "{order:4}"), "0066");
        assert_eq!(render(&t, "{episode:4}"), "0066");
        t.episode = None;
        assert_eq!(render(&t, "{order:4}"), "0123");
        assert_eq!(render(&t, "{episode:4}"), "0123");
        assert_eq!(render(&t, "{episode}"), "123");
        assert_eq!(render(&t, "{title:4}"), "第67集 惺惺相惜");
    }

    #[test]
    fn sanitize_cleans_illegal_chars_and_fallback_number() {
        let mut t = track();
        t.title = "  ..abc/def:*?\"<>|\n..  ".to_string();
        let out = render(&t, "{title}");
        assert!(!out.contains('/'));
        assert!(!out.contains('\\'));
        assert!(!out.contains(':'));
        assert!(!out.contains('\n'));
        assert!(!out.starts_with('.'));
        assert!(!out.ends_with('.'));
        let mut only_dots = track();
        only_dots.title = "...".to_string();
        assert_eq!(render(&only_dots, "{title}"), only_dots.number);
        let long_title = "字".repeat(200);
        t.title = long_title;
        assert_eq!(render(&t, "{title}").chars().count(), 120);
    }

    #[test]
    fn folder_name_rules() {
        assert_eq!(folder_name(&track()).as_deref(), Some("专辑名"));
        let mut t = track();
        t.album = "...".to_string();
        assert_eq!(folder_name(&t).as_deref(), Some("album-456"));
        t.album_id = String::new();
        assert_eq!(folder_name(&t), None);
        t.album = "长".repeat(100);
        assert_eq!(folder_name(&t).unwrap().chars().count(), 60);
    }

    #[test]
    fn options_defaults_and_clamp() {
        let opts = DownloadOptions::default();
        assert!(opts.album_folder);
        assert_eq!(opts.name_template, DEFAULT_TEMPLATE);
        assert_eq!(opts.parallelism, 2);
        assert_eq!(opts.format, "original");
        assert_eq!(opts.mp3_bitrate, 96);
        assert!(opts.embed_tags && opts.embed_cover);
        assert!(!opts.download_cover && !opts.abs_metadata);
        assert_eq!(opts.folder_path, "");
        let parsed: DownloadOptions = serde_json::from_str(r#"{"parallelism":99}"#).unwrap();
        assert_eq!(parsed.parallelism, 3);
        assert_eq!(parsed.name_template, DEFAULT_TEMPLATE);
        let low: DownloadOptions = serde_json::from_str(r#"{"parallelism":0}"#).unwrap();
        assert_eq!(low.parallelism, 1);
    }
}
