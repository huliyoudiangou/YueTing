use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use id3::frame::{Picture, PictureType};
use id3::{Tag, TagLike, Version};
use mp3lame_encoder::{
    max_required_buffer_size, Bitrate, Builder, DualPcm, FlushGap, Mode, MonoPcm, Quality, VbrMode,
};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::AppError;

/// Text tags written into the converted MP3 when `embedTags` is enabled.
#[derive(Clone, Debug, Default)]
pub struct Mp3Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub track_no: Option<i32>,
}

const LAME_RATES: [u32; 9] = [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];
const RESAMPLE_FALLBACK_RATES: [u32; 3] = [32000, 44100, 48000];

fn lame_error(message: impl std::fmt::Display) -> AppError {
    AppError::new("transcode", format!("MP3 转码失败: {}", message), false)
}

fn map_bitrate(kbps: i32) -> Bitrate {
    match kbps {
        32 => Bitrate::Kbps32,
        64 => Bitrate::Kbps64,
        96 => Bitrate::Kbps96,
        128 => Bitrate::Kbps128,
        192 => Bitrate::Kbps192,
        other => {
            let best = crate::download_options::MP3_BITRATES
                .iter()
                .copied()
                .min_by_key(|b| (*b as i64 - other as i64).abs())
                .unwrap_or(96);
            match best {
                32 => Bitrate::Kbps32,
                64 => Bitrate::Kbps64,
                128 => Bitrate::Kbps128,
                192 => Bitrate::Kbps192,
                _ => Bitrate::Kbps96,
            }
        }
    }
}

fn nearest_fallback_rate(src_rate: u32) -> u32 {
    RESAMPLE_FALLBACK_RATES
        .iter()
        .copied()
        .min_by_key(|r| r.abs_diff(src_rate))
        .unwrap_or(44100)
}

/// Streaming linear-interpolation resampler over interleaved `channels` PCM.
struct LinearResampler {
    channels: usize,
    step: f64,
    pos: f64,
    carry: Vec<i16>,
}

impl LinearResampler {
    fn new(src_rate: u32, dst_rate: u32, channels: usize) -> Self {
        Self {
            channels,
            step: src_rate as f64 / dst_rate as f64,
            pos: 0.0,
            carry: Vec::new(),
        }
    }

    fn process(&mut self, pcm: &[i16]) -> Vec<i16> {
        self.carry.extend_from_slice(pcm);
        let mut out = Vec::new();
        let total_frames = self.carry.len() / self.channels;
        if total_frames < 2 {
            return out;
        }
        while self.pos + 1.0 < total_frames as f64 {
            let idx = self.pos.floor() as usize;
            let frac = self.pos - idx as f64;
            let base = idx * self.channels;
            for ch in 0..self.channels {
                let a = self.carry[base + ch] as f64;
                let b = self.carry[base + self.channels + ch] as f64;
                let value = a + (b - a) * frac;
                out.push(value.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16);
            }
            self.pos += self.step;
        }
        let drop_frames = self.pos.floor() as usize;
        if drop_frames > 0 {
            let drop_samples = drop_frames * self.channels;
            self.carry.drain(..drop_samples);
            self.pos -= drop_frames as f64;
        }
        out
    }
}

struct LameStream {
    encoder: mp3lame_encoder::Encoder,
    channels: usize,
    out_buf: Vec<u8>,
}

impl LameStream {
    fn new(src_rate: u32, channels: usize, bitrate_kbps: i32) -> Result<Self, AppError> {
        if channels != 1 && channels != 2 {
            return Err(lame_error("只支持单声道或立体声"));
        }
        let out_rate = if LAME_RATES.contains(&src_rate) {
            src_rate
        } else {
            nearest_fallback_rate(src_rate)
        };
        if src_rate == 0 || out_rate == 0 {
            return Err(lame_error("采样率不支持"));
        }
        let builder = Builder::new().ok_or_else(|| lame_error("无法初始化编码器"))?;
        let encoder = builder
            .with_num_channels(channels as u8)
            .map_err(lame_error)?
            .with_sample_rate(out_rate)
            .map_err(lame_error)?
            .with_brate(map_bitrate(bitrate_kbps))
            .map_err(lame_error)?
            .with_quality(Quality::Good)
            .map_err(lame_error)?
            .with_mode(if channels == 1 {
                Mode::Mono
            } else {
                Mode::JointStereo
            })
            .map_err(lame_error)?
            .with_vbr_mode(VbrMode::Off)
            .map_err(lame_error)?
            .with_to_write_vbr_tag(true)
            .map_err(lame_error)?
            .build()
            .map_err(lame_error)?;
        Ok(Self {
            encoder,
            channels,
            out_buf: Vec::with_capacity(max_required_buffer_size(4096)),
        })
    }

