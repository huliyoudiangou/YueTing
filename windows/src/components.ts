import type { Album, Track } from './types';

export type HChild = Node | string | number | null | undefined | false;

/**
 * Hyperscript-style DOM builder (no innerHTML strings for user content).
 * Supports class/className, style (string or object), on* handlers, text, value/checked/disabled,
 * htmlFor, ref callback, data-* and standard attributes. Flattens array children.
 */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs?: Record<string, unknown> | null,
  ...children: (HChild | HChild[])[]
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (attrs) {
    for (const [key, rawVal] of Object.entries(attrs)) {
      if (rawVal === undefined || rawVal === null) continue;
      if (key === 'class' || key === 'className') {
        el.className = String(rawVal);
      } else if (key === 'style') {
        if (typeof rawVal === 'string') {
          el.setAttribute('style', rawVal);
        } else if (typeof rawVal === 'object') {
          const styleObj = rawVal as Record<string, unknown>;
          for (const [prop, v] of Object.entries(styleObj)) {
            if (v === undefined || v === null) continue;
            if (prop.includes('-')) el.style.setProperty(prop, String(v));
            else (el.style as unknown as Record<string, string>)[prop] = String(v);
          }
        }
      } else if (key === 'ref' && typeof rawVal === 'function') {
        (rawVal as (node: HTMLElement) => void)(el);
      } else if (key.length > 2 && key.startsWith('on')) {
        if (typeof rawVal !== 'function') continue;
        let evName = key.slice(2).toLowerCase();
        if (evName === 'doubleclick') evName = 'dblclick';
        el.addEventListener(evName, rawVal as EventListener);
      } else if (key === 'text') {
        el.textContent = String(rawVal);
      } else if (key === 'htmlFor') {
        el.setAttribute('for', String(rawVal));
      } else if (key === 'value' || key === 'checked' || key === 'disabled') {
        (el as unknown as Record<string, unknown>)[key] = rawVal;
      } else if (typeof rawVal === 'boolean') {
        if (rawVal) el.setAttribute(key, '');
      } else {
        el.setAttribute(key, String(rawVal));
      }
    }
  }
  appendChildren(el, children);
  return el;
}

function appendChildren(el: HTMLElement, children: unknown[]): void {
  for (const c of children) {
    if (c === null || c === undefined || c === false || c === true) continue;
    if (Array.isArray(c)) {
      appendChildren(el, c);
    } else if (c instanceof Node) {
      el.appendChild(c);
    } else {
      el.appendChild(document.createTextNode(String(c)));
    }
  }
}

// ---------------------------------------------------------------------------
// Icons (24x24 Material / Apple style)
// ---------------------------------------------------------------------------

