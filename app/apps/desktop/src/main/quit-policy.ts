export const QUIT_SERVER_WAIT_MS = 5_000;

export interface QuitServerHandle {
  stop(opts: { stopRunner: boolean; timeoutMs?: number; graceMs?: number }): Promise<void>;
}

export function boundedQuitStopBudget(limitMs: number): {
  timeoutMs: number;
  graceMs: number;
} {
  const clamped = Math.max(10, Math.floor(limitMs));
  const timeoutMs = Math.max(1, Math.floor(clamped * 0.5));
  const remaining = Math.max(2, clamped - timeoutMs);
  const graceMs = Math.max(1, Math.floor(remaining / 2));
  return { timeoutMs, graceMs };
}

export function runningWorkersQuitNotice(activeWorkers: number): string | null {
  if (!Number.isFinite(activeWorkers) || activeWorkers <= 0) return null;
  return `도는 작업 ${Math.floor(activeWorkers)}개가 계속된다`;
}

export async function stopServersWithLimit(
  servers: readonly QuitServerHandle[],
  opts: { timeoutMs?: number; log?: (message: string) => void } = {},
): Promise<boolean> {
  if (servers.length === 0) return false;
  const limitMs = opts.timeoutMs ?? QUIT_SERVER_WAIT_MS;
  const stopBudget = boundedQuitStopBudget(limitMs);
  let timedOut = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const stopAll = Promise.all(
    servers.map((server) =>
      Promise.resolve()
        .then(() =>
          server.stop({
            stopRunner: false,
            timeoutMs: stopBudget.timeoutMs,
            graceMs: stopBudget.graceMs,
          }),
        )
        .catch((error: unknown) => {
          opts.log?.(`app: server stop failed: ${String(error)}`);
        }),
    ),
  ).then(() => false);
  const limit = new Promise<boolean>((resolve) => {
    timer = setTimeout(() => {
      timedOut = true;
      opts.log?.(
        `app: server still stopping after ${Math.round(limitMs / 1000)} s; continuing quit`,
      );
      resolve(true);
    }, limitMs);
    timer.unref?.();
  });
  try {
    await Promise.race([stopAll, limit]);
  } finally {
    if (timer) clearTimeout(timer);
  }
  return timedOut;
}
