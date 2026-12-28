import './style.css';
import * as api from './api';
import type { NavTarget, PageContext, PageHandle, PlayStart, Track, UiState } from './types';
import { h, icon, toast, showSheet, hasOpenModal } from './components';
import { createMiniPlayer, createPlayerUI } from './player_ui';
import { AudioEngine } from './audio/engine';
import { computeSkipTarget, shouldSkipOutro } from './audio/skip';
import { renderDiscoverPage } from './pages/discover';
import { renderAlbumPage } from './pages/album';
import { renderListeningPage } from './pages/listening';
import { renderDownloadsPage } from './pages/downloads';
import { renderSettingsPage } from './pages/settings';
import { renderUserPage } from './pages/user';

type RootTab = 'home' | 'listening' | 'downloads' | 'settings';

function defaultState(): UiState {
  return {
    accounts: [],
    activeAccountId: null,
    primaryAccountId: null,
    activeIdentity: '',
    quotaRemaining: null,
    quotaNewDevice: false,
    settings: {
      themeMode: 'system', seedColor: 0x0a84ff, quality: 'auto', speed: 1, volume: 1,
      effect: 'off', effectStrength: 50, skipTrim: false, skipMode: 'smart', introSeconds: 15,
      outroSeconds: 15, danmaku: true, playMode: 'list', autoClaim: true,
      pauseDownloadWithPlayback: false, continueDownloadAfterSleep: true, historySync: true,
      listeningTabOrder: ['history', 'favorites', 'updates', 'subscriptions', 'bookmarks'],
    },
    downloadOptions: {
      albumFolder: true, nameTemplate: '{order:4}-{title}', parallelism: 2, format: 'original',
      mp3Bitrate: 96, embedTags: true, embedCover: true, downloadCover: false, absMetadata: false,
      folderPath: '', defaultDir: '',
    },
    downloads: [],
    downloadsTotalBytes: 0,
    history: [],
    playing: null,
    resumePositionMs: 0,
    queue: [],
    queueIndex: -1,
    queueAllTotal: 0,
    queueLoadedRange: null,
    isPlaying: false,
    isBuffering: false,
    speed: 1,
    volume: 1,
    sleepAtMillis: null,
    sleepAtTrackEnd: false,
    message: null,
    appVersion: '0.1.0',
  };
}

const appEl = document.getElementById('app')!;
appEl.className = 'app-frame';

// XMPlus desktop composition: Column[ Expanded(navigator with NavigationRail + AppHeader + Stack), bottom dock ].
const appBody = h('div', { class: 'app-body' });
const rail = h('aside', { class: 'nav-rail' });
const centerCol = h('div', { class: 'shell-center' });
const topBar = h('header', { class: 'top-bar' });
const mainView = h('main', { class: 'main-view' });
centerCol.appendChild(topBar);
centerCol.appendChild(mainView);
appBody.appendChild(rail);
appBody.appendChild(centerCol);
appEl.appendChild(appBody);

const rootSlot = h('div', { class: 'root-slots', style: 'flex:1;min-height:0;position:relative' });
const detailSlot = h('div', { class: 'detail-slot', style: 'flex:1;min-height:0;position:relative;display:none;flex-direction:column;overflow:hidden' });
mainView.appendChild(rootSlot);
mainView.appendChild(detailSlot);

let state: UiState = defaultState();
let stack: NavTarget[] = [{ name: 'tab', tab: 'home' }];
let refreshInFlight = false;
let lastToastMessage = '';
let loadedTrackId: string | null = null;
let hasLoadedAudio = false;
let outroSkipMs = 0;
let outroTriggeredTrack = '';
let currentResumeMs = 0;
let appliedSpeed = -1;
let appliedVolume = -1;
let appliedEffectKey = '';

interface RootEntry {
  wrapper: HTMLElement;
  handle: PageHandle;
}
const rootEntries = new Map<RootTab, RootEntry>();
let currentDetail: PageHandle | null = null;

async function reportPlaybackState(playing: boolean, buffering = false) {
  try {
    await api.reportPlayback({
      playing,
      buffering,
      positionMs: Math.round(engine.positionMs || currentResumeMs || 0),
      trackId: state.playing?.id ?? '',
      track: state.playing,
    });
  } catch (e) {
    console.warn('reportPlayback failed', e);
  }
}