const STROKE_ICONS: Record<string, string> = {
  heart: '<path d="M20.4 5.6a5.4 5.4 0 0 0-7.6 0L12 6.4l-.8-.8a5.4 5.4 0 0 0-7.6 7.6l.8.8L12 21l7.6-7 .8-.8a5.4 5.4 0 0 0 0-7.6Z"/>',
  download: '<path d="M12 3.5v11m0 0 4-4m-4 4-4-4M5 16.5V19a1.5 1.5 0 0 0 1.5 1.5h11A1.5 1.5 0 0 0 19 19v-2.5"/>',
  search: '<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.5 4.5"/>',
  settings:
    '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/>',
  home: '<path d="m3.5 10.5 8.5-7 8.5 7V20a1.5 1.5 0 0 1-1.5 1.5h-4.5v-6.5H9.5v6.5H5A1.5 1.5 0 0 1 3.5 20v-9.5Z"/>',
  headphones:
    '<path d="M4 14.5V12a8 8 0 0 1 16 0v2.5"/><rect x="3" y="13" width="4" height="7" rx="2"/><rect x="17" y="13" width="4" height="7" rx="2"/>',
  clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
  chevronLeft: '<path d="m14.5 6-6 6 6 6"/>',
  chevronRight: '<path d="m9.5 6 6 6-6 6"/>',
  chevronDown: '<path d="m6 9.5 6 6 6-6"/>',
  close: '<path d="M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5"/>',
  more: '<circle cx="5.5" cy="12" r="1.5" fill="currentColor" stroke="none"/><circle cx="12" cy="12" r="1.5" fill="currentColor" stroke="none"/><circle cx="18.5" cy="12" r="1.5" fill="currentColor" stroke="none"/>',
  list: '<path d="M9 6.5h11M9 12h11M9 17.5h11"/><circle cx="4.5" cy="6.5" r="1" fill="currentColor"/><circle cx="4.5" cy="12" r="1" fill="currentColor"/><circle cx="4.5" cy="17.5" r="1" fill="currentColor"/>',
  timer: '<circle cx="12" cy="13.5" r="7.5"/><path d="M12 10v3.5l2.5 1.5M9.5 2.5h5M12 2.5V6"/>',
  alarm:
    '<circle cx="12" cy="13" r="7.5"/><path d="M12 9.5V13l2.5 1.5M4.5 6 7 3.5M19.5 6 17 3.5"/>',
  speed: '<path d="M4.5 18a9 9 0 1 1 15 0"/><path d="m12 14 4.5-5.5"/><circle cx="12" cy="14" r="1.6"/>',
  tune: '<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2.2"/><circle cx="9" cy="17" r="2.2"/>',
  volume:
    '<path d="M11 5.5 6.5 9H3.5v6h3L11 18.5v-13Z"/><path d="M15 9a4.5 4.5 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11"/>',
  volumeMute:
    '<path d="M11 5.5 6.5 9H3.5v6h3L11 18.5v-13Z"/><path d="m16 9.5 5 5m0-5-5 5"/>',
  repeat:
    '<path d="m17 2.5 3 3-3 3"/><path d="M4 11V9a3.5 3.5 0 0 1 3.5-3.5H20M7 21.5l-3-3 3-3"/><path d="M20 13v2a3.5 3.5 0 0 1-3.5 3.5H4"/>',
  repeatOne:
    '<path d="m17 2.5 3 3-3 3"/><path d="M4 11V9a3.5 3.5 0 0 1 3.5-3.5H20M7 21.5l-3-3 3-3"/><path d="M20 13v2a3.5 3.5 0 0 1-3.5 3.5H4"/><path d="M11 10.5h1.5v4" stroke-width="1.8"/>',
  shuffle:
    '<path d="M3 6.5h3.5c4.5 0 7 10.5 11 10.5H21m0 0-3-3m3 3-3 3M3 17.5h3.5c1.6 0 2.9-1.2 4-2.8m3.4-4.6c1.1-1.4 2.4-3.6 3.6-3.6H21m0 0-3-3m3 3-3 3"/>',
  comment:
    '<path d="M20.5 11.5a8 8 0 0 1-8 8c-1.4 0-2.8-.3-4-1L3 19.5l1.2-4.5a8 8 0 1 1 16.3-3.5Z"/>',
  danmaku:
    '<rect x="3" y="5" width="18" height="14" rx="4"/><path d="M7 10h7M7 14h4M15.5 14H17"/>',
  user: '<circle cx="12" cy="8" r="3.8"/><path d="M4.8 20a7.2 7.2 0 0 1 14.4 0"/>',
  star: '<path d="m12 3.5 2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.8l-5.2 2.8 1-5.8-4.3-4.1 5.9-.9L12 3.5Z"/>',
  check: '<path d="m5 12.5 4.5 4.5L19 7.5"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  folder:
    '<path d="M3.5 7.5A1.5 1.5 0 0 1 5 6h4.5l2 2.2H19A1.5 1.5 0 0 1 20.5 9.7v8.8A1.5 1.5 0 0 1 19 20H5a1.5 1.5 0 0 1-1.5-1.5v-11Z"/>',
  folderOpen:
    '<path d="M3.5 10V7.5A1.5 1.5 0 0 1 5 6h4.5l2 2.2H19A1.5 1.5 0 0 1 20.5 9.7v1.1"/><path d="m3.5 17.5 1.8-6.2A1.5 1.5 0 0 1 6.7 10h14.3a1 1 0 0 1 .95 1.3l-1.8 6.3a1.5 1.5 0 0 1-1.45 1.1H5a1.5 1.5 0 0 1-1.5-1.2Z"/>',
  trash:
    '<path d="M4 6.5h16M9.5 6.5V4.5a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v2M6.5 6.5l.8 13a1 1 0 0 0 1 .9h7.4a1 1 0 0 0 1-.9l.8-13M10 11v5.5M14 11v5.5"/>',
  refresh:
    '<path d="M20 11a8 8 0 1 0-.8 4.5"/><path d="M20 4.5V11h-6.5"/>',
  sort: '<path d="M7 4v16m0 0-3.5-3.5M7 20l3.5-3.5M17 20V4m0 0-3.5 3.5M17 4l3.5 3.5"/>',
  info: '<circle cx="12" cy="12" r="8.5"/><path d="M12 11v5"/><circle cx="12" cy="8" r="0.9" fill="currentColor"/>',
  sun:
    '<circle cx="12" cy="12" r="4"/><path d="M12 2.5v2M12 19.5v2M4.6 4.6l1.4 1.4M18 18l1.4 1.4M2.5 12h2M19.5 12h2M4.6 19.4 6 18M18 6l1.4-1.4"/>',
  moon: '<path d="M20 14.5A8.5 8.5 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5Z"/>',
  palette:
    '<path d="M12 3a9 9 0 1 0 0 18c1.4 0 2.2-.8 2.2-1.9 0-.7-.3-1.1-.6-1.5-.3-.4-.5-.8-.5-1.3 0-1 .8-1.8 1.9-1.8h1.7A4.3 4.3 0 0 0 21 10.2C20.8 6.1 16.8 3 12 3Z"/><circle cx="7.5" cy="10.5" r="1" fill="currentColor"/><circle cx="10.5" cy="7.5" r="1" fill="currentColor"/><circle cx="14.5" cy="7.5" r="1" fill="currentColor"/>',
  login: '<path d="M14 4h4a1.5 1.5 0 0 1 1.5 1.5v13A1.5 1.5 0 0 1 18 20h-4M10 8l4 4-4 4M3.5 12H14"/>',
  logout: '<path d="M10 4H6A1.5 1.5 0 0 0 4.5 5.5v13A1.5 1.5 0 0 0 6 20h4M15 8l4 4-4 4M19 12H9"/>',
  copy: '<rect x="8.5" y="8.5" width="11" height="11" rx="2"/><path d="M15.5 8.5V5.5a2 2 0 0 0-2-2h-8a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3"/>',
  link: '<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>',
  share:
    '<path d="M12 15V3.5m0 0L8.5 7M12 3.5 15.5 7"/><path d="M7.5 10.5h-2A1.5 1.5 0 0 0 4 12v6.5A1.5 1.5 0 0 0 5.5 20h13a1.5 1.5 0 0 0 1.5-1.5V12a1.5 1.5 0 0 0-1.5-1.5h-2"/>',
  edit: '<path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4L16.5 3.5Z"/>',
  music: '<path d="M9 18V5.5l11-2v12"/><circle cx="6.2" cy="18" r="2.8"/><circle cx="17.2" cy="15.5" r="2.8"/>',
  menu: '<path d="M4 6.5h16M4 12h16M4 17.5h16"/>',
  arrowUp: '<path d="M12 19V5m0 0-6 6m6-6 6 6"/>',
  arrowDown: '<path d="M12 5v14m0 0 6-6m-6 6-6-6"/>',
  bookmark: '<path d="M6.5 4.5A1 1 0 0 1 7.5 3.5h9a1 1 0 0 1 1 1v16l-5.5-3.8-5.5 3.8v-16Z"/>',
};

