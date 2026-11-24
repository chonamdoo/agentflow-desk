export const FRAME_DEPENDENT_CDP_METHODS = new Set([
  "Page.captureScreenshot",
  "Page.captureSnapshot",
  "Input.dispatchMouseEvent",
]);

export const DEFAULT_FRAME_NUDGE_DELAY_MS = 250;
export const DEFAULT_FRAME_NUDGE_INTERVAL_MS = 250;
export const DEFAULT_FRAME_NUDGE_MAX_MS = 2_000;

export interface FrameNudgeOptions {
  shouldNudge: () => boolean;
  nudge: () => Promise<unknown>;
  isGone?: () => boolean;
  delayMs?: number;
  intervalMs?: number;
  maxDurationMs?: number;
  now?: () => number;
}

export async function nudgeUntilSettled<T>(
  run: () => Promise<T>,
  opts: FrameNudgeOptions,
): Promise<T> {
  const delayMs = Math.max(0, opts.delayMs ?? DEFAULT_FRAME_NUDGE_DELAY_MS);
  const intervalMs = Math.max(1, opts.intervalMs ?? DEFAULT_FRAME_NUDGE_INTERVAL_MS);
  const maxDurationMs = Math.max(0, opts.maxDurationMs ?? DEFAULT_FRAME_NUDGE_MAX_MS);
  const now = opts.now ?? Date.now;
  const startedAt = now();
  let settled = false;
  let inFlight = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const stop = () => {
    settled = true;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
  };

  const scheduleNext = (waitMs: number) => {
    if (settled || opts.isGone?.()) return;
    const elapsed = now() - startedAt;
    if (elapsed >= maxDurationMs) return;
    timer = setTimeout(() => {
      timer = undefined;
      if (settled || opts.isGone?.()) return;
      if (now() - startedAt > maxDurationMs) return;
      if (!inFlight && opts.shouldNudge()) {
        inFlight = true;
        void Promise.resolve()
          .then(() => opts.nudge())
          .catch(() => undefined)
          .finally(() => {
            inFlight = false;
          });
      }
      if (!settled && !opts.isGone?.() && now() - startedAt < maxDurationMs) {
        scheduleNext(intervalMs);
      }
    }, waitMs);
    timer.unref?.();
  };

  if (maxDurationMs > 0) {
    scheduleNext(Math.min(delayMs, maxDurationMs));
  }

  try {
    return await run();
  } finally {
    stop();
  }
}
