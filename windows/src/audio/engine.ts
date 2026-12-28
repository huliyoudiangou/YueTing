export interface EffectInfo {
  id: string;
  label: string;
  hint?: string;
}

/**
 * Exact EffectPreset IDs persisted by Android (`settings.soundEffect` / `EffectPreset.id`).
 * Default/off ID is `'off'`. Strength range is 0..100 (default 50 on Android).
 */
export const EFFECT_MODES: EffectInfo[] = [
  { id: 'off', label: '关闭', hint: '原声直出，不做额外音效处理' },
  { id: 'sleep', label: '助眠音效', hint: '柔和低频与暖色滤波，睡前听书更放松' },
  { id: 'cinema', label: '剧院混响', hint: '提升空间感，让声音更空灵、立体' },
  { id: 'denoise', label: '智能降噪', hint: '在保护人声前提下，压低底噪与嘶声' },
  { id: 'valley', label: '山谷混响', hint: '空旷开阔、深远悠长的山谷回响' },
  { id: 'surround', label: '环绕立体声', hint: '拓宽立体声宽度与纵深，享受沉浸感' },
  { id: 'vocal', label: '清澈人声', hint: '人声更突出明亮，感染力十足' },
  { id: 'fast_pace', label: '快节奏', hint: '智能去除音频中的停顿静音，节奏更紧凑' },
  { id: 'restore', label: '智能修复', hint: '谐波激励补全丢失高频，增强音质通透度' },
  { id: 'live', label: '现场环绕', hint: '基于空间环境模拟技术，体验临场音效' },
  { id: 'loudness', label: '音量均衡', hint: '实时平衡一段声音中的音量高低' },
  { id: 'pure_vocal', label: '人声独享', hint: '压低背景音乐与侧声道噪音，还原纯人声' },
  { id: 'bass', label: '超重低音', hint: '更浑厚深沉、富有弹性的低音下潜' },
  { id: 'suspense', label: '恐怖悬疑', hint: '深沉低频与冷峻回响，营造惊悚氛围' },
  { id: 'lyrical', label: '深沉抒情', hint: '模拟安静空间，感受克制温暖的人文倾诉' },
  { id: 'alpha_wave', label: 'α脑波', hint: '10Hz 双耳节拍轻柔助眠，建议佩戴耳机使用' },
  { id: 'gallery', label: '艺术馆', hint: '清亮开阔的展厅声场，层次分明' },
  { id: 'cafe', label: '咖啡馆', hint: '置身慵懒温暖的咖啡馆，放松听故事' },
  { id: 'library', label: '图书馆', hint: '安静克制的近耳人声，让听书更专注' },
  { id: 'vinyl', label: '黑胶', hint: '模拟复古黑胶播放，暖声与细微质感' },
  { id: 'tape', label: '磁带', hint: '经典磁带中频染色与轻柔磁头气息' },
];

export interface AudioEngineCallbacks {
  onPlay?: () => void;
  onPause?: () => void;
  onEnded?: () => void;
  onTimeUpdate?: (positionMs: number, durationMs: number) => void;
  onError?: (message: string) => void;
  onBuffering?: (isBuffering: boolean) => void;
  onMediaAction?: (
    action: 'play' | 'pause' | 'previoustrack' | 'nexttrack' | 'seekto',
    seekMs?: number,
  ) => void;
}

interface FilterSpec {
  type: BiquadFilterType;
  freq: number;
  q: number;
  gainDb?: number;
}

interface FallbackPreset {
  filters: FilterSpec[];
  makeupGain: number;
}

const KNOWN_MODE_IDS = new Set<string>(EFFECT_MODES.map((m) => m.id));

/** Minimal local shape in case TS DOM AudioWorklet declarations are incomplete. */
interface WorkletNodeLike {
  port: {
    postMessage: (msg: unknown) => void;
  };
  connect: (destination: AudioNode) => void;
  disconnect: () => void;
}