const FILL_ICONS: Record<string, string> = {
  play: '<path d="M7.5 4.8v14.4a.9.9 0 0 0 1.37.77l11.2-7.2a.9.9 0 0 0 0-1.54l-11.2-7.2A.9.9 0 0 0 7.5 4.8Z" fill="currentColor" stroke="none"/>',
  pause:
    '<rect x="6.3" y="4.8" width="3.8" height="14.4" rx="1.3" fill="currentColor" stroke="none"/><rect x="13.9" y="4.8" width="3.8" height="14.4" rx="1.3" fill="currentColor" stroke="none"/>',
  next: '<path d="M5.5 5.6v12.8a.8.8 0 0 0 1.2.68l9.5-6.4a.8.8 0 0 0 0-1.36l-9.5-6.4a.8.8 0 0 0-1.2.68Z" fill="currentColor" stroke="none"/><rect x="17.3" y="5" width="2.6" height="14" rx="1.2" fill="currentColor" stroke="none"/>',
  prev: '<path d="M18.5 5.6v12.8a.8.8 0 0 1-1.2.68l-9.5-6.4a.8.8 0 0 1 0-1.36l9.5-6.4a.8.8 0 0 1 1.2.68Z" fill="currentColor" stroke="none"/><rect x="4.1" y="5" width="2.6" height="14" rx="1.2" fill="currentColor" stroke="none"/>',
  heartFill:
    '<path d="M20.4 5.6a5.4 5.4 0 0 0-7.6 0L12 6.4l-.8-.8a5.4 5.4 0 0 0-7.6 7.6l.8.8L12 21l7.6-7 .8-.8a5.4 5.4 0 0 0 0-7.6Z" fill="currentColor" stroke="none"/>',
  bookmarkFill:
    '<path d="M6.5 4.5A1 1 0 0 1 7.5 3.5h9a1 1 0 0 1 1 1v16l-5.5-3.8-5.5 3.8v-16Z" fill="currentColor" stroke="none"/>',
};

