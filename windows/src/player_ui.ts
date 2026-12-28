import * as api from './api';
import type { CommentItem, Track, UiState } from './types';
import {
  chipGroup,
  coverImg,
  emptyBlock,
  formatDuration,
  h,
  hasOpenModal,
  icon,
  loadingBlock,
  showSheet,
  trackRow,
  updateCover,
} from './components';
import { EFFECT_MODES, type AudioEngine } from './audio/engine';
import { CoverDanmaku } from './audio/danmaku';

export interface PlayerUiContext {
  getState(): UiState;
  engine: AudioEngine;
  togglePlay(): Promise<void>;
  playIndex(index: number): Promise<void>;
  playPrev(): Promise<void>;
  playNext(): Promise<void>;
  seekTo(ms: number): void;
  openAlbum(albumId: string, title?: string): void;
  openUser(uid: string, nickname?: string): void;
  toast(message: string): void;
  refresh(): Promise<void>;
  onOpen: () => void;
  openPane?: (pane: 'queue' | 'comments') => void;
}

type PaneId = 'queue' | 'comments';
type Rec = Record<string, unknown>;

// ---------------------------------------------------------------------------
// Shared helpers & sheet builders (used by both dock and wide player)
// ---------------------------------------------------------------------------

function isRec(v: unknown): v is Rec {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

function setText(el: HTMLElement, text: string): void {
  if (el.textContent !== text) el.textContent = text;
}

function setRangeFill(input: HTMLInputElement): void {
  const min = Number(input.min || 0);
  const max = Number(input.max || 100);
  const val = Number(input.value || 0);
  const pct = max > min ? Math.max(0, Math.min(100, ((val - min) / (max - min)) * 100)) : 0;
  input.style.setProperty('--range-pct', `${pct.toFixed(2)}%`);
}

function trackApiId(t: Track): string {
  return t.number || t.id;
}

function currentSpeedOf(state: UiState): number {
  return state.speed && state.speed > 0 ? state.speed : state.settings?.speed || 1;
}

function formatSpeedX(speed: number): string {
  const s = Number.isFinite(speed) && speed > 0 ? speed : 1;
  return `${s}x`;
}

function formatSpeedChipLabel(speed: number): string {
  return `${speed}×`;
}

type PlayModeKey = 'list' | 'single' | 'random';

function normalizePlayMode(raw: string | undefined): PlayModeKey {
  if (raw === 'random' || raw === 'shuffle') return 'random';
  if (raw === 'single') return 'single';
  return 'list';
}

const PLAY_MODES: { key: PlayModeKey; label: string; icon: string; next: PlayModeKey }[] = [
  { key: 'list', label: '列表循环', icon: 'repeat', next: 'single' },
  { key: 'single', label: '单曲循环', icon: 'repeatOne', next: 'random' },
  { key: 'random', label: '随机播放', icon: 'shuffle', next: 'list' },
];

function playModeEntry(raw: string | undefined) {
  const k = normalizePlayMode(raw);
  return PLAY_MODES.find((m) => m.key === k) ?? PLAY_MODES[0];
}

const QUALITY_OPTIONS = [
  { value: 'auto', label: '自动', short: '自动' },
  { value: 'm4a_128', label: 'M4A 128K', short: '128K' },
  { value: 'm4a_64', label: 'M4A 64K', short: '64K' },
  { value: 'mp3_64', label: 'MP3 64K', short: '64K' },
  { value: 'mp3_32', label: 'MP3 32K', short: '32K' },
];

function qualityShort(q: string | undefined): string {
  return QUALITY_OPTIONS.find((o) => o.value === q)?.short ?? '自动';
}

function sleepBadgeText(state: UiState): string | null {
  if (state.sleepAtTrackEnd) return '本集';
  if (state.sleepAtMillis != null) {
    const remainSec = Math.max(0, Math.ceil((state.sleepAtMillis - Date.now()) / 1000));
    const mm = String(Math.floor(remainSec / 60)).padStart(2, '0');
    const ss = String(remainSec % 60).padStart(2, '0');
    return `${mm}:${ss}`;
  }
  return null;
}

/** Permille (0..1000) seek slider with drag guard so timer ticks never fight user dragging. */
function bindSeekSlider(
  slider: HTMLInputElement,
  onSeekMs: (ms: number) => void,
  getDurationMs: () => number,
  onPreviewPos?: (posMs: number) => void,
): { tick: (posMs: number, durMs: number) => void; isDragging: () => boolean } {
  let isDragging = false;
  let pointerActive = false;

  const commit = () => {
    if (!isDragging) return;
    isDragging = false;
    const dur = getDurationMs();
    const permille = Math.max(0, Math.min(1000, Number(slider.value)));
    if (dur > 0) onSeekMs(Math.round((permille / 1000) * dur));
  };

  slider.addEventListener('pointerdown', () => {
    pointerActive = true;
    isDragging = true;
  });
  slider.addEventListener('input', () => {
    isDragging = true;
    setRangeFill(slider);
    if (onPreviewPos) {
      const dur = getDurationMs();
      onPreviewPos((Number(slider.value) / 1000) * dur);
    }
  });
  slider.addEventListener('change', () => {
    commit();
  });
  window.addEventListener('pointerup', () => {
    if (!pointerActive) return;
    pointerActive = false;
    commit();
  });
  slider.addEventListener('blur', () => {
    if (!pointerActive) commit();
  });

  return {
    isDragging: () => isDragging,
    tick: (posMs: number, durMs: number) => {
      if (isDragging) return;
      const pct = durMs > 0 ? (posMs / durMs) * 1000 : 0;
      slider.value = String(Math.max(0, Math.min(1000, Math.round(pct))));
      setRangeFill(slider);
    },
  };
}

function showSpeedSheet(ctx: PlayerUiContext): void {
  const speeds = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];
  let selected = currentSpeedOf(ctx.getState());
  const wrap = h('div');
  let sheet: { close: () => void; el: HTMLElement } | null = null;
  let saving = false;

  const render = () => {
    wrap.replaceChildren(
      chipGroup(
        speeds.map((s) => ({ value: s, label: formatSpeedChipLabel(s) })),
        selected,
        (s) => {
          void (async () => {
            selected = s;
            render();
            if (saving) return;
            saving = true;
            try {
              ctx.engine.setSpeed(s);
              await api.setSpeed(s);
              await ctx.refresh();
              sheet?.close();
            } catch (err) {
              ctx.toast(api.errorMessage(err));
            } finally {
              saving = false;
            }
          })();
        },
      ),
    );
  };
  render();
  sheet = showSheet('倍速', wrap);
}