interface AudioWorkletCapableContext {
  audioWorklet?: {
    addModule: (moduleUrl: string) => Promise<void>;
  };
}

type AudioWorkletNodeCtor = new (
  context: AudioContext,
  name: string,
  options?: AudioWorkletNodeOptions,
) => AudioNode & WorkletNodeLike;

/** Biquad fallback chain (used if AudioWorklet is unavailable or fails to load). */
function fallbackPresetFor(mode: string, strength: number): FallbackPreset {
  const level = Math.max(0, Math.min(100, strength)) / 100;
  switch (mode) {
    case 'sleep':
      return {
        filters: [
          { type: 'lowshelf', freq: 160, q: 0.707, gainDb: 4.0 * level },
          { type: 'peaking', freq: 2800, q: 0.9, gainDb: -3.5 * level },
          { type: 'highshelf', freq: 4200, q: 0.707, gainDb: -8.5 * level },
        ],
        makeupGain: 1 - 0.06 * level,
      };
    case 'cinema':
      return {
        filters: [
          { type: 'lowshelf', freq: 90, q: 0.75, gainDb: 6.0 * level },
          { type: 'peaking', freq: 2200, q: 1.2, gainDb: 4.0 * level },
          { type: 'highshelf', freq: 7500, q: 0.707, gainDb: 2.5 * level },
        ],
        makeupGain: 1,
      };
    case 'denoise':
      return {
        filters: [
          { type: 'highpass', freq: 95, q: 0.707 },
          { type: 'peaking', freq: 2400, q: 1.0, gainDb: 2.5 * level },
          { type: 'lowpass', freq: 9500 - 2500 * level, q: 0.707 },
        ],
        makeupGain: 1,
      };
    case 'valley':
      return {
        filters: [
          { type: 'highpass', freq: 120, q: 0.707 },
          { type: 'highshelf', freq: 5000, q: 0.707, gainDb: 2.0 * level },
        ],
        makeupGain: 1,
      };
    case 'surround':
      return {
        filters: [
          { type: 'lowshelf', freq: 110, q: 0.707, gainDb: 3.0 * level },
          { type: 'highshelf', freq: 6500, q: 0.707, gainDb: 3.2 * level },
        ],
        makeupGain: 1,
      };
    case 'vocal':
      return {
        filters: [
          { type: 'highpass', freq: 110, q: 0.707 },
          { type: 'peaking', freq: 280, q: 1.0, gainDb: -4.5 * level },
          { type: 'peaking', freq: 2600, q: 1.1, gainDb: 7.5 * level },
          { type: 'highshelf', freq: 5800, q: 0.707, gainDb: 4.0 * level },
        ],
        makeupGain: 1 + 0.18 * level,
      };
    case 'fast_pace':
      return {
        filters: [
          { type: 'highpass', freq: 100, q: 0.707 },
          { type: 'peaking', freq: 2500, q: 1.1, gainDb: 4.0 * level },
        ],
        makeupGain: 1 + 0.08 * level,
      };
    case 'restore':
      return {
        filters: [
          { type: 'highpass', freq: 65, q: 0.707 },
          { type: 'peaking', freq: 3200, q: 0.9, gainDb: 3.5 * level },
          { type: 'highshelf', freq: 6500, q: 0.707, gainDb: 6.5 * level },
        ],
        makeupGain: 1 + 0.08 * level,
      };
    case 'live':
      return {
        filters: [
          { type: 'lowshelf', freq: 100, q: 0.707, gainDb: 5.5 * level },
          { type: 'peaking', freq: 1800, q: 1.0, gainDb: 3.0 * level },
          { type: 'highshelf', freq: 7000, q: 0.707, gainDb: 4.0 * level },
        ],
        makeupGain: 1,
      };
    case 'loudness':
      return {
        filters: [
          { type: 'highpass', freq: 75, q: 0.707 },
          { type: 'peaking', freq: 2400, q: 1.0, gainDb: 2.5 * level },
        ],
        makeupGain: 1 + 0.12 * level,
      };
    case 'pure_vocal':
      return {
        filters: [
          { type: 'highpass', freq: 170, q: 0.707 },
          { type: 'peaking', freq: 2200, q: 0.9, gainDb: 6.5 * level },
          { type: 'lowpass', freq: 6800, q: 0.707 },
        ],
        makeupGain: 1 + 0.15 * level,
      };
    case 'bass':
      return {
        filters: [
          { type: 'lowshelf', freq: 85, q: 0.75, gainDb: 11.5 * level },
          { type: 'peaking', freq: 165, q: 1.0, gainDb: 4.5 * level },
          { type: 'highshelf', freq: 5000, q: 0.707, gainDb: -2.5 * level },
        ],
        makeupGain: 1 - 0.08 * level,
      };
    case 'suspense':
      return {
        filters: [
          { type: 'lowshelf', freq: 85, q: 0.75, gainDb: 8.0 * level },
          { type: 'peaking', freq: 550, q: 0.9, gainDb: -4.0 * level },
          { type: 'highshelf', freq: 4800, q: 0.707, gainDb: 4.5 * level },
        ],
        makeupGain: 1,
      };
    case 'lyrical':
      return {
        filters: [
          { type: 'lowshelf', freq: 140, q: 0.707, gainDb: 4.5 * level },
          { type: 'peaking', freq: 1600, q: 1.0, gainDb: 2.5 * level },
          { type: 'highshelf', freq: 5500, q: 0.707, gainDb: -3.5 * level },
        ],
        makeupGain: 1,
      };
    case 'alpha_wave':
      return {
        filters: [
          { type: 'lowshelf', freq: 150, q: 0.707, gainDb: 3.0 * level },
          { type: 'highshelf', freq: 4500, q: 0.707, gainDb: -5.5 * level },
        ],
        makeupGain: 1,
      };
    case 'gallery':
      return {
        filters: [
          { type: 'highpass', freq: 90, q: 0.707 },
          { type: 'peaking', freq: 3200, q: 1.0, gainDb: 3.5 * level },
          { type: 'highshelf', freq: 7000, q: 0.707, gainDb: 3.5 * level },
        ],
        makeupGain: 1,
      };
    case 'cafe':
      return {
        filters: [
          { type: 'lowshelf', freq: 160, q: 0.707, gainDb: 3.8 * level },
          { type: 'highshelf', freq: 4500, q: 0.707, gainDb: -3.5 * level },
        ],
        makeupGain: 1,
      };
    case 'library':
      return {
        filters: [
          { type: 'highpass', freq: 110, q: 0.707 },
          { type: 'peaking', freq: 2000, q: 1.0, gainDb: 3.0 * level },
          { type: 'highshelf', freq: 5000, q: 0.707, gainDb: -4.0 * level },
        ],
        makeupGain: 1,
      };
    case 'vinyl':
      return {
        filters: [
          { type: 'lowshelf', freq: 150, q: 0.707, gainDb: 5.0 * level },
          { type: 'highshelf', freq: 3200, q: 0.707, gainDb: -9.0 * level },
        ],
        makeupGain: 1 + 0.06 * level,
      };
    case 'tape':
      return {
        filters: [
          { type: 'highpass', freq: 130, q: 0.707 },
          { type: 'peaking', freq: 1100, q: 0.85, gainDb: 4.5 * level },
          { type: 'lowpass', freq: 6200 - 1500 * level, q: 0.707 },
        ],
        makeupGain: 1 + 0.08 * level,
      };
    default:
      return { filters: [], makeupGain: 1 };
  }
}

