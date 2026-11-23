export const QUIT_SERVER_WAIT_MS = 5_000;

export interface QuitServerHandle {
  stop(opts: { stopRunner: boolean }): Promise<void>;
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
  const timeoutMs = opts.timeoutMs ?? QUIT_SERVER_WAIT_MS;
  let timedOut = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const stopAll = Promise.all(servers.map((server) => server.stop({ stopRunner: false }))).then(
    () => false,
  );
  const limit = new Promise<boolean>((resolve) => {
    timer = setTimeout(() => {
      timedOut = true;
      opts.log?.(
        `app: server still stopping after ${Math.round(timeoutMs / 1000)} s; continuing quit`,
      );
      resolve(true);
    }, timeoutMs);
    timer.unref?.();
  });
  try {
    await Promise.race([stopAll, limit]);
  } finally {
    if (timer) clearTimeout(timer);
  }
  return timedOut;
}
