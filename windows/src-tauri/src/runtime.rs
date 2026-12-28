use crate::model::Track;
use serde_json::{json, Value};

#[derive(Default, Clone)]
pub struct PlaybackCore {
    pub playing: Option<Track>,
    pub queue: Vec<Track>,
    pub queue_index: usize,
    pub queue_all_total: usize,
    pub queue_loaded_range: Option<(usize, usize)>,
    pub resume_position_ms: i64,
    pub speed: f64,
    pub volume: f64,
    pub is_playing: bool,
    pub is_buffering: bool,
    pub sleep_at_millis: Option<i64>,
    pub sleep_at_track_end: bool,
    pub play_mode: String,
    pub album_title: String,
    pub album_id: String,
    pub play_request_seq: u64,
}

impl PlaybackCore {
    pub fn bump_seq(&mut self) -> u64 {
        self.play_request_seq = self.play_request_seq.wrapping_add(1);
        self.play_request_seq
    }

    pub fn set_track(&mut self, track: Track, resume_ms: i64) {
        self.resume_position_ms = resume_ms.max(0);
        self.playing = Some(track);
    }

    pub fn snapshot_fields(&self) -> Value {
        let range = self
            .queue_loaded_range
            .map(|(a, b)| json!([a, b]))
            .unwrap_or(Value::Null);
        json!({
            "playing": self.playing,
            "resumePositionMs": self.resume_position_ms,
            "queue": self.queue,
            "queueIndex": if self.queue.is_empty() { -1 } else { self.queue_index as i64 },
            "queueAllTotal": self.queue_all_total,
            "queueLoadedRange": range,
            "speed": self.speed,
            "volume": self.volume,
            "isPlaying": self.is_playing,
            "isBuffering": self.is_buffering,
            "sleepAtMillis": self.sleep_at_millis,
            "sleepAtTrackEnd": self.sleep_at_track_end,
            "playMode": if self.play_mode.is_empty() { "list" } else { self.play_mode.as_str() },
        })
    }

    pub fn sleep_expired(&self, now_ms: i64, track_ended: bool) -> bool {
        if let Some(at) = self.sleep_at_millis {
            if now_ms >= at {
                return true;
            }
        }
        if self.sleep_at_track_end && track_ended {
            return true;
        }
        false
    }
}