function clamp(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, value));
}

export class AudioEngine {
  private readonly audio: HTMLAudioElement;
  private readonly callbacks: AudioEngineCallbacks;
  private readonly listenerAbort = new AbortController();

  private ctx: AudioContext | null = null;
  private sourceNode: MediaElementAudioSourceNode | null = null;
  private eqFilters: BiquadFilterNode[] = [];
  private makeupGainNode: GainNode | null = null;
  private volumeGain: GainNode | null = null;
  private workletNode: (AudioNode & WorkletNodeLike) | null = null;
  private workletLoadStarted = false;
  private workletReady = false;
  private workletFailed = false;

  private effectMode = 'off';
  private effectStrength = 50;
  private volume = 1;
  private speed = 1;

  private switching = false;
  private loadToken = 0;
  private endedForLoad = false;
  private notifiedPlaying = false;
  private buffering = false;
  private pendingSeekMs: number | null = null;
  private progressTimer: ReturnType<typeof setInterval> | null = null;
  private disposed = false;

  constructor(callbacks: AudioEngineCallbacks) {
    this.callbacks = callbacks;
    this.audio = document.createElement('audio');
    this.audio.crossOrigin = 'anonymous';
    this.audio.preload = 'auto';
    this.audio.style.display = 'none';
    this.audio.setAttribute('aria-hidden', 'true');
    if (document.body) {
      document.body.appendChild(this.audio);
    } else {
      document.addEventListener(
        'DOMContentLoaded',
        () => {
          if (!this.disposed && !this.audio.isConnected) document.body?.appendChild(this.audio);
        },
        { once: true, signal: this.listenerAbort.signal },
      );
    }
    this.bindAudioEvents();
    this.registerMediaSessionHandlers();
  }