const engine = new AudioEngine({
  onPlay: () => {
    state.isPlaying = true;
    void reportPlaybackState(true);
    renderChrome();
  },
  onPause: () => {
    state.isPlaying = false;
    void reportPlaybackState(false);
    renderChrome();
  },
  onEnded: () => { void advanceTrack(); },
  onTimeUpdate: (posMs, durMs) => {
    state.isPlaying = engine.isPlaying;
    if (outroSkipMs > 0 && durMs > 0 && state.playing) {
      if (shouldSkipOutro(posMs, durMs, outroSkipMs) && outroTriggeredTrack !== state.playing.id) {
        outroTriggeredTrack = state.playing.id;
        void advanceTrack();
        return;
      }
    }
  },
  onError: (msg) => {
    state.isPlaying = false;
    toast(msg);
    void reportPlaybackState(false);
  },
  onBuffering: (b) => {
    state.isBuffering = b;
    renderChrome();
  },
  onMediaAction: (action, seekMs) => {
    if (action === 'play') void togglePlay();
    else if (action === 'pause') engine.pause();
    else if (action === 'previoustrack') void stepPrev();
    else if (action === 'nexttrack') void stepNext();
    else if (action === 'seekto' && typeof seekMs === 'number') engine.seekTo(seekMs);
  },
});

async function startPlayStart(start: PlayStart | null) {
  if (!start) return;
  state.playing = start.track;
  loadedTrackId = start.track.id;
  hasLoadedAudio = false;
  const decision = computeSkipTarget({
    durationMs: Math.round(start.track.duration * 1000),
    enabled: state.settings.skipTrim,
    mode: state.settings.skipMode,
    introSkipSeconds: state.settings.introSeconds,
    outroSkipSeconds: state.settings.outroSeconds,
    resumePositionMs: start.startPositionMs,
  });
  outroSkipMs = decision.outroSkipMs;
  outroTriggeredTrack = '';
  const startMs = start.startPositionMs > 0 ? start.startPositionMs : decision.startPositionMs;
  currentResumeMs = startMs;
  engine.updateMediaSession({
    title: start.track.title,
    artist: start.track.artist || start.track.album,
    album: start.track.album,
    artworkUrl: start.track.coverUrl || undefined,
  });
  engine.setSpeed(state.settings.speed || state.speed || 1);
  engine.setVolume(state.settings.volume ?? state.volume ?? 1);
  engine.setEffect(state.settings.effect || 'off', state.settings.effectStrength ?? 50);
  appliedSpeed = state.settings.speed || state.speed || 1;
  appliedVolume = state.settings.volume ?? state.volume ?? 1;
  appliedEffectKey = (state.settings.effect || 'off') + ':' + String(state.settings.effectStrength ?? 50);
  await engine.setSource(start.url, startMs, false);
  hasLoadedAudio = true;
  try {
    await engine.play();
  } catch (e) {
    toast(api.errorMessage(e));
  }
  renderChrome();
  void refresh();
}

async function advanceTrack(): Promise<void> {
  try {
    const next = await api.onTrackEnded();
    await startPlayStart(next);
  } catch (e) {
    toast(api.errorMessage(e));
  }
}

async function stepNext(): Promise<void> {
  try {
    const next = await api.stepQueue(1);
    await startPlayStart(next);
  } catch (e) {
    toast(api.errorMessage(e));
  }
}

async function stepPrev(): Promise<void> {
  try {
    if (engine.positionMs > 3000) { engine.seekTo(0); return; }
    const prev = await api.stepQueue(-1);
    await startPlayStart(prev);
  } catch (e) {
    toast(api.errorMessage(e));
  }
}

async function togglePlay(): Promise<void> {
  if (state.playing && loadedTrackId === state.playing.id && hasLoadedAudio) {
    if (engine.isPlaying) engine.pause();
    else await engine.play().catch((e) => toast(api.errorMessage(e)));
    renderChrome();
    return;
  }
  const target = state.playing;
  const queue = state.queue.length > 0 ? state.queue : (target ? [target] : []);
  if (queue.length === 0) return;
  let idx = target ? queue.findIndex((t) => t.id === target.id) : 0;
  if (idx < 0) idx = 0;
  const resume = target && target.id === state.playing?.id ? (state.resumePositionMs || currentResumeMs || 0) : 0;
  try {
    const start = await api.playQueue(queue, idx, resume);
    await startPlayStart(start);
  } catch (e) {
    toast(api.errorMessage(e));
  }
}