function showEffectSheet(ctx: PlayerUiContext): void {
  const s = ctx.getState().settings;
  let curMode = s?.effect || 'off';
  let curStrength = Number.isFinite(s?.effectStrength) ? s.effectStrength : 50;
  const listEl = h('div', { class: 'option-list' });
  const strengthVal = h('span', { class: 'setting-row-value' });
  const strengthSlider = h('input', {
    type: 'range',
    min: '0',
    max: '100',
    step: '1',
    value: String(curStrength),
  }) as HTMLInputElement;

  const updateStrengthText = () => {
    setText(strengthVal, `${Math.round(curStrength)}%`);
    strengthSlider.value = String(curStrength);
    setRangeFill(strengthSlider);
  };

  const renderModes = () => {
    listEl.replaceChildren();
    for (const m of EFFECT_MODES) {
      const sel = m.id === curMode;
      listEl.appendChild(
        h(
          'button',
          {
            type: 'button',
            class: `effect-row${sel ? ' selected' : ''}`,
            onclick: () => {
              curMode = m.id;
              try {
                ctx.engine.setEffect(curMode, curStrength);
              } catch {
                // ignore DSP errors
              }
              renderModes();
              api
                .setEffect(curMode, curStrength)
                .then(() => ctx.refresh())
                .catch((err) => ctx.toast(api.errorMessage(err)));
            },
          },
          h(
            'div',
            { class: 'effect-row-main' },
            h('div', { class: 'effect-row-label', text: m.label }),
            m.hint ? h('div', { class: 'effect-row-hint', text: m.hint }) : null,
          ),
          sel ? h('div', { class: 'option-row-check' }, icon('check', 19)) : null,
        ),
      );
    }
  };

  strengthSlider.addEventListener('input', () => {
    curStrength = Number(strengthSlider.value);
    updateStrengthText();
    try {
      ctx.engine.setEffect(curMode, curStrength);
    } catch {
      // ignore
    }
  });
  strengthSlider.addEventListener('change', () => {
    api
      .setEffect(curMode, curStrength)
      .then(() => ctx.refresh())
      .catch((err) => ctx.toast(api.errorMessage(err)));
  });

  renderModes();
  updateStrengthText();

  const content = h(
    'div',
    {},
    listEl,
    h(
      'div',
      { class: 'effect-strength-box' },
      h(
        'div',
        { class: 'row-between', style: { marginBottom: '6px' } },
        h('span', { class: 'setting-row-title', text: '音效强度' }),
        strengthVal,
      ),
      strengthSlider,
    ),
  );
  showSheet('音效', content, { maxHeight: '84vh' });
}

function showSleepSheet(ctx: PlayerUiContext): void {
  let sheet: { close: () => void; el: HTMLElement } | null = null;
  const applyTimer = async (
    options: { minutes?: number | null; trackEnd?: boolean },
    okMsg: string,
  ) => {
    try {
      await api.sleepTimer(options);
      await ctx.refresh();
      sheet?.close();
      ctx.toast(okMsg);
    } catch (err) {
      ctx.toast(api.errorMessage(err));
    }
  };

  const customInput = h('input', {
    type: 'number',
    min: '1',
    max: '600',
    placeholder: '分钟数',
  }) as HTMLInputElement;

  const makeOption = (title: string, onClick: () => void, selected = false) =>
    h(
      'button',
      { type: 'button', class: `option-row${selected ? ' selected' : ''}`, onclick: onClick },
      h('div', { class: 'option-row-title', text: title }),
    );

  const st = ctx.getState();
  const wrap = h(
    'div',
    {},
    h(
      'div',
      { class: 'option-list' },
      ...[15, 30, 45, 60].map((m) =>
        makeOption(`${m} 分钟`, () => void applyTimer({ minutes: m }, `已设置 ${m} 分钟后停止`)),
      ),
      makeOption('本集播完', () => void applyTimer({ trackEnd: true }, '已设置本集播完后停止'), Boolean(st.sleepAtTrackEnd)),
    ),
    h(
      'div',
      { style: { marginTop: '14px' } },
      h('label', { class: 'field-label', text: '自定义分钟' }),
      h(
        'div',
        { class: 'row' },
        h('div', { class: 'grow' }, customInput),
        h(
          'button',
          {
            type: 'button',
            class: 'btn btn-tonal',
            onclick: () => {
              const m = Number(customInput.value);
              if (!Number.isInteger(m) || m <= 0) {
                ctx.toast('请输入正整数分钟数');
                return;
              }
              void applyTimer({ minutes: m }, `已设置 ${m} 分钟后停止`);
            },
          },
          '设置',
        ),
      ),
    ),
    h(
      'div',
      { style: { marginTop: '16px' } },
      h(
        'button',
        {
          type: 'button',
          class: 'btn btn-secondary btn-block',
          onclick: () => void applyTimer({ minutes: 0 }, '已取消定时'),
        },
        '取消定时',
      ),
    ),
  );
  sheet = showSheet('定时关闭', wrap);
}

function showQualitySheet(ctx: PlayerUiContext): void {
  const current = ctx.getState().settings?.quality || 'auto';
  const list = h('div', { class: 'option-list' });
  let sheet: { close: () => void; el: HTMLElement } | null = null;
  for (const opt of QUALITY_OPTIONS) {
    const sel = opt.value === current;
    list.appendChild(
      h(
        'button',
        {
          type: 'button',
          class: `option-row${sel ? ' selected' : ''}`,
          onclick: () => {
            void (async () => {
              try {
                await api.setQuality(opt.value);
                await ctx.refresh();
                sheet?.close();
                ctx.toast(`音质已设为 ${opt.label}`);
              } catch (err) {
                ctx.toast(api.errorMessage(err));
              }
            })();
          },
        },
        h('div', { class: 'option-row-title', text: opt.label }),
        sel ? h('div', { class: 'option-row-check' }, icon('check', 19)) : null,
      ),
    );
  }
  sheet = showSheet('音质', h('div', { class: 'option-list' }, list));
}

async function downloadSingleTrack(ctx: PlayerUiContext, track: Track): Promise<void> {
  const state = ctx.getState();
  const existing = (state.downloads || []).find((d) => d.track && d.track.id === track.id);
  if (existing) {
    if (existing.state === 'PAUSED' || existing.state === 'FAILED') {
      try {
        await api.downloadTracks([track]);
        await ctx.refresh();
        ctx.toast('已重新加入下载');
      } catch (err) {
        ctx.toast(api.errorMessage(err));
      }
      return;
    }
    ctx.toast(
      existing.state === 'DONE'
        ? '该集已下载完成'
        : existing.state === 'RUNNING'
          ? '该集正在下载中'
          : '该集已在下载队列中',
    );
    return;
  }
  try {
    await api.downloadTracks([track]);
    await ctx.refresh();
    ctx.toast('已加入下载队列');
  } catch (err) {
    ctx.toast(api.errorMessage(err));
  }
}