  get positionMs(): number {
    const sec = this.audio.currentTime;
    return Number.isFinite(sec) && sec > 0 ? sec * 1000 : 0;
  }

  get durationMs(): number {
    const sec = this.audio.duration;
    return Number.isFinite(sec) && sec > 0 ? sec * 1000 : 0;
  }

  get isPlaying(): boolean {
    return !this.audio.paused && !this.audio.ended;
  }

  get isBuffering(): boolean {
    return this.buffering;
  }

  /**
   * Sets a new audio URL and preloads it. Does NOT auto-play unless `autoplay` is true.
   * `startPositionMs` is clamped to the media duration once metadata is available.
   * Resolves immediately after scheduling the load (seek is applied on `loadedmetadata`).
   */
  async setSource(
    url: string,
    startPositionMs?: number,
    autoplay = false,
  ): Promise<void> {
    if (this.disposed) return;
    const token = ++this.loadToken;
    this.switching = true;
    this.endedForLoad = false;
    this.pendingSeekMs =
      typeof startPositionMs === 'number' && Number.isFinite(startPositionMs)
        ? Math.max(0, startPositionMs)
        : null;

    // Silent internal reset: source teardown must never emit stale pause/ended.
    this.notifiedPlaying = false;
    this.setBuffering(false);
    this.stopProgressLoop();
    this.updateMediaSessionPlaybackState('paused');

    try {
      this.audio.pause();
    } catch {
      // Ignore teardown errors.
    }

    if (token !== this.loadToken || this.disposed) return;
    try {
      this.audio.src = url;
      this.audio.load();
      if (this.audio.readyState >= 1) this.applyPendingSeek();
    } catch (err) {
      this.switching = false;
      if (token === this.loadToken && !this.disposed) {
        this.callbacks.onError?.('音频地址无效，无法加载');
      }
      throw err;
    }

    if (autoplay) {
      await this.play();
    }
  }

  async play(): Promise<void> {
    if (this.disposed) return;
    try {
      this.ensureAudioGraph();
      if (this.ctx && this.ctx.state === 'suspended') {
        await this.ctx.resume();
      }
    } catch {
      // If Web Audio init failed, <audio> element output remains usable when untouched.
    }
    if (this.disposed) return;
    try {
      await this.audio.play();
    } catch (err) {
      if (this.disposed || this.switching) return;
      if (err instanceof DOMException && err.name === 'AbortError') return;
      if (err instanceof DOMException && err.name === 'NotAllowedError') {
        this.callbacks.onError?.('播放被浏览器自动播放策略拦截，请手动点击播放');
      } else {
        const detail = err instanceof Error && err.message ? `：${err.message}` : '';
        this.callbacks.onError?.(`音频播放失败${detail}`);
      }
    }
  }