async function playTracks(tracks: Track[], index: number, resumePositionMs = 0): Promise<void> {
  try {
    if (tracks.length === 0 || index < 0 || index >= tracks.length) return;
    const target = tracks[index];
    // Cross-album list (history / search / mixed feed): never use the feed itself as queue.
    const firstAlbum = tracks[0]?.albumKey || '';
    const mixed = tracks.some((t) => (t.albumKey || '') !== firstAlbum);
    if (target.albumKey && (mixed || tracks.length === 1)) {
      await playInAlbumTrack(target, resumePositionMs);
      return;
    }
    const start = await api.playQueue(tracks, index, resumePositionMs);
    await startPlayStart(start);
  } catch (e) {
    toast(api.errorMessage(e));
  }
}

async function playInAlbumTrack(track: Track, resumePositionMs = 0): Promise<void> {
  try {
    const start = await api.playInAlbumApi(track, resumePositionMs);
    await startPlayStart(start);
  } catch (e) {
    toast(api.errorMessage(e));
  }
}

async function playIndex(index: number): Promise<void> {
  const q = state.queue;
  if (index < 0 || index >= q.length) return;
  await playTracks(q, index, 0);
}

async function playSingle(track: Track): Promise<void> {
  const idx = state.queue.findIndex((t) => t.id === track.id);
  if (idx >= 0) await playTracks(state.queue, idx, 0);
  else await playTracks([track], 0, 0);
}

async function refresh(): Promise<void> {
  if (refreshInFlight) return;
  refreshInFlight = true;
  try {
    const prevForcePause = state.forcePauseSeq ?? 0;
    state = await api.getState();
    applyTheme();
    if ((state.forcePauseSeq ?? 0) !== prevForcePause && (state.forcePauseSeq ?? 0) !== 0) {
      engine.pause();
    }
    if (state.message && state.message !== lastToastMessage) {
      lastToastMessage = state.message;
      toast(state.message);
    }
    // Sync external changes to speed/effect/volume (deduped so polling never churns worklet)
    const nextSpeed = state.speed || state.settings.speed || 1;
    if (nextSpeed !== appliedSpeed) { appliedSpeed = nextSpeed; engine.setSpeed(nextSpeed); }
    const nextVol = state.volume ?? state.settings.volume ?? 1;
    if (nextVol !== appliedVolume) { appliedVolume = nextVol; engine.setVolume(nextVol); }
    const effKey = (state.settings.effect || 'off') + ':' + String(state.settings.effectStrength ?? 50);
    if (effKey !== appliedEffectKey) { appliedEffectKey = effKey; engine.setEffect(state.settings.effect || 'off', state.settings.effectStrength ?? 50); }
    renderChrome();
  } catch (e) {
    console.warn('refresh failed', e);
  } finally {
    refreshInFlight = false;
  }
}