export function icon(name: string, size = 24): SVGElement {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('width', String(size));
  svg.setAttribute('height', String(size));
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '2');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('class', 'icon');
  svg.setAttribute('focusable', 'false');
  const body =
    FILL_ICONS[name] ??
    STROKE_ICONS[name] ??
    '<circle cx="12" cy="12" r="3" fill="currentColor" stroke="none"/>';
  svg.innerHTML = body;
  return svg;
}

// ---------------------------------------------------------------------------
// Formatting & covers
// ---------------------------------------------------------------------------

export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return '0:00';
  const total = Math.floor(seconds);
  const s = total % 60;
  const m = Math.floor(total / 60) % 60;
  const hh = Math.floor(total / 3600);
  const ss = String(s).padStart(2, '0');
  if (hh > 0) return `${hh}:${String(m).padStart(2, '0')}:${ss}`;
  return `${m}:${ss}`;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = bytes / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(1)} ${units[i]}`;
}

/**
 * Reusable cover image widget. Keep the wrapper and call `updateCover` to swap URLs without
 * recreating the DOM.
 */
export function coverImg(url: string | null | undefined, className?: string): HTMLElement {
  const wrap = h('div', { class: `cover-img${className ? ` ${className}` : ''}` });
  const img = h('img', { class: 'cover-img-el', alt: '', referrerPolicy: 'no-referrer' });
  const fallback = h('div', { class: 'cover-fallback' }, icon('music', 28));
  wrap.append(img, fallback);
  updateCover(wrap, url);
  return wrap;
}

/** Efficiently updates a wrapper previously created by `coverImg`. */
export function updateCover(wrap: HTMLElement, url: string | null | undefined): void {
  const img = wrap.querySelector('img.cover-img-el') as HTMLImageElement | null;
  if (!img) return;
  const clean = typeof url === 'string' ? normalizeCoverUrl(url) : '';
  if (!clean) {
    img.style.display = 'none';
    img.removeAttribute('src');
    img.dataset.currentSrc = '';
    wrap.classList.add('cover-placeholder');
    return;
  }
  if (img.dataset.currentSrc !== clean) {
    img.dataset.currentSrc = clean;
    img.style.display = '';
    wrap.classList.remove('cover-placeholder');
    img.onerror = () => {
      // Only show placeholder if the failing src is still the active one.
      if (img.dataset.currentSrc === clean) {
        img.style.display = 'none';
        wrap.classList.add('cover-placeholder');
      }
    };
    img.onload = () => {
      if (img.dataset.currentSrc === clean) {
        img.style.display = '';
        wrap.classList.remove('cover-placeholder');
      }
    };
    img.src = clean;
  } else if (img.style.display !== 'none' || wrap.classList.contains('cover-placeholder')) {
    // Same URL requested again: ensure visible unless error hid it.
    if (!wrap.classList.contains('cover-placeholder')) img.style.display = '';
  }
}

function normalizeCoverUrl(raw: string): string {
  const s = raw.trim();
  if (!s) return '';
  if (s.startsWith('//')) return `https:${s}`;
  return s;
}

// ---------------------------------------------------------------------------
// Catalogue normalizers (Ximalaya payloads vary by endpoint)
// ---------------------------------------------------------------------------

type Rec = Record<string, unknown>;

function isRec(v: unknown): v is Rec {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

function asStr(v: unknown): string {
  if (v === undefined || v === null) return '';
  if (typeof v === 'string') return v;
  if (typeof v === 'number' || typeof v === 'boolean') return String(v);
  return '';
}

function asNum(v: unknown): number | undefined {
  if (typeof v === 'number' && Number.isFinite(v)) return v;
  if (typeof v === 'string' && v.trim() !== '') {
    const n = Number(v.trim());
    if (Number.isFinite(n)) return n;
  }
  return undefined;
}

function asBool(v: unknown): boolean | undefined {
  if (typeof v === 'boolean') return v;
  if (v === 0 || v === 1) return v === 1;
  if (v === 'true' || v === 'false') return v === 'true';
  return undefined;
}

function stripPrefix(v: string): string {
  return v.trim().replace(/^xmly:/i, '');
}

function cleanText(v: string): string {
  return v.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim();
}

function extractArray(raw: unknown, keys: string[], depth = 0): unknown[] {
  if (depth > 6 || raw === null || raw === undefined) return [];
  if (Array.isArray(raw)) return raw;
  if (!isRec(raw)) return [];
  for (const k of keys) {
    const v = raw[k];
    if (Array.isArray(v) && v.length >= 0) return v;
  }
  const containers = ['data', 'trackList', 'albumList', 'result', 'module', 'page', 'dataResult'];
  for (const ck of containers) {
    if (isRec(raw[ck])) {
      const found = extractArray(raw[ck], keys, depth + 1);
      if (found.length > 0 || (isRec(raw[ck]) && keys.some((k) => k in (raw[ck] as Rec)))) {
        return found;
      }
    } else if (Array.isArray(raw[ck]) && keys.includes('list')) {
      return raw[ck] as unknown[];
    }
  }
  // Fallback: find first nested array under known keys inside data-like structures.
  for (const k of keys) {
    if (isRec(raw[k])) {
      const nested = extractArray(raw[k], keys, depth + 1);
      if (nested.length) return nested;
    }
  }
  return [];
}

export function normalizeTracks(raw: unknown): Track[] {
  const list = extractArray(raw, [
    'tracks',
    'list',
    'trackList',
    'trackInfoList',
    'items',
    'rows',
  ]);
  const out: Track[] = [];
  const seen = new Set<string>();

  for (const item of list) {
    if (!isRec(item)) continue;
    const albumObj = isRec(item.album) ? item.album : null;
    const rawNum =
      item.number ?? item.trackId ?? item.id ?? item.track_id ?? (isRec(item.track) ? item.track.id : undefined);
    let numStr = stripPrefix(asStr(rawNum));
    if (!/^\d+$/.test(numStr)) {
      const n = asNum(numStr);
      if (n === undefined || !Number.isFinite(n) || n <= 0) continue;
      numStr = String(Math.floor(n));
    }
    let positive = false;
    try {
      positive = BigInt(numStr) > 0n;
    } catch {
      positive = false;
    }
    if (!positive) continue;
    const id = `xmly:${numStr}`;
    if (seen.has(id)) continue;

    const title = asStr(item.title ?? item.trackTitle ?? item.name).trim();
    const artist = asStr(
      item.nickname ?? item.artist ?? item.anchorNickName ?? item.announcer ?? item.albumNickName,
    ).trim();
    const albumStr =
      albumObj !== null
        ? asStr(albumObj.title ?? albumObj.albumTitle)
        : asStr(item.album ?? item.albumTitle).trim();
    const rawAlbumKey =
      item.album_id ??
      item.albumId ??
      item.albumKey ??
      (albumObj ? (albumObj.albumId ?? albumObj.id) : undefined);
    const albumKey = stripPrefix(asStr(rawAlbumKey));
    const duration = Math.max(0, asNum(item.duration ?? item.durationSeconds ?? item.playDuration) ?? 0);
    const orderNo = asNum(item.orderNo ?? item.orderNum ?? item.order_number);
    const episode = asNum(item.episode ?? item.episodeNum);
    const isPaid = asBool(item.isPaid ?? item.is_paid);
    const isAuthorized = asBool(item.isAuthorized ?? item.is_authorized);
    const coverObj = isRec(item.cover) ? item.cover : null;
    const rawCover = asStr(
      item.coverUrl ??
        item.coverLarge ??
        item.coverMiddle ??
        item.cover_path ??
        item.coverUrlLarge ??
        (coverObj ? (coverObj.large ?? coverObj.middle ?? coverObj.small) : undefined),
    );
    const intro = cleanText(asStr(item.intro ?? item.description ?? item.shortIntro));

    const track: Track = {
      id,
      number: numStr,
      title,
      artist,
      album: albumStr,
      albumKey,
      duration,
    };
    if (orderNo !== undefined) track.orderNo = orderNo;
    if (episode !== undefined) track.episode = episode;
    if (isPaid !== undefined) track.isPaid = isPaid;
    if (isAuthorized !== undefined) track.isAuthorized = isAuthorized;
    if (rawCover) track.coverUrl = normalizeCoverUrl(rawCover);
    if (intro) track.intro = intro;

    seen.add(id);
    out.push(track);
  }
  return out;
}

export function normalizeAlbums(raw: unknown): Album[] {
  const list = extractArray(raw, ['albums', 'list', 'albumList', 'items', 'rows']);
  const out: Album[] = [];
  const seen = new Set<string>();

  for (const item of list) {
    if (!isRec(item)) continue;
    const rawId = item.albumId ?? item.album_id ?? item.id;
    const id = stripPrefix(asStr(rawId));
    if (!id) continue;
    if (seen.has(id)) continue;
    const title = asStr(item.title ?? item.albumTitle ?? item.name).trim();
    const anchor = isRec(item.announcer) ? item.announcer : null;
    const artist = asStr(
      item.nickname ??
        item.anchorNickName ??
        item.artist ??
        (anchor ? (anchor.nickname ?? anchor.nickName) : undefined),
    ).trim();
    const rawCover = asStr(item.coverUrl ?? item.coverLarge ?? item.coverMiddle ?? item.cover_path);
    const total =
      asNum(item.tracksCount ?? item.totalCount ?? item.trackCount ?? item.total) ?? 0;

    const album: Album = {
      id,
      title,
      artist,
      intro: cleanText(asStr(item.intro ?? item.description ?? item.shortIntro)),
      total: Math.max(0, Math.floor(total)),
    };
    if (rawCover) album.coverUrl = normalizeCoverUrl(rawCover);
    seen.add(id);
    out.push(album);
  }
  return out;
}

// ---------------------------------------------------------------------------
// Toast, Sheet, Dialog
// ---------------------------------------------------------------------------

function findShellContainer(): HTMLElement {
  return (
    document.querySelector<HTMLElement>('.app-frame') ??
    document.getElementById('app') ??
    document.body
  );
}

let activeToast: { el: HTMLElement; timer: number } | null = null;

export function toast(message: string): void {
  if (activeToast) {
    window.clearTimeout(activeToast.timer);
    activeToast.el.remove();
    activeToast = null;
  }
  const el = h('div', { class: 'toast', role: 'status', text: message });
  const container = findShellContainer();
  container.appendChild(el);
  const timer = window.setTimeout(() => {
    el.classList.add('out');
    window.setTimeout(() => {
      el.remove();
      if (activeToast && activeToast.el === el) activeToast = null;
    }, 200);
  }, 2600);
  activeToast = { el, timer };
}

interface ModalEntry {
  close: () => void;
}

const modalStack: ModalEntry[] = [];
let escapeBound = false;

export function hasOpenModal(): boolean {
  return modalStack.length > 0;
}

function ensureEscapeListener(): void {
  if (escapeBound) return;
  escapeBound = true;
  window.addEventListener('keydown', (e: KeyboardEvent) => {
    if (e.key !== 'Escape' || modalStack.length === 0) return;
    e.preventDefault();
    e.stopPropagation();
    const top = modalStack[modalStack.length - 1];
    top.close();
  });
}

function mountModal(
  backdropClass: string,
  box: HTMLElement,
  onClose?: () => void,
  closeOnBackdrop = true,
): { close: () => void; el: HTMLElement } {
  ensureEscapeListener();
  const backdrop = h('div', { class: `modal-backdrop ${backdropClass}` }, box);
  backdrop.style.zIndex = String(110 + modalStack.length * 2);
  let closed = false;
  const entry: ModalEntry = { close: () => close() };

  function close(): void {
    if (closed) return;
    closed = true;
    const idx = modalStack.indexOf(entry);
    if (idx >= 0) modalStack.splice(idx, 1);
    backdrop.classList.remove('open');
    backdrop.classList.add('closing');
    if (onClose) {
      try {
        onClose();
      } catch {
        // Ignore onClose exceptions so teardown still completes.
      }
    }
    window.setTimeout(() => backdrop.remove(), 260);
  }

  backdrop.addEventListener('click', (e) => {
    if (e.target === backdrop && closeOnBackdrop) close();
  });
  modalStack.push(entry);
  findShellContainer().appendChild(backdrop);
  requestAnimationFrame(() => {
    if (!closed) backdrop.classList.add('open');
  });
  return { close, el: backdrop };
}

export function showSheet(
  title: string,
  content: HTMLElement,
  options?: { onClose?: () => void; maxHeight?: string },
): { close: () => void; el: HTMLElement } {
  const sheetTitle = h('div', { class: 'sheet-title', text: title });
  const body = h('div', { class: 'sheet-body' }, content);
  const sheetStyle: Record<string, string> = {};
  if (options?.maxHeight) sheetStyle.maxHeight = options.maxHeight;
  const sheet = h(
    'div',
    { class: 'sheet', role: 'dialog', 'aria-modal': 'true', 'aria-label': title, style: sheetStyle },
    h('div', { class: 'sheet-grabber' }),
    h(
      'div',
      { class: 'sheet-header' },
      sheetTitle,
      h(
        'button',
        {
          type: 'button',
          class: 'icon-btn sheet-close',
          title: '关闭',
          'aria-label': '关闭',
          onclick: () => handle.close(),
        },
        icon('close', 20),
      ),
    ),
    body,
  );
  const handle = mountModal('sheet-backdrop', sheet, options?.onClose, true);
  return { close: handle.close, el: sheet };
}

export function showDialog(
  title: string,
  content: HTMLElement,
  options?: { onClose?: () => void },
): { close: () => void; el: HTMLElement } {
  const dialog = h(
    'div',
    { class: 'dialog', role: 'dialog', 'aria-modal': 'true', 'aria-label': title },
    h('div', { class: 'dialog-title', text: title }),
    h('div', { class: 'dialog-body' }, content),
  );
  const handle = mountModal('dialog-backdrop', dialog, options?.onClose, true);
  return { close: handle.close, el: dialog };
}

export function confirmDialog(title: string, message: string): Promise<boolean> {
  return new Promise<boolean>((resolve) => {
    let settled = false;
    const finish = (val: boolean, closeFn?: () => void) => {
      if (settled) return;
      settled = true;
      if (closeFn) closeFn();
      resolve(val);
    };
    const box = h(
      'div',
      { class: 'confirm-box' },
      h('p', { class: 'confirm-message', text: message }),
      h(
        'div',
        { class: 'dialog-actions' },
        h('button', { type: 'button', class: 'btn btn-secondary', onclick: () => finish(false, dlg.close) }, '取消'),
        h('button', { type: 'button', class: 'btn btn-primary', onclick: () => finish(true, dlg.close) }, '确定'),
      ),
    );
    const dlg = showDialog(title, box, {
      onClose: () => {
        finish(false);
      },
    });
  });
}

export function loadingBlock(text = '加载中…'): HTMLElement {
  return h('div', { class: 'loading-block' }, h('div', { class: 'spinner' }), h('div', { class: 'loading-text', text }));
}

export function emptyBlock(text: string): HTMLElement {
  return h(
    'div',
    { class: 'empty-block' },
    h('div', { class: 'empty-icon' }, icon('music', 30)),
    h('div', { class: 'empty-text', text }),
  );
}

// ---------------------------------------------------------------------------
// Reusable list / settings widgets
// ---------------------------------------------------------------------------

export function trackRow(
  track: Track,
  opts?: {
    index?: number;
    playing?: boolean;
    showDownload?: boolean;
    onPlay?: () => void;
    onDownload?: () => void;
    onClick?: () => void;
    extra?: HTMLElement;
  },
): HTMLElement {
  const orderText =
    track.orderNo !== undefined && track.orderNo !== null
      ? String(track.orderNo)
      : opts?.index !== undefined
        ? String(opts.index + 1)
        : '';

  const left =
    orderText !== ''
      ? h('div', { class: 'track-order', text: orderText })
      : h('div', { class: 'track-order' }, icon('music', 18));

  const subParts: string[] = [];
  if (track.artist) subParts.push(track.artist);
  if (track.album && track.album !== track.artist) subParts.push(track.album);
  if (track.duration > 0) subParts.push(formatDuration(track.duration));

  const rightNodes: (Node | HTMLElement)[] = [];
  if (opts?.extra) rightNodes.push(opts.extra);
  if (opts?.showDownload) {
    rightNodes.push(
      h(
        'button',
        {
          type: 'button',
          class: 'icon-btn track-download-btn',
          title: '下载',
          'aria-label': '下载',
          onclick: (e: Event) => {
            e.stopPropagation();
            opts.onDownload?.();
          },
        },
        icon('download', 20),
      ),
    );
  }

  const row = h(
    'div',
    {
      class: `track-row${opts?.playing ? ' playing' : ''}`,
      role: 'button',
      tabindex: '0',
    },
    left,
    h(
      'div',
      { class: 'track-row-main' },
      h('div', { class: 'track-title', text: track.title || '未命名' }),
      h('div', { class: 'track-sub', text: subParts.join(' · ') }),
    ),
    rightNodes.length ? h('div', { class: 'track-row-actions' }, ...rightNodes) : null,
  );

  const activate = () => {
    const fn = opts?.onClick ?? opts?.onPlay;
    if (fn) fn();
  };
  row.addEventListener('click', activate);
  row.addEventListener('keydown', (e: KeyboardEvent) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      activate();
    }
  });
  return row;
}

export function albumCard(
  album: { id: string; title: string; artist?: string; coverUrl?: string | null; total?: number },
  onOpen: () => void,
): HTMLElement {
  const sub = album.artist || (album.total ? `${album.total} 集` : '');
  const card = h(
    'div',
    { class: 'album-card', role: 'button', tabindex: '0' },
    h('div', { class: 'album-card-cover' }, coverImg(album.coverUrl ?? null, 'album-cover-fill')),
    h('div', { class: 'album-card-title', text: album.title }),
    sub ? h('div', { class: 'album-card-sub', text: sub }) : null,
  );
  card.addEventListener('click', () => onOpen());
  card.addEventListener('keydown', (e: KeyboardEvent) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      onOpen();
    }
  });
  return card;
}

export function settingGroup(title: string, children: HTMLElement[]): HTMLElement {
  const card = h('div', { class: 'setting-group-card' });
  children.forEach((child, i) => {
    if (i > 0) {
      const prev = children[i - 1];
      const prevNoDiv = prev.classList.contains('no-divider');
      const curNoDiv = child.classList.contains('no-divider');
      if (!prevNoDiv && !curNoDiv) {
        card.appendChild(h('div', { class: 'setting-divider' }));
      }
    }
    card.appendChild(child);
  });
  return h(
    'div',
    { class: 'setting-group' },
    title ? h('div', { class: 'setting-group-title', text: title }) : null,
    card,
  );
}

export function settingSwitchRow(
  title: string,
  subtitle: string,
  checked: boolean,
  onChange: (v: boolean) => void,
): HTMLElement {
  let value = Boolean(checked);
  const sw = h('div', { class: `switch${value ? ' on' : ''}`, role: 'switch', 'aria-checked': String(value) });
  sw.appendChild(h('div', { class: 'switch-knob' }));

  const row = h(
    'div',
    { class: 'setting-row setting-switch-row', role: 'button', tabindex: '0' },
    h(
      'div',
      { class: 'setting-row-text' },
      h('div', { class: 'setting-row-title', text: title }),
      subtitle ? h('div', { class: 'setting-row-subtitle', text: subtitle }) : null,
    ),
    sw,
  );

  const toggle = () => {
    value = !value;
    sw.classList.toggle('on', value);
    sw.setAttribute('aria-checked', String(value));
    onChange(value);
  };
  row.addEventListener('click', toggle);
  row.addEventListener('keydown', (e: KeyboardEvent) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      toggle();
    }
  });
  return row;
}

export function settingRow(
  title: string,
  subtitle: string,
  rightText: string,
  onClick: () => void,
): HTMLElement {
  const row = h(
    'div',
    { class: 'setting-row clickable', role: 'button', tabindex: '0' },
    h(
      'div',
      { class: 'setting-row-text' },
      h('div', { class: 'setting-row-title', text: title }),
      subtitle ? h('div', { class: 'setting-row-subtitle', text: subtitle }) : null,
    ),
    h(
      'div',
      { class: 'setting-row-right' },
      rightText ? h('span', { class: 'setting-row-value', text: rightText }) : null,
      icon('chevronRight', 18),
    ),
  );
  row.addEventListener('click', () => onClick());
  row.addEventListener('keydown', (e: KeyboardEvent) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      onClick();
    }
  });
  return row;
}

export function chipGroup<T>(
  options: { value: T; label: string }[],
  selected: T,
  onSelect: (v: T) => void,
): HTMLElement {
  const wrap = h('div', { class: 'chip-group' });
  for (const opt of options) {
    wrap.appendChild(
      h('button', {
        type: 'button',
        class: `chip${opt.value === selected ? ' selected' : ''}`,
        text: opt.label,
        onclick: () => onSelect(opt.value),
      }),
    );
  }
  return wrap;
}