  pause(): void {
    if (this.disposed) return;
    try {
      this.audio.pause();
    } finally {
      this.stopProgressLoop();
      this.updateMediaSessionPlaybackState('paused');
    }
  }

  seekTo(positionMs: number): void {
    if (this.disposed || !Number.isFinite(positionMs)) return;
    const dur = this.durationMs;
    let target = Math.max(0, positionMs);
    if (dur > 0) target = Math.min(target, Math.max(0, dur - 50));
    try {
      this.audio.currentTime = target / 1000;
      if (target < dur - 500) this.endedForLoad = false;
      this.emitTimeUpdate();
    } catch {
      // Seeking before metadata or on an unseekable stream can throw InvalidStateError.
    }
  }

  setSpeed(speed: number): void {
    const clamped = clamp(speed, 0.5, 3.0);
    this.speed = clamped;
    const ext = this.audio as HTMLAudioElement & {
      preservesPitch?: boolean;
      webkitPreservesPitch?: boolean;
      mozPreservesPitch?: boolean;
    };
    for (const prop of ['preservesPitch', 'webkitPreservesPitch', 'mozPreservesPitch'] as const) {
      try {
        if (prop in ext) ext[prop] = true;
      } catch {
        // Older WebViews may reject preservesPitch assignment.
      }
    }
    try {
      this.audio.defaultPlaybackRate = clamped;
      this.audio.playbackRate = clamped;
    } catch {
      // Ignore rate errors for unloaded streams.
    }
  }

  setVolume(volume: number): void {
    const clamped = clamp(volume, 0, 1);
    this.volume = clamped;
    if (this.volumeGain && this.ctx) {
      this.volumeGain.gain.setTargetAtTime(clamped, this.ctx.currentTime, 0.01);
    } else {
      try {
        this.audio.volume = clamped;
      } catch {
        // Ignore invalid volume errors.
      }
    }
  }

  /** Updates live sound-effect DSP. Neutral (`'off'`, `'none'`, unknown, or strength <= 0) is pure passthrough. */
  setEffect(mode: string, strength = 50): void {
    const normalizedMode = KNOWN_MODE_IDS.has(mode) ? mode : 'off';
    this.effectMode = normalizedMode;
    this.effectStrength = clamp(strength, 0, 100);
    this.applyEffectToGraph();
  }

  updateMediaSession(info: {
    title: string;
    artist: string;
    album: string;
    artworkUrl?: string;
  }): void {
    if (typeof navigator === 'undefined' || !('mediaSession' in navigator)) return;
    try {
      if (typeof MediaMetadata !== 'undefined') {
        navigator.mediaSession.metadata = new MediaMetadata({
          title: info.title || '',
          artist: info.artist || '',
          album: info.album || '',
          artwork: info.artworkUrl ? [{ src: info.artworkUrl }] : [],
        });
      }
      this.updateMediaSessionPlaybackState(this.isPlaying ? 'playing' : 'paused');
    } catch {
      // MediaSession metadata can reject malformed artwork URLs.
    }
    this.registerMediaSessionHandlers();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.loadToken++;
    this.stopProgressLoop();
    this.listenerAbort.abort();

    try {
      this.audio.pause();
      this.audio.removeAttribute('src');
      this.audio.load();
    } catch {
      // Ignore teardown errors.
    }
    try {
      this.workletNode?.disconnect();
      for (const f of this.eqFilters) f.disconnect();
      this.sourceNode?.disconnect();
      this.makeupGainNode?.disconnect();
      this.volumeGain?.disconnect();
    } catch {
      // Ignore disconnect errors.
    }
    if (this.ctx && this.ctx.state !== 'closed') {
      void this.ctx.close().catch(() => undefined);
    }
    this.ctx = null;
    this.workletNode = null;
    this.sourceNode = null;
    this.audio.remove();

    if (typeof navigator !== 'undefined' && 'mediaSession' in navigator) {
      try {
        navigator.mediaSession.metadata = null;
        navigator.mediaSession.playbackState = 'none';
      } catch {
        // Ignore SMTC cleanup failures.
      }
    }
  }