function applyTheme() {
  const mode = state.settings.themeMode || 'system';
  const dark = mode === 'dark' || (mode === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  document.documentElement.style.colorScheme = dark ? 'dark' : 'light';
  const seed = state.settings.seedColor;
  if (typeof seed === 'number' && seed !== 0) {
    const hex = '#' + ((seed & 0xffffff) >>> 0).toString(16).padStart(6, '0');
    document.documentElement.style.setProperty('--primary', hex);
  }
}

const ctx: PageContext = {
  getState: () => state,
  refresh: async () => { await refresh(); renderChrome(); },
  navigate,
  back: goBack,
  playTracks: async (tracks, index, resumePositionMs) => playTracks(tracks, index, resumePositionMs ?? 0),
  playSingle,
  playInAlbum: playInAlbumTrack,
  downloadTracks: async (tracks, quality) => { await api.downloadTracks(tracks, quality); await refresh(); },
  downloadAlbum: async (albumId, from, to) => { await api.downloadAlbum(albumId, from, to); await refresh(); },
  togglePlay,
  openPlayer: () => openPlayer(),
  toast,
};

function createRootEntry(tab: RootTab): RootEntry {
  let handle: PageHandle;
  if (tab === 'home') handle = renderDiscoverPage(ctx);
  else if (tab === 'listening') handle = renderListeningPage(ctx);
  else if (tab === 'downloads') handle = renderDownloadsPage(ctx);
  else handle = renderSettingsPage(ctx);
  const wrapper = h('div', { style: 'position:absolute;inset:0;display:flex;flex-direction:column;overflow:hidden' }, handle.el);
  rootSlot.appendChild(wrapper);
  const entry = { wrapper, handle };
  rootEntries.set(tab, entry);
  return entry;
}

function openPlayer() {
  fullPlayer.open();
  renderChrome();
}

function closePlayer() {
  fullPlayer.close();
  renderChrome();
}

function openPane(pane: 'queue' | 'comments') {
  const p = fullPlayer as unknown as { openPane?: (p: 'queue' | 'comments') => void };
  fullPlayer.open();
  p.openPane?.(pane);
  renderChrome();
}

function navigate(target: NavTarget) {
  if (target.name === 'tab') {
    // Clicking an already-active root tab on detail view returns to root, without duplicating stack.
    const cur = stack[stack.length - 1];
    if (cur.name === 'tab' && cur.tab === target.tab) return;
    stack = [target];
  } else {
    stack.push(target);
  }
  renderPage();
}

function goBack() {
  if (fullPlayer.isOpen()) { closePlayer(); return; }
  if (stack.length > 1) {
    stack.pop();
    renderPage();
  }
}

function renderPage() {
  const cur = stack[stack.length - 1];
  if (cur.name === 'tab') {
    if (currentDetail?.destroy) {
      try { currentDetail.destroy(); } catch (e) { console.warn(e); }
    }
    currentDetail = null;
    detailSlot.style.display = 'none';
    detailSlot.innerHTML = '';
    rootSlot.style.display = 'block';

    for (const [tab, entry] of rootEntries) {
      entry.wrapper.style.display = tab === cur.tab ? 'flex' : 'none';
    }
    if (!rootEntries.has(cur.tab)) createRootEntry(cur.tab);
    for (const [tab, entry] of rootEntries) {
      entry.wrapper.style.display = tab === cur.tab ? 'flex' : 'none';
    }
  } else {
    if (currentDetail?.destroy) {
      try { currentDetail.destroy(); } catch (e) { console.warn(e); }
    }
    currentDetail = null;
    detailSlot.innerHTML = '';
    let handle: PageHandle;
    if (cur.name === 'album') handle = renderAlbumPage(ctx, cur.albumId);
    else if (cur.name === 'user') handle = renderUserPage(ctx, cur.uid);
    else {
      // External search: open home tab and emit keyword event.
      stack = [{ name: 'tab', tab: 'home' }];
      renderPage();
      setTimeout(() => window.dispatchEvent(new CustomEvent('yueting-search', { detail: cur.keyword })), 40);
      return;
    }
    currentDetail = handle;
    handle.el.style.flex = '1';
    handle.el.style.minHeight = '0';
    detailSlot.appendChild(handle.el);
    rootSlot.style.display = 'none';
    detailSlot.style.display = 'flex';
  }
  renderTopBar();
  renderChrome();
}

// ---------------- Desktop NavigationRail (XMPlus shell) ----------------
const railItems: { key: RootTab; label: string; icon: string }[] = [
  { key: 'home', label: '发现', icon: 'home' },
  { key: 'listening', label: '听过', icon: 'headphones' },
  { key: 'downloads', label: '下载', icon: 'download' },
  { key: 'settings', label: '设置', icon: 'settings' },
];
const railButtons = new Map<RootTab, HTMLButtonElement>();
let accountChipLabel: HTMLElement | null = null;

function buildRail() {
  rail.innerHTML = '';
  const logoBadge = h('div', { style: 'width:34px;height:34px;border-radius:10px;background:var(--primary);color:#fff;display:flex;align-items:center;justify-content:center;flex-shrink:0' }, icon('music', 20));
  const brand = h('div', { class: 'rail-brand', style: 'display:flex;align-items:center;gap:10px;margin-bottom:22px;width:100%;justify-content:center' },
    logoBadge,
    h('span', { class: 'rail-brand-name', text: '悦听', style: 'font-size:18px;font-weight:700;color:var(--text);white-space:nowrap' }));
  rail.appendChild(brand);

  for (const it of railItems) {
    const b = h('button', {
      type: 'button',
      class: 'rail-item',
      onclick: () => navigate({ name: 'tab', tab: it.key }),
    }, icon(it.icon, 24), h('span', { class: 'rail-label', text: it.label }));
    railButtons.set(it.key, b);
    rail.appendChild(b);
  }
  const bottom = h('div', { class: 'rail-bottom', style: 'margin-top:auto;width:100%;display:flex;justify-content:center;padding-top:10px' });
  const accBtn = h('button', {
    type: 'button',
    class: 'rail-item',
    title: '账号与设置',
    onclick: () => navigate({ name: 'tab', tab: 'settings' }),
  }, icon('user', 20), h('span', { class: 'rail-label rail-acc-name', text: '未登录' }));
  bottom.appendChild(accBtn);
  rail.appendChild(bottom);
  accountChipLabel = accBtn.querySelector('.rail-acc-name');
}

function syncRailExpanded() {
  const expanded = window.matchMedia('(min-width: 1440px)').matches;
  rail.classList.toggle('expanded', expanded);
  const brandName = rail.querySelector('.rail-brand-name') as HTMLElement | null;
  if (brandName) brandName.style.display = expanded ? '' : 'none';
  const brand = rail.querySelector('.rail-brand') as HTMLElement | null;
  if (brand) brand.style.justifyContent = expanded ? 'flex-start' : 'center';
  if (brand && expanded) brand.style.paddingLeft = '10px';
  else if (brand) brand.style.paddingLeft = '';
}

// ---------------- Top AppHeader ----------------
const topLeft = h('div', { style: 'display:flex;align-items:center;gap:10px;min-width:0' });
const searchInput = h('input', {
  type: 'search',
  placeholder: '搜索专辑或声音',
  style: 'flex:1;min-width:0;border:0;outline:0;background:transparent;color:var(--text);font-size:13px;height:100%',
}) as HTMLInputElement;
const topRight = h('div', { style: 'margin-left:auto;display:flex;align-items:center;gap:10px;flex-shrink:0' });

function buildTopBar() {
  topBar.innerHTML = '';
  topBar.appendChild(topLeft);
  const searchBox = h('div', {
    style: 'display:flex;align-items:center;gap:8px;width:min(420px, 38vw);height:36px;padding:0 12px;border-radius:10px;background:var(--card);border:1px solid var(--hairline)',
  }, icon('search', 16), searchInput);
  topBar.appendChild(searchBox);
  topBar.appendChild(topRight);

  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') triggerGlobalSearch();
  });
  searchBox.querySelector('svg')?.addEventListener('click', () => triggerGlobalSearch());
}

