/**
 * Cover danmaku item matching Android `DanmakuEntry` (CoverDanmaku.kt):
 * `{ id, text, highlighted }`. `highlighted` corresponds to likes >= 20 on Android.
 */
export interface DanmakuItem {
  id: string;
  text: string;
  highlighted?: boolean;
}

interface NormalizedItem {
  id: string;
  text: string;
  highlighted: boolean;
}

interface ActivePill {
  uid: number;
  entry: NormalizedItem;
  lane: number;
  xPx: number;
  widthPx: number;
  speedPxPerSec: number;
}

/** Collapses whitespace/newlines and trims overly long comments to one line. */
export function formatDanmakuText(raw: string, maxChars = 34): string {
  const clean = raw.trim().replace(/\s+/g, ' ');
  if (!clean) return '';
  if (clean.length <= maxChars) return clean;
  return clean.slice(0, maxChars - 1).trimEnd() + '…';
}

const FONT_FAMILY = '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI", system-ui, sans-serif';
const FONT_SIZE = 11.5; // CSS px (matches 11.5sp on Android)
const PILL_HEIGHT = 23; // 11.5 text + ~8 vertical padding + border
const PILL_PAD_X = 10; // 10dp horizontal padding
const HIGHLIGHT_EXTRA_W = 10; // 5dp dot + 5dp gap
const MIN_GAP_PX = 26;
const BASE_SPEED_PX = 54;
const TARGET_FPS_INTERVAL = 1 / 30;

function traceRoundRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
): void {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

/**
 * Multi-lane horizontal cover danmaku renderer faithful to Android `DanmakuEngine`
 * + `CoverDanmakuOverlay`. Draws directly onto the 2D canvas (no offscreen layer),
 * steps animation at ~30fps only while playback is playing, and renders at devicePixelRatio.
 */
export class CoverDanmaku {
  private readonly canvas: HTMLCanvasElement;
  private readonly ctx: CanvasRenderingContext2D | null;

  private items: NormalizedItem[] = [];
  private active: ActivePill[] = [];
  private cursor = 0;
  private nextUid = 1;
  private spawnedTotal = 0;
  private cooldownSec = 0;
  private preferredLane = 0;

  private widthCss = 0;
  private heightCss = 0;
  private dpr = 1;
  private laneCount = 4;
  private widthCache = new Map<string, number>();

  private rafId: number | null = null;
  private running = false;
  private lastFrameMs = 0;
  private accumulatedSec = 0;
  private provider: (() => { positionMs: number; playing: boolean }) | null = null;
  private resizeObserver: ResizeObserver | null = null;
  private listeningResize = false;
  private disposed = false;

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d');
    this.resize();
  }

  setItems(items: DanmakuItem[]): void {
    const out: NormalizedItem[] = [];
    const seen = new Set<string>();
    for (const item of items) {
      if (!item || typeof item.text !== 'string') continue;
      const text = formatDanmakuText(item.text);
      if (!text || seen.has(text)) continue;
      seen.add(text);
      out.push({
        id: item.id || `${out.length}_${text.length}`,
        text,
        highlighted: Boolean(item.highlighted),
      });
    }
    this.items = out;
    this.widthCache.clear();
    this.resetEngineState();
    this.seedFirstPill();
    this.render();
  }

  start(positionProvider: () => { positionMs: number; playing: boolean }): void {
    if (this.disposed) return;
    this.provider = positionProvider;
    this.resize();
    this.attachResizeListeners();
    this.seedFirstPill();
    this.render();

    if (this.rafId !== null) return;
    this.lastFrameMs = 0;
    this.accumulatedSec = 0;

    this.running = true;
    const tick = (nowMs: number): void => {
      if (this.disposed || !this.running) return;
      this.rafId = requestAnimationFrame(tick);
      this.onFrame(nowMs);
    };
    this.rafId = requestAnimationFrame(tick);
  }

  stop(): void {
    this.running = false;
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    this.lastFrameMs = 0;
    this.accumulatedSec = 0;
    this.detachResizeListeners();
  }

  /** Clears all floating items and removes queued danmaku text from the canvas. */
  clear(): void {
    this.items = [];
    this.active = [];
    this.resetEngineState();
    this.render();
  }

  resize(): void {
    if (this.disposed) return;
    const rect = this.canvas.getBoundingClientRect();
    const w = rect.width || this.canvas.clientWidth;
    const h = rect.height || this.canvas.clientHeight;
    if (w > 0 && h > 0) {
      this.widthCss = w;
      this.heightCss = h;
    }
    const dpr = Math.min(4, Math.max(1, window.devicePixelRatio || 1));
    this.dpr = dpr;

    const pixelW = Math.max(1, Math.round(this.widthCss * dpr));
    const pixelH = Math.max(1, Math.round(this.heightCss * dpr));
    if (this.canvas.width !== pixelW) this.canvas.width = pixelW;
    if (this.canvas.height !== pixelH) this.canvas.height = pixelH;

    const newLaneCount = this.heightCss >= 220 ? 4 : 3;
    if (newLaneCount !== this.laneCount) {
      this.laneCount = newLaneCount;
      // Keep active pills within valid lane bounds after height changes.
      this.active = this.active.filter((p) => p.lane < newLaneCount);
    }
    this.widthCache.clear();
    this.render();
  }

  dispose(): void {
    this.stop();
    this.disposed = true;
    this.items = [];
    this.active = [];
  }

  // ------------------------------------------------------------------ internals

  private attachResizeListeners(): void {
    if (this.listeningResize) return;
    this.listeningResize = true;
    window.addEventListener('resize', this.handleResize, { passive: true });
    if (typeof ResizeObserver !== 'undefined') {
      this.resizeObserver = new ResizeObserver(() => this.resize());
      this.resizeObserver.observe(this.canvas);
    }
  }

  private detachResizeListeners(): void {
    if (!this.listeningResize) return;
    this.listeningResize = false;
    window.removeEventListener('resize', this.handleResize);
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
  }

  private readonly handleResize = (): void => {
    this.resize();
  };

  private resetEngineState(): void {
    this.active = [];
    this.cursor = 0;
    this.spawnedTotal = 0;
    this.cooldownSec = 0;
    this.preferredLane = 0;
  }

  private prepareContext(): CanvasRenderingContext2D | null {
    const ctx = this.ctx;
    if (!ctx) return null;
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    ctx.font = `500 ${FONT_SIZE}px ${FONT_FAMILY}`;
    ctx.textBaseline = 'middle';
    ctx.textAlign = 'left';
    return ctx;
  }

  private measureWidth(item: NormalizedItem): number {
    const key = `${item.id}|${item.text}|${item.highlighted ? 1 : 0}`;
    const cached = this.widthCache.get(key);
    if (cached !== undefined) return cached;
    let textWidth = 0;
    const ctx = this.prepareContext();
    if (ctx) textWidth = ctx.measureText(item.text).width;
    else textWidth = item.text.length * FONT_SIZE * 0.95;
    const w = Math.max(32, textWidth + PILL_PAD_X * 2 + (item.highlighted ? HIGHLIGHT_EXTRA_W : 0));
    this.widthCache.set(key, w);
    return w;
  }

  private speedFor(lane: number, widthPx: number): number {
    let laneFactor = 1.04;
    const mod = lane % 4;
    if (mod === 0) laneFactor = 1.0;
    else if (mod === 1) laneFactor = 1.08;
    else if (mod === 2) laneFactor = 0.94;
    const lenRatio = this.widthCss > 0 ? widthPx / this.widthCss : 0;
    const lengthBoost = Math.max(0, Math.min(1.5, lenRatio)) * 0.12;
    return BASE_SPEED_PX * (laneFactor + lengthBoost);
  }

  private isLaneClear(lane: number, newWidthPx: number): boolean {
    let last: ActivePill | undefined;
    for (let i = this.active.length - 1; i >= 0; i--) {
      if (this.active[i].lane === lane) {
        last = this.active[i];
        break;
      }
    }
    if (!last) return true;
    const tailX = last.xPx + last.widthPx;
    if (tailX > this.widthCss - MIN_GAP_PX) return false;
    const newSpeed = this.speedFor(lane, newWidthPx);
    if (newSpeed <= last.speedPxPerSec) return true;
    const timeForLastToExit = Math.max(0, tailX + 16) / last.speedPxPerSec;
    const newHeadAtExit = this.widthCss + 6 - newSpeed * timeForLastToExit;
    return newHeadAtExit >= MIN_GAP_PX * 0.5;
  }

  private pickAvailableLane(newWidthPx: number): number | null {
    for (let offset = 0; offset < this.laneCount; offset++) {
      const lane = (this.preferredLane + offset) % this.laneCount;
      if (this.isLaneClear(lane, newWidthPx)) return lane;
    }
    return null;
  }

  private seedFirstPill(): void {
    if (this.items.length === 0 || this.widthCss <= 0 || this.heightCss <= 0) return;
    // Only auto-seed when nothing is on screen yet.
    if (this.active.length > 0) return;
    this.stepEngine(0);
  }

  private stepEngine(dtSeconds: number): void {
    if (this.laneCount <= 0 || this.widthCss <= 0) return;
    const dt = Math.max(0, Math.min(0.05, dtSeconds));

    for (let i = this.active.length - 1; i >= 0; i--) {
      const item = this.active[i];
      item.xPx -= item.speedPxPerSec * dt;
      if (item.xPx + item.widthPx < -16) this.active.splice(i, 1);
    }

    if (this.items.length === 0) return;
    this.cooldownSec = Math.max(0, this.cooldownSec - dt);
    if (this.cooldownSec > 0) return;

    const entry = this.items[this.cursor];
    const width = this.measureWidth(entry);
    const lane = this.pickAvailableLane(width);
    if (lane === null) return;
    const speed = this.speedFor(lane, width);
    const startX = this.spawnedTotal === 0 ? this.widthCss * 0.72 : this.widthCss + 6;

    this.active.push({
      uid: this.nextUid++,
      entry,
      lane,
      xPx: startX,
      widthPx: width,
      speedPxPerSec: speed,
    });
    this.cursor = (this.cursor + 1) % this.items.length;
    this.preferredLane = (lane + 1) % this.laneCount;
    this.spawnedTotal++;
    this.cooldownSec = this.spawnedTotal <= 2 ? 0.45 : 0.9;
  }

  private onFrame(nowMs: number): void {
    if (this.disposed) return;
    if (this.lastFrameMs === 0) {
      this.lastFrameMs = nowMs;
      this.render();
      return;
    }
    // Guard against huge wall-clock jumps after sleep/lock.
    const dt = Math.max(0, Math.min(0.25, (nowMs - this.lastFrameMs) / 1000));
    this.lastFrameMs = nowMs;

    const playing = this.provider ? Boolean(this.provider().playing) : false;
    if (!playing || this.items.length === 0) return;

    this.accumulatedSec += dt;
    if (this.accumulatedSec >= TARGET_FPS_INTERVAL) {
      this.stepEngine(this.accumulatedSec);
      this.accumulatedSec = 0;
      this.render();
    }
  }

  private render(): void {
    const ctx = this.prepareContext();
    if (!ctx || this.widthCss <= 0 || this.heightCss <= 0) return;
    ctx.clearRect(0, 0, this.widthCss, this.heightCss);
    if (this.items.length === 0 || this.active.length === 0) return;

    const topPad = this.heightCss * 0.08;
    const usableHeight = Math.max(1, this.heightCss * 0.84);
    const laneStride = usableHeight / this.laneCount;
    const textColor = 'rgba(255, 255, 255, 0.95)';

    for (const item of this.active) {
      const laneY = topPad + item.lane * laneStride;
      const x = item.xPx;
      const w = item.widthPx;
      const h = PILL_HEIGHT;
      if (x + w < 0 || x > this.widthCss) continue;

      ctx.fillStyle = item.entry.highlighted ? 'rgba(0, 0, 0, 0.52)' : 'rgba(0, 0, 0, 0.40)';
      traceRoundRect(ctx, x, laneY, w, h, h / 2);
      ctx.fill();

      ctx.lineWidth = 1;
      ctx.strokeStyle = item.entry.highlighted ? 'rgba(255, 255, 255, 0.26)' : 'rgba(255, 255, 255, 0.15)';
      ctx.stroke();

      let textX = x + PILL_PAD_X;
      if (item.entry.highlighted) {
        ctx.fillStyle = '#FFD166';
        ctx.beginPath();
        ctx.arc(textX + 2.5, laneY + h / 2, 2.5, 0, Math.PI * 2);
        ctx.fill();
        textX += HIGHLIGHT_EXTRA_W;
      }

      ctx.fillStyle = textColor;
      ctx.fillText(item.entry.text, textX, laneY + h / 2 + 0.5);
    }
  }
}