  // ------------------------------------------------------------------ internals

  private bindAudioEvents(): void {
    const opts = { signal: this.listenerAbort.signal };
    const audio = this.audio;

    audio.addEventListener('loadedmetadata', () => {
      if (this.disposed) return;
      this.switching = false;
      this.applyPendingSeek();
    }, opts);

    audio.addEventListener('play', () => {
      if (this.disposed || this.switching) return;
      this.endedForLoad = false;
      this.notifyPlay();
    }, opts);

    audio.addEventListener('playing', () => {
      if (this.disposed) return;
      this.switching = false;
      this.setBuffering(false);
      this.endedForLoad = false;
      this.notifyPlay();
      this.startProgressLoop();
    }, opts);

    audio.addEventListener('pause', () => {
      if (this.disposed) return;
      this.setBuffering(false);
      this.stopProgressLoop();
      this.updateMediaSessionPlaybackState('paused');
      if (this.switching || audio.ended) return;
      this.notifyPause();
      this.emitTimeUpdate();
    }, opts);

    audio.addEventListener('ended', () => {
      if (this.disposed) return;
      this.setBuffering(false);
      this.stopProgressLoop();
      this.updateMediaSessionPlaybackState('paused');
      if (this.switching || this.endedForLoad) return;
      this.endedForLoad = true;
      this.notifiedPlaying = false;
      this.emitTimeUpdate();
      this.callbacks.onEnded?.();
    }, opts);

    audio.addEventListener('waiting', () => {
      if (this.disposed || this.switching) return;
      this.setBuffering(true);
    }, opts);

    audio.addEventListener('canplay', () => {
      if (this.disposed) return;
      this.setBuffering(false);
    }, opts);

    audio.addEventListener('canplaythrough', () => {
      if (this.disposed) return;
      this.setBuffering(false);
    }, opts);

    audio.addEventListener('seeking', () => {
      if (this.disposed || this.switching) return;
      if (this.durationMs - this.positionMs > 1000) this.endedForLoad = false;
    }, opts);

    audio.addEventListener('timeupdate', () => {
      if (this.disposed || this.switching) return;
      this.emitTimeUpdate();
    }, opts);

    audio.addEventListener('error', () => {
      if (this.disposed || this.switching) return;
      this.setBuffering(false);
      this.stopProgressLoop();
      const mediaErr = audio.error;
      let msg = '音频播放出错，请稍后重试';
      if (mediaErr) {
        switch (mediaErr.code) {
          case 1:
            msg = '音频加载已中止';
            break;
          case 2:
            msg = '音频网络加载失败，请检查网络连接';
            break;
          case 3:
            msg = '音频解码失败，音频格式可能已损坏';
            break;
          case 4:
            msg = '无法播放该音频（格式不受支持或链接已失效）';
            break;
          default:
            msg = mediaErr.message ? `音频加载失败：${mediaErr.message}` : msg;
        }
      }
      this.callbacks.onError?.(msg);
    }, opts);
  }

  private applyPendingSeek(): void {
    if (this.pendingSeekMs === null) return;
    const target = this.pendingSeekMs;
    this.pendingSeekMs = null;
    this.seekTo(target);
  }

  private notifyPlay(): void {
    this.updateMediaSessionPlaybackState('playing');
    this.startProgressLoop();
    if (!this.notifiedPlaying) {
      this.notifiedPlaying = true;
      this.callbacks.onPlay?.();
    }
  }