function triggerGlobalSearch() {
  const kw = searchInput.value.trim();
  if (!kw) return;
  navigate({ name: 'tab', tab: 'home' });
  // ensure stack is root home (navigate on detail replaces stack, on home already active)
  if (stack[stack.length - 1].name !== 'tab' || (stack[stack.length - 1] as { tab?: string }).tab !== 'home') {
    stack = [{ name: 'tab', tab: 'home' }];
    renderPage();
  }
  setTimeout(() => window.dispatchEvent(new CustomEvent('yueting-search', { detail: kw })), 30);
}

function currentRootTab(): RootTab {
  for (let i = stack.length - 1; i >= 0; i--) {
    const s = stack[i];
    if (s.name === 'tab') return s.tab;
  }
  return 'home';
}

function renderTopBar() {
  const cur = stack[stack.length - 1];
  topLeft.innerHTML = '';
  if (stack.length > 1) {
    const backBtn = h('button', {
      type: 'button',
      class: 'icon-btn',
      title: '返回',
      style: 'display:inline-flex;align-items:center;justify-content:center;width:34px;height:34px;border-radius:8px;border:0;background:transparent;color:var(--text);cursor:pointer',
      onclick: () => goBack(),
    }, icon('chevronLeft', 20));
    topLeft.appendChild(backBtn);
  }
  let title = '发现';
  if (cur.name === 'tab') title = { home: '发现', listening: '听过', downloads: '下载', settings: '设置' }[cur.tab];
  else if (cur.name === 'album') title = cur.title ? cur.title : '专辑详情';
  else if (cur.name === 'user') title = cur.nickname ? cur.nickname : '主播主页';
  else if (cur.name === 'search') title = '搜索';
  const t = h('span', { class: 'top-title', text: title, style: 'font-size:18px;font-weight:600;color:var(--text);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:420px' });
  topLeft.appendChild(t);

  // Right actions rebuilt (theme + account chip)
  topRight.innerHTML = '';
  const isDark = document.documentElement.dataset.theme === 'dark';
  const themeBtn = h('button', {
    type: 'button',
    title: isDark ? '切换浅色模式' : '切换深色模式',
    style: 'display:inline-flex;align-items:center;justify-content:center;width:34px;height:34px;border-radius:8px;border:0;background:transparent;color:var(--muted);cursor:pointer',
    onclick: async () => {
      await api.setThemeMode(isDark ? 'light' : 'dark').catch((e) => toast(api.errorMessage(e)));
      await refresh();
    },
  }, icon(isDark ? 'sun' : 'moon', 19));
  const activeAcc = state.accounts.find((a) => a.isActive);
  const accText = activeAcc ? (activeAcc.nickname || activeAcc.uid) : '登录 / 账号';
  const accBtn = h('button', {
    type: 'button',
    style: 'display:inline-flex;align-items:center;gap:7px;height:32px;padding:0 12px;border-radius:16px;border:1px solid var(--hairline);background:var(--card);color:var(--text);font-size:12px;cursor:pointer;max-width:200px',
    onclick: () => navigate({ name: 'tab', tab: 'settings' }),
  }, icon('user', 15), h('span', { text: accText, style: 'overflow:hidden;text-overflow:ellipsis;white-space:nowrap' }));
  topRight.appendChild(themeBtn);
  topRight.appendChild(accBtn);
}

