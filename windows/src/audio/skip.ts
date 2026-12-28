/**
 * Head/tail skip rules ported from Android SmartSkip.kt + MainViewModel.kt.
 *
 * Android summary:
 * - Modes: `SmartSkip.MODE_SMART = "smart"` vs `SmartSkip.MODE_MANUAL = "manual"`.
 * - Manual mode uses fixed `introSkipSeconds` / `outroSkipSeconds` (0..180s, default 15s).
 * - Smart mode uses official per-album Ximalaya skip segments (`AlbumSkipSegment`) when present;
 *   without official segments Android falls back to Media3 continuous silence trimming, which
 *   cannot be replicated by position seeking alone (Web Audio EQ/skip handles position-based skip).
 * - Intro seek target is clamped to `max(0, durationMs - 2000)` so it never lands at EOF.
 * - Outro triggers next-episode advance when `outro > 0 && duration > outro + 2000 && position >= duration - outro`.
 */

export const MODE_SMART = 'smart';
export const MODE_MANUAL = 'manual';
export type SkipMode = typeof MODE_SMART | typeof MODE_MANUAL;

export const DEFAULT_SKIP_SECONDS = 15;
export const MAX_SKIP_SECONDS = 180;
export const MIN_REMAINING_MS = 2000;

/** Generic resolved skip segment (millisecond absolute offsets in a track). */
export interface SkipSegment {
  /** Absolute position (ms) where the intro ends / playback should jump to. */
  introEndMs: number;
  /** Absolute position (ms) where the outro begins (jump to next episode when reached). */
  outroStartMs: number;
}

/** Exact shape of Android/Ximalaya `AlbumSkipSegment` (milliseconds). */
export interface AlbumSkipSegment {
  albumId: string;
  headMs: number;
  tailMs: number;
  recommendHeadMs: number;
  recommendTailMs: number;
  hasRecommend: boolean;
}

/** Kotlin `effectiveHeadMs`: recommended head if hasRecommend && recommendHeadMs > 0, else headMs. */
export function effectiveHeadMs(segment: AlbumSkipSegment | null | undefined): number {
  if (!segment) return 0;
  return segment.hasRecommend && segment.recommendHeadMs > 0
    ? segment.recommendHeadMs
    : segment.headMs;
}

/** Kotlin `effectiveTailMs` (tail duration in ms, i.e. amount to cut from the end). */
export function effectiveTailMs(segment: AlbumSkipSegment | null | undefined): number {
  if (!segment) return 0;
  return segment.hasRecommend && segment.recommendTailMs > 0
    ? segment.recommendTailMs
    : segment.tailMs;
}

/** Kotlin `hasAnySkip`. */
export function hasAnySkip(segment: AlbumSkipSegment | null | undefined): boolean {
  return effectiveHeadMs(segment) > 0 || effectiveTailMs(segment) > 0;
}

/** Converts official AlbumSkipSegment to SkipSegment (requires durationMs for outroStartMs). */
export function albumSegmentToSkipSegment(
  segment: AlbumSkipSegment | null | undefined,
  durationMs: number,
): SkipSegment | null {
  if (!segment || !hasAnySkip(segment)) return null;
  const head = Math.max(0, effectiveHeadMs(segment));
  const tail = Math.max(0, effectiveTailMs(segment));
  return {
    introEndMs: head,
    outroStartMs: tail > 0 && durationMs > 0 ? Math.max(0, durationMs - tail) : 0,
  };
}

export function normalizeSkipMode(mode: string | undefined | null): SkipMode {
  return mode === MODE_MANUAL ? MODE_MANUAL : MODE_SMART;
}

/**
 * One-shot intro skip check. Returns target seek position in ms when `positionMs`
 * has not yet passed the intro end, or `null` if no intro skip applies.
 * Target = min(introSkipMs, max(0, durationMs - 2000)) when duration is known.
 * Note: track per-track application (or use computeSkipTarget at start) so a manual
 * user seek back into the intro is not forcibly skipped again.
 */
export function shouldSkipIntro(
  positionMs: number,
  introSkipMs: number,
  durationMs: number,
): number | null {
  if (!Number.isFinite(positionMs) || !Number.isFinite(introSkipMs)) return null;
  if (introSkipMs <= 0) return null;
  const target =
    Number.isFinite(durationMs) && durationMs > 0
      ? Math.min(introSkipMs, Math.max(0, durationMs - MIN_REMAINING_MS))
      : introSkipMs;
  if (target <= 0) return null;
  return positionMs < target - 250 ? target : null;
}