  private notifyPause(): void {
    if (this.notifiedPlaying) {
      this.notifiedPlaying = false;
      this.callbacks.onPause?.();
    }
  }

  private setBuffering(value: boolean): void {
    if (this.buffering === value) return;
    this.buffering = value;
    if (!this.disposed) this.callbacks.onBuffering?.(value);
  }

  private emitTimeUpdate(): void {
    if (this.disposed) return;
    this.callbacks.onTimeUpdate?.(this.positionMs, this.durationMs);
    this.updatePositionState();
  }

  private startProgressLoop(): void {
    if (this.progressTimer !== null || this.disposed) return;
    this.progressTimer = setInterval(() => {
      if (this.disposed || this.audio.paused || this.switching) return;
      this.emitTimeUpdate();
    }, 200);
  }

  private stopProgressLoop(): void {
    if (this.progressTimer !== null) {
      clearInterval(this.progressTimer);
      this.progressTimer = null;
    }
  }

  private ensureAudioGraph(): void {
    if (this.disposed) return;
    if (!this.ctx) {
      const Ctor =
        window.AudioContext ||
        (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!Ctor) return;
      const ctx = new Ctor();
      this.ctx = ctx;

      const source = ctx.createMediaElementSource(this.audio);
      this.sourceNode = source;
      this.eqFilters = [];
      for (let i = 0; i < 4; i++) {
        const bq = ctx.createBiquadFilter();
        bq.type = 'peaking';
        bq.gain.value = 0;
        bq.Q.value = 0.707;
        bq.frequency.value = 1000;
        this.eqFilters.push(bq);
      }
      const makeup = ctx.createGain();
      makeup.gain.value = 1;
      const vol = ctx.createGain();
      vol.gain.value = this.volume;
      this.makeupGainNode = makeup;
      this.volumeGain = vol;

      // Always keep a complete path to destination before attempting worklet load.
      source.connect(this.eqFilters[0]);
      for (let i = 0; i < this.eqFilters.length - 1; i++) {
        this.eqFilters[i].connect(this.eqFilters[i + 1]);
      }
      this.eqFilters[this.eqFilters.length - 1].connect(makeup);
      makeup.connect(vol);
      vol.connect(ctx.destination);

      // Web Audio volume GainNode is authoritative once graph is attached.
      this.audio.volume = 1;
      this.applyEffectToGraph();
      this.loadWorkletModule(ctx);
    }
  }

  private loadWorkletModule(ctx: AudioContext): void {
    if (this.workletLoadStarted || this.disposed) return;
    this.workletLoadStarted = true;

    const Ctor = (window as unknown as { AudioWorkletNode?: AudioWorkletNodeCtor })
      .AudioWorkletNode;
    const capable = ctx as AudioContext & AudioWorkletCapableContext;
    if (!capable.audioWorklet || typeof Ctor !== 'function') {
      this.workletFailed = true;
      this.applyEffectToGraph();
      return;
    }

    capable.audioWorklet
      .addModule('worklet.js')
      .then(() => {
        if (this.disposed || this.ctx !== ctx) return;
        try {
          const node = new Ctor(ctx, 'yueting-hisound', {
            numberOfInputs: 1,
            numberOfOutputs: 1,
            outputChannelCount: [2],
          });
          // Insert worklet between makeup gain and volume gain without parallel duplication.
          if (this.makeupGainNode && this.volumeGain) {
            this.makeupGainNode.disconnect();
            this.makeupGainNode.connect(node);
            node.connect(this.volumeGain);
          } else {
            return;
          }
          this.workletNode = node;
          this.workletReady = true;
          this.workletFailed = false;
          this.applyEffectToGraph();
        } catch {
          this.workletFailed = true;
          this.workletReady = false;
          this.applyEffectToGraph();
        }
      })
      .catch(() => {
        this.workletFailed = true;
        this.workletReady = false;
        this.applyEffectToGraph();
      });
  }