const miniPlayer = createMiniPlayer({
  getState: () => state,
  engine,
  togglePlay,
  playIndex,
  playPrev: stepPrev,
  playNext: stepNext,
  seekTo: (ms: number) => engine.seekTo(ms),
  openAlbum: (id: string, title?: string) => navigate({ name: 'album', albumId: id, title }),
  openUser: (uid: string, nickname?: string) => navigate({ name: 'user', uid, nickname }),
  onOpen: () => openPlayer(),
  openPane: (pane: 'queue' | 'comments') => openPane(pane),
  toast: (m: string) => toast(m),
  refresh,
} as unknown as Parameters<typeof createMiniPlayer>[0]);

const fullPlayer = createPlayerUI({
  getState: () => state,
  engine,
  togglePlay,
  playIndex,
  playPrev: stepPrev,
  playNext: stepNext,
  seekTo: (ms: number) => engine.seekTo(ms),
  openAlbum: (id: string, title?: string) => { closePlayer(); navigate({ name: 'album', albumId: id, title }); },
  openUser: (uid: string, nickname?: string) => { closePlayer(); navigate({ name: 'user', uid, nickname }); },
  onOpen: () => openPlayer(),
  openPane: (pane: 'queue' | 'comments') => openPane(pane),
  toast: (m: string) => toast(m),
  refresh,
} as unknown as Parameters<typeof createPlayerUI>[0]);

// Bottom dock is full window width below appBody; wide player overlay covers everything inside #app.
appEl.appendChild(miniPlayer.el);
appEl.appendChild(fullPlayer.el);

function renderChrome() {
  const activeRoot = currentRootTab();
  for (const [tab, btn] of railButtons) {
    btn.classList.toggle('selected', tab === activeRoot);
  }
  if (accountChipLabel) {
    const acc = state.accounts.find((a) => a.isActive);
    accountChipLabel.textContent = acc ? (acc.nickname || '已登录') : '未登录';
  }
  miniPlayer.update(state);
  fullPlayer.update(state);
}