    /// Encodes interleaved PCM already normalized to `self.channels` and `out_rate`.
    fn encode_pcm<W: Write>(
        &mut self,
        pcm: &[i16],
        out_rate: u32,
        writer: &mut W,
    ) -> Result<(), AppError> {
        if self.encoder.sample_rate() != out_rate {
            return Err(lame_error("编码器采样率变化"));
        }
        let max_frames = 1152 * 16;
        for chunk in pcm.chunks(max_frames * self.channels) {
            self.out_buf.clear();
            let frames = chunk.len() / self.channels;
            self.out_buf.reserve(max_required_buffer_size(frames));
            if self.channels == 1 {
                self.encoder
                    .encode_to_vec(MonoPcm(chunk), &mut self.out_buf)
                    .map_err(lame_error)?;
            } else {
                let mut left = Vec::with_capacity(frames);
                let mut right = Vec::with_capacity(frames);
                for pair in chunk.chunks_exact(2) {
                    left.push(pair[0]);
                    right.push(pair[1]);
                }
                self.encoder
                    .encode_to_vec(
                        DualPcm {
                            left: left.as_slice(),
                            right: right.as_slice(),
                        },
                        &mut self.out_buf,
                    )
                    .map_err(lame_error)?;
            }
            if !self.out_buf.is_empty() {
                writer.write_all(&self.out_buf)?;
            }
        }
        Ok(())
    }

    fn finish<W: Write>(mut self, writer: &mut W) -> Result<(), AppError> {
        self.out_buf.clear();
        self.out_buf.reserve(max_required_buffer_size(0) + 7200);
        self.encoder
            .flush_to_vec::<FlushGap>(&mut self.out_buf)
            .map_err(lame_error)?;
        if !self.out_buf.is_empty() {
            writer.write_all(&self.out_buf)?;
        }
        writer.flush()?;
        Ok(())
    }
}

fn normalize_channels(interleaved: &[i16], src_channels: usize) -> Vec<i16> {
    match src_channels {
        0 => Vec::new(),
        1 => interleaved.to_vec(),
        2 => interleaved.to_vec(),
        other => {
            let mut out = Vec::with_capacity(interleaved.len() / other * 2);
            for frame in interleaved.chunks_exact(other) {
                out.push(frame[0]);
                out.push(frame[1]);
            }
            out
        }
    }
}

fn build_id3_tag(tags: &Option<Mp3Tags>, cover_bytes: &Option<Vec<u8>>) -> Option<Tag> {
    let cover = cover_bytes.as_deref().filter(|c| !c.is_empty());
    let has_text = tags
        .as_ref()
        .map(|t| {
            !t.title.is_empty()
                || !t.artist.is_empty()
                || !t.album.is_empty()
                || t.track_no.map(|n| n > 0).unwrap_or(false)
        })
        .unwrap_or(false);
    if !has_text && cover.is_none() {
        return None;
    }
    let mut tag = Tag::new();
    if let Some(tags) = tags {
        if !tags.title.is_empty() {
            tag.set_title(tags.title.as_str());
        }
        if !tags.artist.is_empty() {
            tag.set_artist(tags.artist.as_str());
        }
        if !tags.album.is_empty() {
            tag.set_album(tags.album.as_str());
        }
        if let Some(track_no) = tags.track_no {
            if track_no > 0 {
                tag.set_track(track_no as u32);
            }
        }
    }
    if let Some(cover) = cover {
        tag.add_frame(Picture {
            mime_type: "image/jpeg".to_string(),
            picture_type: PictureType::CoverFront,
            description: String::new(),
            data: cover.to_vec(),
        });
    }
    Some(tag)
}

fn temp_path_for(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output.mp3".to_string());
    target.with_file_name(format!("{}.part", name))
}