function showDownloadScopeSheet(ctx: PlayerUiContext, track: Track): void {
  let sheet: { close: () => void; el: HTMLElement } | null = null;
  const run = async (fn: () => Promise<void>, okMsg: string) => {
    try {
      await fn();
      sheet?.close();
      ctx.toast(okMsg);
      await ctx.refresh();
    } catch (err) {
      ctx.toast(api.errorMessage(err));
    }
  };

  const currentBtn = h(
    'button',
    {
      type: 'button',
      class: 'option-row',
      onclick: () => void run(() => api.downloadTracks([track]), '已加入下载队列'),
    },
    h(
      'div',
      {},
      h('div', { class: 'option-row-title', text: '下载当前集' }),
      h('div', { class: 'option-row-sub', text: track.title }),
    ),
    icon('download', 19),
  );

  const children: HTMLElement[] = [currentBtn];

  if (track.albumKey) {
    const albumId = track.albumKey;
    children.push(
      h(
        'button',
        {
          type: 'button',
          class: 'option-row',
          onclick: () => void run(() => api.downloadAlbum(albumId), '已开始下载整本专辑'),
        },
        h(
          'div',
          {},
          h('div', { class: 'option-row-title', text: '下载整本专辑' }),
          track.album ? h('div', { class: 'option-row-sub', text: track.album }) : null,
        ),
        icon('download', 19),
      ),
    );

    const fromInput = h('input', { type: 'number', min: '1', placeholder: '起始集' }) as HTMLInputElement;
    const toInput = h('input', { type: 'number', min: '1', placeholder: '结束集' }) as HTMLInputElement;
    const customBox = h(
      'div',
      { style: { display: 'none', padding: '8px 4px 4px' } },
      h(
        'div',
        { class: 'field-grid' },
        h('div', {}, h('label', { class: 'field-label', text: '起始集' }), fromInput),
        h('div', {}, h('label', { class: 'field-label', text: '结束集' }), toInput),
      ),
      h(
        'button',
        {
          type: 'button',
          class: 'btn btn-primary btn-block',
          onclick: () => {
            const from = Number(fromInput.value);
            const to = Number(toInput.value);
            if (!Number.isInteger(from) || !Number.isInteger(to) || from <= 0 || to <= 0 || from > to) {
              ctx.toast('请输入有效的正整数集数，且起始集不大于结束集');
              return;
            }
            void run(() => api.downloadAlbum(albumId, from, to), `已开始下载第 ${from}-${to} 集`);
          },
        },
        '开始下载',
      ),
    );

    children.push(
      h(
        'button',
        {
          type: 'button',
          class: 'option-row',
          onclick: () => {
            customBox.style.display = customBox.style.display === 'none' ? 'block' : 'none';
          },
        },
        h('div', { class: 'option-row-title', text: '自定义区间' }),
        icon('chevronRight', 18),
      ),
      customBox,
    );
  }

  sheet = showSheet('下载', h('div', { class: 'option-list' }, ...children));
}

function buildCommentItem(c: CommentItem, depth: number): HTMLElement {
  const nick = String(c.nickname || '听友');
  const avatar = h('div', { class: 'comment-avatar' }, nick.trim().slice(0, 1) || '听');
  if (c.avatarUrl) {
    const img = h('img', { alt: '', referrerPolicy: 'no-referrer', src: String(c.avatarUrl) });
    img.onerror = () => img.remove();
    avatar.appendChild(img);
  }
  const metaChildren: (Node | HTMLElement)[] = [];
  if ((c.likes ?? 0) > 0) {
    metaChildren.push(h('span', { class: 'comment-like' }, icon('heart', 13), String(c.likes)));
  }
  if ((c.replyCount ?? 0) > 0) {
    metaChildren.push(h('span', { text: `${c.replyCount} 条回复` }));
  }

  const item = h(
    'div',
    { class: 'comment-item' },
    h(
      'div',
      { class: 'comment-head' },
      avatar,
      h(
        'div',
        { class: 'comment-head-main' },
        h('div', { class: 'comment-nickname', text: nick }),
        c.createdAt ? h('div', { class: 'comment-date', text: String(c.createdAt) }) : null,
      ),
    ),
    h('div', { class: 'comment-content', text: String(c.content ?? '') }),
    metaChildren.length ? h('div', { class: 'comment-meta' }, ...metaChildren) : null,
  );

  if (depth < 4 && Array.isArray(c.replies) && c.replies.length > 0) {
    item.appendChild(h('div', { class: 'comment-replies' }, ...c.replies.map((r) => buildCommentItem(r, depth + 1))));
  }
  return item;
}

// ---------------------------------------------------------------------------
// Desktop bottom player dock (.player-dock)
// ---------------------------------------------------------------------------

const likedCache = new Map<string, boolean>();