// ---------------- SMS + Geetest login modal ----------------
let smsInFlight = false;
window.addEventListener('yueting-open-sms-login', () => {
  if (smsInFlight) return;
  smsInFlight = true;
  const phoneInput = h('input', { class: 'text-input', type: 'tel', placeholder: '请输入手机号', maxlength: 11 }) as HTMLInputElement;
  phoneInput.style.cssText = 'width:100%;box-sizing:border-box;margin-bottom:12px';
  const codeInput = h('input', { class: 'text-input', type: 'text', placeholder: '短信验证码', maxlength: 8 }) as HTMLInputElement;
  codeInput.style.cssText = 'flex:1;min-width:0';
  let challengeId = '';
  const sendBtn = h('button', { class: 'btn btn-tonal', text: '获取验证码', type: 'button' });
  const status = h('div', { style: 'color:var(--muted);font-size:12px;margin-top:10px;min-height:18px', text: '获取验证码前会弹出极验滑块安全验证窗口' });

  const sendOnce = async () => {
    const mobile = phoneInput.value.trim();
    if (!/^1\d{10}$/.test(mobile)) { status.textContent = '请输入正确的 11 位手机号'; return; }
    sendBtn.setAttribute('disabled', 'true');
    status.textContent = '正在打开安全验证窗口，请完成滑块…';
    try {
      const fields = await api.runGeetest();
      status.textContent = '验证通过，正在发送短信…';
      challengeId = await api.sendSms(mobile, fields);
      status.textContent = '验证码已发送，请查收短信';
      let left = 60;
      sendBtn.textContent = `${left}s 后重发`;
      const timer = setInterval(() => {
        left--;
        if (left <= 0 || !document.body.contains(sendBtn)) {
          clearInterval(timer);
          sendBtn.textContent = '重新获取';
          sendBtn.removeAttribute('disabled');
        } else {
          sendBtn.textContent = `${left}s 后重发`;
        }
      }, 1000);
    } catch (e) {
      status.textContent = api.errorMessage(e);
      sendBtn.textContent = '获取验证码';
      sendBtn.removeAttribute('disabled');
    }
  };
  sendBtn.addEventListener('click', () => void sendOnce());

  const submitBtn = h('button', { class: 'btn btn-primary', text: '登录', style: 'width:100%;margin-top:16px' });
  submitBtn.addEventListener('click', async () => {
    const code = codeInput.value.trim();
    if (!challengeId) { status.textContent = '请先获取验证码'; return; }
    if (!code) { status.textContent = '请输入短信验证码'; return; }
    submitBtn.setAttribute('disabled', 'true');
    status.textContent = '正在登录…';
    try {
      const next = await api.verifySms(challengeId, code);
      state = next;
      sheet.close();
      applyTheme();
      toast('登录成功');
      await refresh();
    } catch (e) {
      status.textContent = api.errorMessage(e);
      submitBtn.removeAttribute('disabled');
    }
  });

  const row = h('div', { style: 'display:flex;gap:8px;align-items:center' }, codeInput, sendBtn);
  const content = h('div', { style: 'min-width:360px' }, phoneInput, row, status, submitBtn);
  const sheet = showSheet('手机号短信登录', content, {
    onClose: () => { smsInFlight = false; },
  });
});

window.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  if (hasOpenModal()) return; // modal stack handles closing itself
  if (fullPlayer.isOpen()) { closePlayer(); e.preventDefault(); return; }
  if (stack.length > 1) { goBack(); e.preventDefault(); }
});
window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => applyTheme());
window.matchMedia('(min-width: 1440px)').addEventListener('change', () => syncRailExpanded());

setInterval(() => {
  if (engine.isPlaying) void reportPlaybackState(true);
}, 2500);

async function boot() {
  buildRail();
  buildTopBar();
  syncRailExpanded();
  applyTheme();
  try {
    state = await api.getState();
  } catch (e) {
    toast(api.errorMessage(e));
  }
  applyTheme();
  if (state.playing) {
    engine.updateMediaSession({
      title: state.playing.title,
      artist: state.playing.artist || state.playing.album,
      album: state.playing.album,
      artworkUrl: state.playing.coverUrl || undefined,
    });
    currentResumeMs = state.resumePositionMs || 0;
  }
  renderPage();
  renderTopBar();
  renderChrome();
  window.setInterval(() => { void refresh(); }, 1000);
}

void boot();