  private isEffectActive(): boolean {
    return (
      this.effectMode !== 'off' &&
      this.effectMode !== 'none' &&
      KNOWN_MODE_IDS.has(this.effectMode) &&
      this.effectStrength > 0
    );
  }

  private applyEffectToGraph(): void {
    if (!this.ctx) return;
    const ctx = this.ctx;
    const now = ctx.currentTime;
    const active = this.isEffectActive();

    if (this.workletReady && this.workletNode) {
      this.workletNode.port.postMessage({
        mode: this.effectMode,
        strength: this.effectStrength,
        active,
      });
      // Worklet performs full HiSound DSP internally; keep fallback Biquads neutral.
      this.setFallbackChain(fallbackPresetFor('off', 0), false, now);
      return;
    }

    // Fallback BiquadFilterNode EQ chain when worklet is not ready or failed.
    const preset = fallbackPresetFor(this.effectMode, this.effectStrength);
    this.setFallbackChain(preset, active, now);
  }

  private setFallbackChain(
    preset: FallbackPreset,
    enableFilters: boolean,
    now: number,
  ): void {
    const useFilters = enableFilters && preset.filters.length > 0;
    for (let i = 0; i < this.eqFilters.length; i++) {
      const bq = this.eqFilters[i];
      const spec = useFilters ? preset.filters[i] : undefined;
      if (spec) {
        bq.type = spec.type;
        bq.frequency.setTargetAtTime(Math.min(spec.freq, this.ctx!.sampleRate * 0.45), now, 0.015);
        bq.Q.setTargetAtTime(spec.q, now, 0.015);
        bq.gain.setTargetAtTime(spec.gainDb ?? 0, now, 0.015);
      } else {
        bq.type = 'peaking';
        bq.gain.setTargetAtTime(0, now, 0.015);
      }
    }
    if (this.makeupGainNode) {
      const makeup = useFilters ? preset.makeupGain : 1;
      this.makeupGainNode.gain.setTargetAtTime(makeup, now, 0.015);
    }
  }

  private registerMediaSessionHandlers(): void {
    if (typeof navigator === 'undefined' || !('mediaSession' in navigator)) return;
    const ms = navigator.mediaSession;
    const safeSet = (
      action: MediaSessionAction,
      handler: MediaSessionActionHandler,
    ): void => {
      try {
        ms.setActionHandler(action, handler);
      } catch {
        // Some WebView/SMTC builds reject particular action names.
      }
    };

    safeSet('play', () => this.callbacks.onMediaAction?.('play'));
    safeSet('pause', () => this.callbacks.onMediaAction?.('pause'));
    safeSet('previoustrack', () => this.callbacks.onMediaAction?.('previoustrack'));
    safeSet('nexttrack', () => this.callbacks.onMediaAction?.('nexttrack'));
    safeSet('seekto', (details: MediaSessionActionDetails) => {
      if (typeof details.seekTime === 'number' && Number.isFinite(details.seekTime)) {
        this.callbacks.onMediaAction?.('seekto', details.seekTime * 1000);
      }
    });
  }

  private updateMediaSessionPlaybackState(state: 'playing' | 'paused'): void {
    if (typeof navigator === 'undefined' || !('mediaSession' in navigator)) return;
    try {
      navigator.mediaSession.playbackState = state;
    } catch {
      // Ignore.
    }
  }

  private updatePositionState(): void {
    if (typeof navigator === 'undefined' || !('mediaSession' in navigator)) return;
    try {
      const dur = this.durationMs / 1000;
      const pos = this.positionMs / 1000;
      if (dur > 0 && Number.isFinite(dur) && typeof navigator.mediaSession.setPositionState === 'function') {
        navigator.mediaSession.setPositionState({
          duration: dur,
          playbackRate: this.audio.playbackRate || this.speed || 1,
          position: Math.min(Math.max(0, pos), dur),
        });
      }
    } catch {
      // Ignore position state errors on non-seekable streams.
    }
  }
}