export function createMiniPlayer(ctx: PlayerUiContext): { el: HTMLElement; update(state: UiState): void } {
  let latestState = ctx.getState();
  let lastTrackId = '';
  let lastCoverUrl = '';
  let lastIsPlaying: boolean | null = null;
  let volDragging = false;
  let lastNonZeroVol = 0.8;

  let liked = false;
  let lastLikedRendered: boolean | null = null;
  let likeToken = 0;
  let likeLoadedTrackId = '';

  // Left: info + cover
  const coverBox = h('div', { class: 'dock-cover' }, coverImg(null));
  const coverWrap = coverBox.firstElementChild as HTMLElement;
  const titleEl = h('div', { class: 'dock-title' });
  const subEl = h('div', { class: 'dock-sub' });
  const infoEl = h(
    'div',
    { class: 'dock-info', role: 'button', tabindex: '0', title: '打开播放页' },
    coverBox,
    h('div', { class: 'dock-info-text' }, titleEl, subEl),
  );
  infoEl.addEventListener('click', () => ctx.onOpen());
  infoEl.addEventListener('keydown', (e: KeyboardEvent) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      ctx.onOpen();
    }
  });

  // Transport: [mode] [prev] [play] [next]
  const modeBtn = h('button', {
    type: 'button',
    class: 'icon-btn',
    title: '播放模式',
    'aria-label': '播放模式',
    onclick: () => {
      const cur = playModeEntry(latestState.settings?.playMode);
      const next = cur.next;
      void (async () => {
        try {
          await api.setPlayMode(next);
          await ctx.refresh();
        } catch (err) {
          ctx.toast(api.errorMessage(err));
        }
      })();
    },
  });
  const prevBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '上一集',
      'aria-label': '上一集',
      onclick: () => void ctx.playPrev().catch((err) => ctx.toast(api.errorMessage(err))),
    },
    icon('prev', 22),
  );
  const playIcon = icon('play', 22);
  const pauseIcon = icon('pause', 22);
  pauseIcon.style.display = 'none';
  const playBtn = h(
    'button',
    {
      type: 'button',
      class: 'dock-play-btn',
      title: '播放/暂停',
      'aria-label': '播放或暂停',
      onclick: () => void ctx.togglePlay().catch((err) => ctx.toast(api.errorMessage(err))),
    },
    playIcon,
    pauseIcon,
  );
  const nextBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '下一集',
      'aria-label': '下一集',
      onclick: () => void ctx.playNext().catch((err) => ctx.toast(api.errorMessage(err))),
    },
    icon('next', 22),
  );
  const transportEl = h('div', { class: 'dock-transport' }, modeBtn, prevBtn, playBtn, nextBtn);

  // Progress: range 0..1000 + time text
  const progressSlider = h('input', {
    type: 'range',
    min: '0',
    max: '1000',
    step: '1',
    value: '0',
    'aria-label': '播放进度',
  }) as HTMLInputElement;
  const timeEl = h('span', { class: 'dock-time', text: '0:00 / 0:00' });
  const durMsNow = () => ctx.engine.durationMs || (latestState.playing?.duration ? latestState.playing.duration * 1000 : 0);
  const renderDockTimes = (posMs: number, durMs: number) => {
    setText(timeEl, `${formatDuration(posMs / 1000)} / ${formatDuration(durMs / 1000)}`);
  };
  const seekBar = bindSeekSlider(progressSlider, (ms) => ctx.seekTo(ms), durMsNow, (previewMs) => {
    renderDockTimes(previewMs, durMsNow());
  });
  const progressEl = h('div', { class: 'dock-progress' }, progressSlider, timeEl);

  // Right actions
  const likeIconHolder = h('div', { style: 'display:flex' }, icon('heart', 19));
  const likeBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '喜欢',
      'aria-label': '喜欢',
      onclick: () => {
        const track = latestState.playing;
        if (!track) return;
        const next = !liked;
        liked = next;
        updateLikeIcon();
        void (async () => {
          try {
            await api.toggleLikeTrack(trackApiId(track), next);
          } catch (err) {
            liked = !next;
            updateLikeIcon();
            ctx.toast(api.errorMessage(err));
          }
        })();
      },
    },
    likeIconHolder,
  );
  const updateLikeIcon = () => {
    if (lastLikedRendered === liked) return;
    lastLikedRendered = liked;
    likeIconHolder.replaceChildren(icon(liked ? 'heartFill' : 'heart', 19));
    likeBtn.classList.toggle('active', liked);
    likeIconHolder.style.color = liked ? '#ff2d55' : '';
  };

  const downloadBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '下载当前集',
      'aria-label': '下载当前集',
      onclick: () => {
        if (latestState.playing) void downloadSingleTrack(ctx, latestState.playing);
      },
    },
    icon('download', 19),
  );

  const speedBtn = h('button', {
    type: 'button',
    class: 'dock-pill',
    title: '倍速',
    text: '1x',
    onclick: () => showSpeedSheet(ctx),
  });
  const effectBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '音效',
      'aria-label': '音效',
      onclick: () => showEffectSheet(ctx),
    },
    icon('tune', 19),
  );
  const sleepBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '定时关闭',
      'aria-label': '定时关闭',
      onclick: () => showSleepSheet(ctx),
    },
    icon('timer', 19),
  );
  const qualityBtn = h('button', {
    type: 'button',
    class: 'dock-pill',
    title: '音质',
    text: '自动',
    onclick: () => showQualitySheet(ctx),
  });

  const volIcon = icon('volume', 19);
  const volMuteIcon = icon('volumeMute', 19);
  volMuteIcon.style.display = 'none';
  const volBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '静音/恢复',
      'aria-label': '静音或恢复音量',
      onclick: () => {
        const curVol = latestState.volume ?? latestState.settings?.volume ?? 1;
        const target = curVol > 0.005 ? 0 : lastNonZeroVol || 0.8;
        ctx.engine.setVolume(target);
        void api
          .setVolume(target)
          .then(() => ctx.refresh())
          .catch((err) => ctx.toast(api.errorMessage(err)));
      },
    },
    volIcon,
    volMuteIcon,
  );
  const volSlider = h('input', {
    type: 'range',
    min: '0',
    max: '100',
    step: '1',
    value: '80',
    class: 'dock-vol',
    'aria-label': '音量',
  }) as HTMLInputElement;
  volSlider.addEventListener('input', () => {
    volDragging = true;
    const v = Number(volSlider.value) / 100;
    ctx.engine.setVolume(v);
    setRangeFill(volSlider);
    volIcon.style.display = v > 0.005 ? 'block' : 'none';
    volMuteIcon.style.display = v > 0.005 ? 'none' : 'block';
  });
  volSlider.addEventListener('change', () => {
    volDragging = false;
    const v = Number(volSlider.value) / 100;
    if (v > 0.05) lastNonZeroVol = v;
    void api
      .setVolume(v)
      .then(() => ctx.refresh())
      .catch((err) => ctx.toast(api.errorMessage(err)));
  });

  const queueBtn = h(
    'button',
    {
      type: 'button',
      class: 'icon-btn',
      title: '播放列表',
      'aria-label': '播放列表',
      onclick: () => {
        if (ctx.openPane) ctx.openPane('queue');
        else ctx.onOpen();
      },
    },
    icon('list', 20),
  );

  const actionsEl = h(
    'div',
    { class: 'dock-actions' },
    likeBtn,
    downloadBtn,
    speedBtn,
    effectBtn,
    sleepBtn,
    qualityBtn,
    h('div', { class: 'dock-vol-group' }, volBtn, volSlider),
    queueBtn,
  );

  const el = h(
    'div',
    { class: 'player-dock', style: { display: 'none' } },
    infoEl,
    transportEl,
    progressEl,
    actionsEl,
  );

  // Always-on lightweight 250ms tick keeps dock progress fresh regardless of overlay state.
  window.setInterval(() => {
    if (el.style.display === 'none') return;
    const pos = ctx.engine.positionMs;
    const dur = durMsNow();
    seekBar.tick(pos, dur);
    if (!seekBar.isDragging()) renderDockTimes(pos, dur);
  }, 250);

  return {
    el,
    update(state: UiState): void {
      latestState = state;
      const track = state.playing;
      if (!track) {
        if (el.style.display !== 'none') el.style.display = 'none';
        lastTrackId = '';
        lastCoverUrl = '';
        return;
      }
      if (el.style.display === 'none') el.style.display = '';

      if (track.id !== lastTrackId || (track.coverUrl || '') !== lastCoverUrl) {
        lastTrackId = track.id;
        lastCoverUrl = track.coverUrl || '';
        updateCover(coverWrap, track.coverUrl ?? null);
      }
      setText(titleEl, track.title || '未命名');
      const status = state.isBuffering ? '缓冲中' : state.isPlaying ? '播放中' : '已暂停';
      const subBase = track.artist || track.album || '';
      setText(subEl, subBase ? `${subBase} · ${status}` : status);

      if (lastIsPlaying !== state.isPlaying) {
        lastIsPlaying = state.isPlaying;
        playIcon.style.display = state.isPlaying ? 'none' : 'block';
        pauseIcon.style.display = state.isPlaying ? 'block' : 'none';
      }

      const mode = playModeEntry(state.settings?.playMode);
      modeBtn.title = `播放模式：${mode.label}`;
      modeBtn.setAttribute('aria-label', `播放模式：${mode.label}`);
      modeBtn.classList.toggle('active', mode.key !== 'list');
      const modeIconKey = mode.icon;
      if (modeBtn.dataset.modeIcon !== modeIconKey) {
        modeBtn.dataset.modeIcon = modeIconKey;
        modeBtn.replaceChildren(icon(modeIconKey, 19));
      }

      const spd = currentSpeedOf(state);
      setText(speedBtn, formatSpeedX(spd));
      speedBtn.classList.toggle('active', Math.abs(spd - 1) > 0.001);

      effectBtn.classList.toggle('active', Boolean(state.settings?.effect && state.settings.effect !== 'off'));
      sleepBtn.classList.toggle('active', state.sleepAtMillis != null || Boolean(state.sleepAtTrackEnd));
      sleepBtn.title = state.sleepAtMillis != null || state.sleepAtTrackEnd ? `定时关闭（${sleepBadgeText(state) ?? ''}）` : '定时关闭';
      setText(qualityBtn, qualityShort(state.settings?.quality));

      const hasTask = state.downloads?.some((d) => d.track && d.track.id === track.id);
      downloadBtn.classList.toggle('active', Boolean(hasTask));

      // Like state per track (cached per trackId on instance)
      const tid = track.id;
      if (tid !== likeLoadedTrackId) {
        likeLoadedTrackId = tid;
        const token = ++likeToken;
        liked = likedCache.get(tid) ?? false;
        lastLikedRendered = null;
        updateLikeIcon();
        api
          .isLikedTrack(trackApiId(track))
          .then((res) => {
            const val = Boolean(res);
            likedCache.set(tid, val);
            if (token !== likeToken || likeLoadedTrackId !== tid) return;
            liked = val;
            updateLikeIcon();
          })
          .catch(() => undefined);
      }

      // Volume sync when user is not dragging
      if (!volDragging) {
        const vol = Math.max(0, Math.min(1, state.volume ?? state.settings?.volume ?? 1));
        if (vol > 0.05) lastNonZeroVol = vol;
        volSlider.value = String(Math.round(vol * 100));
        setRangeFill(volSlider);
        volIcon.style.display = vol > 0.005 ? 'block' : 'none';
        volMuteIcon.style.display = vol > 0.005 ? 'none' : 'block';
      }

      const pos = ctx.engine.positionMs;
      const dur = durMsNow();
      seekBar.tick(pos, dur);
      if (!seekBar.isDragging()) renderDockTimes(pos, dur);
    },
  };
}