/// Converts an `.m4a`/AAC, `.mp3` or raw ADTS AAC file to MP3 at `bitrate_kbps`.
///
/// Encoding streams through Symphonia into LAME and writes `target` via a
/// sibling `.part` temp file + rename so a failure never leaves a half MP3.
/// ID3v2.3 tags (TIT2, TPE1, TALB, TRCK, APIC `image/jpeg`) are written only for
/// non-empty fields, matching Android's tag behavior.
pub fn transcode_to_mp3(
    source: &Path,
    target: &Path,
    bitrate_kbps: i32,
    tags: Option<Mp3Tags>,
    cover_bytes: Option<Vec<u8>>,
) -> Result<(), AppError> {
    if !source.is_file() || fs::metadata(source).map(|m| m.len()).unwrap_or(0) == 0 {
        return Err(AppError::new("transcode", "待转换的音频不存在", false));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    let temp_path = temp_path_for(target);
    let result =
        run_transcode(&temp_path, source, bitrate_kbps, tags, cover_bytes).and_then(|()| {
            if fs::metadata(&temp_path).map(|m| m.len()).unwrap_or(0) == 0 {
                return Err(lame_error("转换后的文件为空"));
            }
            if fs::rename(&temp_path, target).is_err() {
                let _ = fs::remove_file(target);
                fs::rename(&temp_path, target)?;
            }
            Ok(())
        });
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn run_transcode(
    temp_path: &Path,
    source: &Path,
    bitrate_kbps: i32,
    tags: Option<Mp3Tags>,
    cover_bytes: Option<Vec<u8>>,
) -> Result<(), AppError> {
    let file = File::open(source)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = source.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let format_opts = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &format_opts, &MetadataOptions::default())
        .map_err(|e| lame_error(format!("无法识别音频格式 ({})", e)))?;
    let mut format = probed.format;

    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.channels.is_some())
        .or_else(|| format.default_track())
        .ok_or_else(|| lame_error("文件里没有音频轨道"))?;
    let track_id = track.id;
    let codec_params = track.codec_params.clone();

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|e| lame_error(format!("无法创建解码器 ({})", e)))?;

    let writer_file = File::create(temp_path)?;
    let mut writer = BufWriter::new(writer_file);
    if let Some(tag) = build_id3_tag(&tags, &cover_bytes) {
        tag.write_to(&mut writer, Version::Id3v23)
            .map_err(|e| lame_error(format!("写入 ID3 标签失败 ({})", e)))?;
    }

    let mut stream: Option<LameStream> = None;
    let mut resampler: Option<LinearResampler> = None;
    let mut out_rate: u32 = 0;
    let mut decoded_any = false;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(ref e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            // Trailing tags/padding bytes in ADTS/MP3 streams can surface as a
            // malformed packet at EOF; stop cleanly if audio was decoded.
            Err(SymphoniaError::DecodeError(_)) => break,
            Err(e) => return Err(lame_error(format!("读取音频流失败 ({})", e))),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let audio_buf = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(lame_error(format!("音频解码失败 ({})", e))),
        };

        if audio_buf.frames() == 0 {
            continue;
        }
        let spec = *audio_buf.spec();
        let src_channels = spec.channels.count();
        if src_channels == 0 || spec.rate == 0 {
            return Err(lame_error("音频参数无效"));
        }
        if stream.is_none() {
            let channels = src_channels.min(2);
            let rate = if LAME_RATES.contains(&spec.rate) {
                spec.rate
            } else {
                nearest_fallback_rate(spec.rate)
            };
            stream = Some(LameStream::new(spec.rate, channels, bitrate_kbps)?);
            if rate != spec.rate {
                resampler = Some(LinearResampler::new(spec.rate, rate, channels));
            }
            out_rate = rate;
        }
        let mut sample_buf = SampleBuffer::<i16>::new(audio_buf.capacity() as u64, spec);
        sample_buf.copy_interleaved_ref(audio_buf);
        let normalized = normalize_channels(sample_buf.samples(), src_channels);
        let pcm = match resampler.as_mut() {
            Some(rs) => rs.process(&normalized),
            None => normalized,
        };
        if let Some(stream) = stream.as_mut() {
            stream.encode_pcm(&pcm, out_rate, &mut writer)?;
        }
        decoded_any = true;
    }

    let stream = stream.ok_or_else(|| lame_error("没有解码出音频"))?;
    if !decoded_any {
        return Err(lame_error("没有解码出音频"));
    }
    stream.finish(&mut writer)?;
    writer.flush()?;
    drop(writer);
    Ok(())
}