/**
 * Outro skip predicate (exact MainViewModel ticker condition, minus once-per-track
 * dedupe which the caller tracks per track ID). Returns true when position has
 * entered the outro window (`positionMs >= durationMs - outroSkipMs`).
 */
export function shouldSkipOutro(
  positionMs: number,
  durationMs: number,
  outroSkipMs: number,
): boolean {
  if (!Number.isFinite(positionMs) || !Number.isFinite(durationMs) || !Number.isFinite(outroSkipMs)) {
    return false;
  }
  return (
    outroSkipMs > 0 &&
    durationMs > outroSkipMs + MIN_REMAINING_MS &&
    positionMs >= durationMs - outroSkipMs
  );
}

export interface ComputeSkipOptions {
  /** Track duration in ms (0/unknown allowed). */
  durationMs: number;
  /** skipTrimEnabled (Android default false). */
  enabled: boolean;
  /** skipTrimMode: `'smart'` (default) or `'manual'`. */
  mode?: string;
  /** Manual intro seconds (0..180, default 15); used only when mode is `'manual'`. */
  introSkipSeconds?: number;
  /** Manual outro seconds (0..180, default 15); used only when mode is `'manual'`. */
  outroSkipSeconds?: number;
  /** Official smart-mode segment: either SkipSegment or Ximalaya AlbumSkipSegment. */
  segment?: SkipSegment | AlbumSkipSegment | null;
  /** Saved resume position (>0 wins over intro skip, matching MainViewModel startAt rule). */
  resumePositionMs?: number;
}

export interface SkipDecision {
  /** Initial position (ms) to pass to engine.setSource(url, startPositionMs). */
  startPositionMs: number;
  /** Absolute ms position at which outro skip should fire (for shouldSkipOutro equivalent), or null. */
  outroStartMs: number | null;
  /** Resolved outro length in ms to cut from the end (0 when outroStartMs is null). */
  outroSkipMs: number;
}

function clampSeconds(sec: number | undefined): number {
  const v = typeof sec === 'number' && Number.isFinite(sec) ? sec : DEFAULT_SKIP_SECONDS;
  return Math.min(MAX_SKIP_SECONDS, Math.max(0, v));
}

function isAlbumSegment(seg: SkipSegment | AlbumSkipSegment): seg is AlbumSkipSegment {
  return 'headMs' in seg;
}

/**
 * Computes start-of-track seek and outro trigger according to Android `MODE_MANUAL`
 * vs `MODE_SMART` rules (MainViewModel.introSeekMs + startTicker + startAt resume rule).
 */
export function computeSkipTarget(options: ComputeSkipOptions): SkipDecision {
  const durationMs = Number.isFinite(options.durationMs) ? Math.max(0, options.durationMs) : 0;
  const resume = options.resumePositionMs;
  const resumePos = typeof resume === 'number' && Number.isFinite(resume) && resume > 0 ? resume : 0;

  if (!options.enabled) {
    return { startPositionMs: resumePos, outroStartMs: null, outroSkipMs: 0 };
  }

  const mode = normalizeSkipMode(options.mode);
  let introMs = 0;
  let outroStartMs: number | null = null;
  let outroSkipMs = 0;

  if (mode === MODE_MANUAL) {
    introMs = clampSeconds(options.introSkipSeconds) * 1000;
    outroSkipMs = clampSeconds(options.outroSkipSeconds) * 1000;
  } else {
    const seg = options.segment;
    if (seg) {
      if (isAlbumSegment(seg)) {
        introMs = Math.max(0, effectiveHeadMs(seg));
        outroSkipMs = Math.max(0, effectiveTailMs(seg));
      } else {
        introMs = Math.max(0, seg.introEndMs || 0);
        const absOutro = Math.max(0, seg.outroStartMs || 0);
        if (absOutro > MIN_REMAINING_MS && (durationMs <= 0 || absOutro < durationMs)) {
          outroStartMs = absOutro;
          if (durationMs > 0) outroSkipMs = Math.max(0, durationMs - absOutro);
        }
      }
    }
  }

  let startPositionMs = resumePos;
  if (resumePos <= 0 && introMs > 0) {
    startPositionMs =
      durationMs > 0 ? Math.min(introMs, Math.max(0, durationMs - MIN_REMAINING_MS)) : introMs;
  }

  if (outroStartMs === null && outroSkipMs > 0 && durationMs > outroSkipMs + MIN_REMAINING_MS) {
    outroStartMs = durationMs - outroSkipMs;
  }
  if (outroStartMs === null) outroSkipMs = 0;

  return { startPositionMs, outroStartMs, outroSkipMs };
}