// ---------------------------------------------------------------------------
// Wide player overlay (.wide-player)
// ---------------------------------------------------------------------------

export function createPlayerUI(ctx: PlayerUiContext): {
  el: HTMLElement;
  open(): void;
  close(): void;
  isOpen(): boolean;
  update(state: UiState): void;
  openPane(pane: 'queue' | 'comments'): void;
} {
  let latestState = ctx.getState();
  let opened = false;
  let lastTrackId = '';
  let lastCoverUrl = '';
  let lastIsPlaying: boolean | null = null;
  let timer: number | null = null;

  // Like state shared via module cache
  let liked = false;
  let lastLikedRendered: boolean | null = null;
  let likeToken = 0;
  let likeTrackId = '';

  // Danmaku
  let dmInstance: CoverDanmaku | null = null;
  let dmActive = false;
  let dmLoadedTrackId = '';
  let lastDanmakuEnabled: boolean | null = null;
  const danmakuCache = new Map<string, unknown[]>();
  const danmakuInflight = new Set<string>();

  // Right pane state
  let activePane: PaneId = 'queue';
  let lastQueueRenderKey = '';
  let pendingQueueScroll = true;
  let lastKnownPlayingId: string | null = null;
  let queueLoadingAll = false;
  let commentTrackId = '';
  let commentSession: {
    trackId: string;
    wrap: HTMLElement;
    statusBox: HTMLElement;
    listEl: HTMLElement;
    footerEl: HTMLElement;
    page: number;
    totalPages: number;
    loading: boolean;
    loadedOnce: boolean;
    reqToken: number;
  } | null = null;
  let commentReqCounter = 0;

  const ensureDm = (): CoverDanmaku => {
    if (!dmInstance) dmInstance = new CoverDanmaku(canvas);
    return dmInstance;
  };

  // Top bar
  const closeBtn = h(
    'button',
    { type: 'button', class: 'icon-btn', title: '关闭播放页', 'aria-label': '关闭播放页', onclick: () => close() },
    icon('chevronDown', 26),
  );
  const albumBtn = h(
    'button',
    {
      type: 'button',
      class: 'btn btn-secondary',
      style: 'min-height:34px;padding:7px 14px;font-size:13px',
      onclick: () => openAlbumPage(),
    },
    icon('headphones', 16),
    h('span', { text: '查看专辑' }),
  );

  // Left pane
  const coverEl = coverImg(null);
  const canvas = h('canvas', { class: 'wp-danmaku' });
  const sleepBadge = h('button', {
    type: 'button',
    class: 'sleep-badge',
    style: { display: 'none' },
    title: '定时关闭',
    onclick: (e: Event) => {
      e.stopPropagation();
      showSleepSheet(ctx);
    },
  });
  const coverWrap = h('div', { class: 'wp-cover-wrap' }, coverEl, canvas, sleepBadge);

  const openAlbumPage = () => {
    const track = latestState.playing;
    if (!track?.albumKey) return;
    const albumId = track.albumKey;
    const albumTitle = track.album || undefined;
    close();
    ctx.openAlbum(albumId, albumTitle);
  };

  const titleEl = h('div', { class: 'wp-title', role: 'button', tabindex: '0' });
  titleEl.addEventListener('click', openAlbumPage);
  titleEl.addEventListener('keydown', (e: KeyboardEvent) => {
    if (e.key === 'Enter') openAlbumPage();
  });
  const artistEl = h('div', { class: 'wp-artist' });

  const wpSlider = h('input', {
    type: 'range',
    min: '0',
    max: '1000',
    step: '1',
    value: '0',
    'aria-label': '播放进度',
  }) as HTMLInputElement;
  const wpCurTime = h('span', { text: '0:00' });
  const wpDurTime = h('span', { text: '0:00' });
  const wpDurMs = () => ctx.engine.durationMs || (latestState.playing?.duration ? latestState.playing.duration * 1000 : 0);
  const wpSeek = bindSeekSlider(wpSlider, (ms) => ctx.seekTo(ms), wpDurMs, (posMs) => {
    setText(wpCurTime, formatDuration(posMs / 1000));
    setText(wpDurTime, formatDuration(wpDurMs() / 1000));
  });
  const progressBox = h(
    'div',
    { class: 'wp-progress' },
    wpSlider,
    h('div', { class: 'wp-times' }, wpCurTime, wpDurTime),
  );

  const mainPlayIcon = icon('play', 32);
  const mainPauseIcon = icon('pause', 32);
  mainPauseIcon.style.display = 'none';
  const transportRow = h(
    'div',
    { class: 'wp-transport' },
    h(
      'button',
      {
        type: 'button',
        class: 'icon-btn transport-btn',
        title: '上一集',
        'aria-label': '上一集',
        onclick: () => void ctx.playPrev().catch((err) => ctx.toast(api.errorMessage(err))),
      },
      icon('prev', 30),
    ),
    h(
      'button',
      {
        type: 'button',
        class: 'play-main-btn',
        title: '播放/暂停（空格）',
        'aria-label': '播放或暂停',
        onclick: () => void ctx.togglePlay().catch((err) => ctx.toast(api.errorMessage(err))),
      },
      mainPlayIcon,
      mainPauseIcon,
    ),
    h(
      'button',
      {
        type: 'button',
        class: 'icon-btn transport-btn',
        title: '下一集',
        'aria-label': '下一集',
        onclick: () => void ctx.playNext().catch((err) => ctx.toast(api.errorMessage(err))),
      },
      icon('next', 30),
    ),
  );

  // Quick action buttons
  const buildQuick = (label: string, iconEl: SVGElement | HTMLElement, onClick: () => void) => {
    const labelEl = h('span', { text: label });
    const iconHolder = h('span', { style: 'display:inline-flex' }, iconEl);
    const btn = h(
      'button',
      { type: 'button', class: 'wp-quick-btn', onclick: onClick },
      iconHolder,
      labelEl,
    );
    return { btn, labelEl, iconHolder };
  };

  const likeQuick = buildQuick('喜欢', icon('heart', 17), () => void toggleLike());
  const quickSpeed = buildQuick('倍速', icon('speed', 17), () => showSpeedSheet(ctx));
  const quickEffect = buildQuick('音效', icon('tune', 17), () => showEffectSheet(ctx));
  const quickSleep = buildQuick('定时', icon('timer', 17), () => showSleepSheet(ctx));
  const quickQuality = buildQuick('音质', icon('headphones', 17), () => showQualitySheet(ctx));
  const quickDanmaku = buildQuick('弹幕', icon('danmaku', 17), () => {
    void (async () => {
      try {
        await api.setDanmaku(!latestState.settings.danmaku);
        await ctx.refresh();
      } catch (err) {
        ctx.toast(api.errorMessage(err));
      }
    })();
  });
  const quickBookmark = buildQuick('书签', icon('bookmark', 17), () => {
    const track = latestState.playing;
    if (!track) return;
    void (async () => {
      try {
        await api.addBookmark(trackApiId(track));
        ctx.toast('已加入书签');
      } catch (err) {
        ctx.toast(api.errorMessage(err));
      }
    })();
  });
  const quickDownload = buildQuick('下载', icon('download', 17), () => {
    if (latestState.playing) showDownloadScopeSheet(ctx, latestState.playing);
  });

  const quickRow = h(
    'div',
    { class: 'wp-quick' },
    quickSpeed.btn,
    quickEffect.btn,
    quickSleep.btn,
    quickQuality.btn,
    quickDanmaku.btn,
    likeQuick.btn,
    quickBookmark.btn,
    quickDownload.btn,
  );

  // Right pane tabs
  const queueTabBtn = h('button', {
    type: 'button',
    class: 'wp-pane-tab selected active',
    text: '播放列表',
    onclick: () => switchPane('queue'),
  });
  const commentTabBtn = h('button', {
    type: 'button',
    class: 'wp-pane-tab',
    text: '评论',
    onclick: () => switchPane('comments'),
  });
  const paneBody = h('div', { class: 'wp-pane-body' });
  const rightPane = h('div', { class: 'wp-right' }, h('div', { class: 'wp-tabs' }, queueTabBtn, commentTabBtn), paneBody);

  const el = h(
    'section',
    { class: 'wide-player', style: { display: 'none' }, 'aria-label': '播放页' },
    h(
      'div',
      { class: 'wp-top' },
      h('div', { class: 'wp-top-left' }, closeBtn, h('span', { class: 'wp-top-title', text: '正在播放' })),
      h('div', { class: 'wp-top-actions' }, albumBtn),
    ),
    h('div', { class: 'wp-body' }, h('div', { class: 'wp-left' }, coverWrap, titleEl, artistEl, progressBox, transportRow, quickRow), rightPane),
  );

  // Keyboard shortcuts: Space / ArrowLeft / ArrowRight only when open and no modal above.
  window.addEventListener('keydown', (e: KeyboardEvent) => {
    if (!opened || hasOpenModal()) return;
    const target = e.target as HTMLElement | null;
    if (
      target &&
      (target.tagName === 'INPUT' ||
        target.tagName === 'TEXTAREA' ||
        target.tagName === 'SELECT' ||
        target.isContentEditable)
    ) {
      return;
    }
    if (e.key === ' ' || e.code === 'Space') {
      e.preventDefault();
      if (!e.repeat) void ctx.togglePlay().catch((err) => ctx.toast(api.errorMessage(err)));
    } else if (e.key === 'ArrowLeft') {
      e.preventDefault();
      ctx.seekTo(Math.max(0, ctx.engine.positionMs - 5000));
    } else if (e.key === 'ArrowRight') {
      e.preventDefault();
      ctx.seekTo(ctx.engine.positionMs + 5000);
    }
  });

  // -------------------------------------------------------------------------
  // Like & danmaku helpers
  // -------------------------------------------------------------------------

  function updateLikeQuickUI(): void {
    if (lastLikedRendered === liked) return;
    lastLikedRendered = liked;
    likeQuick.iconHolder.replaceChildren(icon(liked ? 'heartFill' : 'heart', 17));
    likeQuick.btn.classList.toggle('active', liked);
    likeQuick.iconHolder.style.color = liked ? '#ff2d55' : '';
  }

  async function toggleLike(): Promise<void> {
    const track = latestState.playing;
    if (!track) return;
    const tid = track.id;
    const next = !liked;
    liked = next;
    likedCache.set(tid, next);
    updateLikeQuickUI();
    try {
      await api.toggleLikeTrack(trackApiId(track), next);
    } catch (err) {
      liked = !next;
      likedCache.set(tid, liked);
      updateLikeQuickUI();
      ctx.toast(api.errorMessage(err));
    }
  }

  function parseDanmakuList(raw: unknown): unknown[] {
    let list: unknown = raw;
    if (isRec(raw)) {
      list = raw.list ?? raw.danmakus ?? raw.items;
      if (!Array.isArray(list) && isRec(raw.data)) {
        const d = raw.data;
        list = d.list ?? d.danmakus ?? d.items;
      } else if (!Array.isArray(list) && Array.isArray(raw.data)) {
        list = raw.data;
      }
    }
    if (!Array.isArray(list)) return [];
    return list.map((it) => {
      if (isRec(it)) {
        const str = String(it.text ?? it.content ?? it.message ?? '');
        return Object.assign({}, it, { text: str, content: str });
      }
      const str = String(it ?? '');
      return { text: str, content: str };
    });
  }

  async function loadDanmakuFor(track: Track): Promise<void> {
    const key = track.id;
    const applyItems = (items: unknown[]) => {
      if (!opened || latestState.playing?.id !== key || !latestState.settings.danmaku) return;
      try {
        ensureDm().setItems(items as Parameters<CoverDanmaku['setItems']>[0]);
      } catch {
        // ignore renderer errors
      }
    };

    if (danmakuCache.has(key)) {
      applyItems(danmakuCache.get(key)!);
      return;
    }
    if (danmakuInflight.has(key)) return;
    danmakuInflight.add(key);
    try {
      const raw = await api.danmaku(trackApiId(track));
      const items = parseDanmakuList(raw);
      if (danmakuCache.size > 40) {
        const oldest = danmakuCache.keys().next().value;
        if (oldest !== undefined) danmakuCache.delete(oldest);
      }
      danmakuCache.set(key, items);
      applyItems(items);
    } catch {
      danmakuCache.set(key, []);
    } finally {
      danmakuInflight.delete(key);
    }
  }

  function syncDanmaku(): void {
    const track = latestState.playing;
    const enabled = opened && Boolean(latestState.settings.danmaku) && Boolean(track);
    if (!enabled || !track) {
      if (dmInstance) {
        if (dmActive) {
          try {
            dmInstance.stop();
          } catch {
            // ignore
          }
          dmActive = false;
        }
        try {
          dmInstance.clear();
        } catch {
          // ignore
        }
      }
      dmLoadedTrackId = '';
      return;
    }

    if (dmLoadedTrackId !== track.id) {
      dmLoadedTrackId = track.id;
      try {
        const dm = ensureDm();
        dm.clear();
        if (!dmActive) {
          dm.start(() => ({ positionMs: ctx.engine.positionMs, playing: latestState.isPlaying }));
          dmActive = true;
        }
      } catch {
        // canvas unavailable
      }
      void loadDanmakuFor(track);
    }
  }

  // -------------------------------------------------------------------------
  // Right pane rendering (rebuilt only on pane/track/queue-index changes)
  // -------------------------------------------------------------------------

  function updateTabsUI(): void {
    const qSel = activePane === 'queue';
    queueTabBtn.classList.toggle('selected', qSel);
    queueTabBtn.classList.toggle('active', qSel);
    commentTabBtn.classList.toggle('selected', !qSel);
    commentTabBtn.classList.toggle('active', !qSel);
  }

  function queueRenderKey(state: UiState): string {
    const ids = state.queue.map((t) => t.id).join(',');
    return `${state.queue.length}|${state.queueIndex}|${state.queueAllTotal}|${state.settings?.playMode}|${ids}`;
  }

  function renderQueuePane(force = false): void {
    const state = ctx.getState();
    latestState = state;
    const key = queueRenderKey(state);
    if (!force && key === lastQueueRenderKey) return;
    lastQueueRenderKey = key;

    const total = Math.max(state.queue.length, state.queueAllTotal || 0);
    const headChildren: (HTMLElement | null)[] = [
      h('span', { class: 'wp-queue-count', text: `共 ${total} 集` }),
    ];
    if ((state.queueAllTotal || 0) > state.queue.length) {
      const loadBtn = h('button', {
        type: 'button',
        class: 'btn btn-tonal',
        style: 'min-height:30px;padding:5px 12px;font-size:12px',
        text: queueLoadingAll ? '加载中…' : '加载全部集数',
        onclick: () => {
          if (queueLoadingAll) return;
          void (async () => {
            queueLoadingAll = true;
            renderQueuePane(true);
            try {
              await api.loadMoreQueue();
              await ctx.refresh();
            } catch (err) {
              ctx.toast(api.errorMessage(err));
            } finally {
              queueLoadingAll = false;
              renderQueuePane(true);
            }
          })();
        },
      }) as HTMLButtonElement;
      loadBtn.disabled = queueLoadingAll;
      headChildren.push(loadBtn);
    }

    const modeRow = chipGroup(
      [
        { value: 'list' as PlayModeKey, label: '列表循环' },
        { value: 'single' as PlayModeKey, label: '单曲循环' },
        { value: 'random' as PlayModeKey, label: '随机播放' },
      ],
      normalizePlayMode(state.settings?.playMode),
      (v) => {
        api
          .setPlayMode(v)
          .then(() => ctx.refresh())
          .catch((err) => ctx.toast(api.errorMessage(err)));
      },
    );

    const listEl = h('div', { class: 'wp-list' });
    if (state.queue.length === 0) {
      listEl.appendChild(emptyBlock('播放列表为空'));
    } else {
      state.queue.forEach((t, i) => {
        const ord = t.orderNo ?? t.episode ?? i + 1;
        listEl.appendChild(
          trackRow(
            { ...t, orderNo: ord },
            {
              index: i,
              playing: i === state.queueIndex,
              showDownload: true,
              onDownload: () => void downloadSingleTrack(ctx, t),
              onClick: () => void ctx.playIndex(i).catch((err) => ctx.toast(api.errorMessage(err))),
            },
          ),
        );
      });
    }

    paneBody.replaceChildren(h('div', { class: 'wp-queue-head' }, ...headChildren), h('div', { class: 'wp-mode-row' }, modeRow), listEl);
    if (pendingQueueScroll && state.queue.some((t, i) => i === state.queueIndex)) {
      const curRow = listEl.querySelector('.track-row.playing');
      if (curRow) {
        curRow.scrollIntoView({ block: 'center' });
        pendingQueueScroll = false;
      }
    }
  }

  function renderCommentSessionFooter(session: NonNullable<typeof commentSession>): void {
    session.footerEl.replaceChildren();
    if (session.totalPages > session.page) {
      const btn = h('button', {
        type: 'button',
        class: 'btn btn-secondary btn-block',
        text: session.loading ? '加载中…' : `加载更多（${session.page}/${session.totalPages}）`,
        style: 'min-height:34px;font-size:13px',
        onclick: () => void loadMoreComments(session, session.page + 1),
      }) as HTMLButtonElement;
      btn.disabled = session.loading;
      session.footerEl.appendChild(btn);
    } else if (session.loadedOnce && session.listEl.children.length > 0) {
      session.footerEl.appendChild(h('div', { class: 'comments-end', text: '已加载全部评论' }));
    }
  }

  async function loadMoreComments(
    session: NonNullable<typeof commentSession>,
    targetPage: number,
  ): Promise<void> {
    if (session.loading || session !== commentSession) return;
    session.loading = true;
    if (!session.loadedOnce) session.statusBox.replaceChildren(loadingBlock('加载中…'));
    renderCommentSessionFooter(session);
    try {
      const track = latestState.playing;
      if (!track || track.id !== session.trackId) return;
      const res = await api.trackComments(track.number || track.id, targetPage);
      if (session !== commentSession || latestState.playing?.id !== session.trackId) return;

      const items = Array.isArray(res?.comments) ? res.comments : [];
      session.page = Number(res?.page) || targetPage;
      session.totalPages = Math.max(session.page, Number(res?.totalPages) || 1);
      if (!session.loadedOnce) session.listEl.replaceChildren();
      for (const c of items) session.listEl.appendChild(buildCommentItem(c, 0));
      session.loadedOnce = true;
      session.statusBox.replaceChildren();
      if (session.listEl.children.length === 0) {
        session.statusBox.replaceChildren(emptyBlock('暂无评论'));
      }
    } catch (err) {
      if (!session.loadedOnce) {
        session.statusBox.replaceChildren(
          emptyBlock(`加载失败：${api.errorMessage(err)}`),
          h(
            'div',
            { style: 'text-align:center' },
            h('button', {
              type: 'button',
              class: 'btn btn-tonal',
              text: '重试',
              onclick: () => void loadMoreComments(session, 1),
            }),
          ),
        );
      } else {
        ctx.toast(api.errorMessage(err));
      }
    } finally {
      if (session === commentSession) {
        session.loading = false;
        renderCommentSessionFooter(session);
      }
    }
  }

  function mountCommentsPane(forceReload: boolean): void {
    const track = latestState.playing;
    const tid = track?.id ?? '';
    if (!forceReload && commentSession && commentSession.trackId === tid) {
      if (paneBody.firstElementChild !== commentSession.wrap) paneBody.replaceChildren(commentSession.wrap);
      return;
    }

    const wrap = h('div', { class: 'comments-wrap' });
    const statusBox = h('div');
    const listEl = h('div', { class: 'comments-list' });
    const footerEl = h('div', { class: 'comments-footer' });
    wrap.append(statusBox, listEl, footerEl);

    const session = {
      trackId: tid,
      wrap,
      statusBox,
      listEl,
      footerEl,
      page: 1,
      totalPages: 1,
      loading: false,
      loadedOnce: false,
      reqToken: ++commentReqCounter,
    };
    commentSession = session;
    commentTrackId = tid;
    paneBody.replaceChildren(wrap);

    if (!track) {
      statusBox.replaceChildren(emptyBlock('暂无评论'));
      return;
    }
    void loadMoreComments(session, 1);
  }

  function renderActivePane(force = false): void {
    updateTabsUI();
    if (activePane === 'queue') {
      renderQueuePane(force);
    } else {
      mountCommentsPane(force);
    }
  }

  function switchPane(pane: PaneId): void {
    const changed = activePane !== pane;
    activePane = pane;
    if (pane === 'queue' && changed) pendingQueueScroll = true;
    updateTabsUI();
    if (pane === 'queue') {
      renderQueuePane(changed || paneBody.childNodes.length === 0);
    } else {
      mountCommentsPane(changed);
    }
  }

  // -------------------------------------------------------------------------
  // Lifecycle & incremental updates
  // -------------------------------------------------------------------------

  function tickProgressAndBadge(): void {
    const pos = ctx.engine.positionMs;
    const dur = wpDurMs();
    wpSeek.tick(pos, dur);
    if (!wpSeek.isDragging()) {
      setText(wpCurTime, formatDuration(pos / 1000));
      setText(wpDurTime, formatDuration(dur / 1000));
    }
    updateSleepBadge();
  }

  function updateSleepBadge(): void {
    const text = sleepBadgeText(latestState);
    if (text == null) {
      if (sleepBadge.style.display !== 'none') sleepBadge.style.display = 'none';
      return;
    }
    if (sleepBadge.style.display === 'none') sleepBadge.style.display = 'inline-flex';
    setText(sleepBadge, text);
  }

  function open(): void {
    if (opened) {
      el.style.display = 'flex';
      return;
    }
    opened = true;
    el.style.display = 'flex';
    dmLoadedTrackId = '';
    lastQueueRenderKey = '';
    update(latestState);
    if (paneBody.childNodes.length === 0) renderActivePane(true);
    tickProgressAndBadge();
    if (timer === null) timer = window.setInterval(tickProgressAndBadge, 250);
    syncDanmaku();
  }

  function close(): void {
    if (!opened) return;
    opened = false;
    el.style.display = 'none';
    if (timer !== null) {
      window.clearInterval(timer);
      timer = null;
    }
    syncDanmaku();
  }

  function openPane(pane: PaneId): void {
    if (!opened) open();
    switchPane(pane);
  }

  function update(state: UiState): void {
      const prevDanmakuEnabled = lastDanmakuEnabled;
      latestState = state;
      const curPlayingId = state.playing?.id || null;
      if (curPlayingId !== lastKnownPlayingId) {
        pendingQueueScroll = true;
        lastKnownPlayingId = curPlayingId;
      }
      const track = state.playing;
      lastDanmakuEnabled = Boolean(state.settings?.danmaku);

      if (!track) {
        lastTrackId = '';
        setText(titleEl, '暂无播放');
        setText(artistEl, '');
        updateCover(coverEl, null);
        titleEl.classList.remove('clickable');
        albumBtn.style.display = 'none';
        if (likeTrackId !== '') {
          likeTrackId = '';
          liked = false;
          updateLikeQuickUI();
        }
      } else {
        if (track.id !== lastTrackId || (track.coverUrl || '') !== lastCoverUrl) {
          lastTrackId = track.id;
          lastCoverUrl = track.coverUrl || '';
          updateCover(coverEl, track.coverUrl ?? null);
        }
        setText(titleEl, track.title || '未命名');
        const sub = [track.artist, track.album && track.album !== track.artist ? track.album : '']
          .filter(Boolean)
          .join(' · ');
        setText(artistEl, sub);
        titleEl.classList.toggle('clickable', Boolean(track.albumKey));
        titleEl.title = track.albumKey ? '查看所属专辑' : '';
        albumBtn.style.display = track.albumKey ? '' : 'none';

        if (track.id !== likeTrackId) {
          likeTrackId = track.id;
          const token = ++likeToken;
          liked = likedCache.get(track.id) ?? false;
          lastLikedRendered = null;
          updateLikeQuickUI();
          api
            .isLikedTrack(trackApiId(track))
            .then((res) => {
              const val = Boolean(res);
              likedCache.set(track.id, val);
              if (token !== likeToken || likeTrackId !== track.id) return;
              liked = val;
              updateLikeQuickUI();
            })
            .catch(() => undefined);
        }
      }

      if (lastIsPlaying !== state.isPlaying) {
        lastIsPlaying = state.isPlaying;
        mainPlayIcon.style.display = state.isPlaying ? 'none' : 'block';
        mainPauseIcon.style.display = state.isPlaying ? 'block' : 'none';
      }

      quickSpeed.btn.classList.toggle('active', Math.abs(currentSpeedOf(state) - 1) > 0.001);
      quickSpeed.btn.title = `倍速 ${formatSpeedX(currentSpeedOf(state))}`;
      quickEffect.btn.classList.toggle('active', Boolean(state.settings?.effect && state.settings.effect !== 'off'));
      const sleepOn = state.sleepAtMillis != null || Boolean(state.sleepAtTrackEnd);
      quickSleep.btn.classList.toggle('active', sleepOn);
      setText(quickSleep.labelEl, state.sleepAtTrackEnd ? '播完停' : state.sleepAtMillis != null ? '已定时' : '定时');
      quickQuality.btn.classList.toggle('active', (state.settings?.quality || 'auto') !== 'auto');
      quickDanmaku.btn.classList.toggle('active', Boolean(state.settings?.danmaku));
      const dlDone = track ? state.downloads?.some((d) => d.track && d.track.id === track.id && d.state === 'DONE') : false;
      quickDownload.btn.classList.toggle('active', Boolean(dlDone));

      updateSleepBadge();
      tickProgressAndBadge();

      if (opened) {
        if (prevDanmakuEnabled !== lastDanmakuEnabled || (track?.id ?? '') !== dmLoadedTrackId) {
          syncDanmaku();
        }
        if (activePane === 'queue') {
          renderQueuePane(false);
        } else if (activePane === 'comments' && (track?.id ?? '') !== commentTrackId) {
          mountCommentsPane(true);
        }
      } else {
        // Keep queue key cache invalidated so next open renders fresh.
        pendingQueueScroll = true;
        lastQueueRenderKey = '';
      }
  }

  update(latestState);

  return {
    el,
    open,
    close,
    isOpen: () => opened,
    openPane,
    update,
  };
}
