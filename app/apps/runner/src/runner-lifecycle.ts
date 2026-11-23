import { monitorEventLoopDelay } from "node:perf_hooks";
import type { BrowserManager } from "./browser";
import type { ServerConnection } from "./connection";
import type { Journal } from "./journal";
import type { ProcessSupervisor } from "./process/supervisor";
import type { TerminalHost } from "./pty/terminal-host";
import type { StartRunnerOptions } from "./runner";
import type { SessionHost } from "./session-host";
import type { WorkspaceFsHost } from "./workspace/fs";

const CLOSE_GRACE_MS = 10_000;
const KILL_ALL_GRACE_MS = 35_000;

export function monitorRunner(
  journal: Journal,
  attached: () => ServerConnection | undefined,
  log: (message: string) => void,
): () => void {
  const loopDelay = monitorEventLoopDelay({ resolution: 20 });
  loopDelay.enable();
  const diagnostics = setInterval(() => {
    const eventLoopMaxMs = Math.round(loopDelay.max / 1e6);
    loopDelay.reset();
    const { appendCount, appendMaxMs, journalQueuedBytes } = journal.takeAppendDiagnostics();
    const { replayMaxMs = 0, socketQueuedBytes = 0 } = attached()?.takeDiagnostics() ?? {};
    if (
      appendCount ||
      replayMaxMs ||
      journalQueuedBytes ||
      socketQueuedBytes ||
      eventLoopMaxMs >= 100
    ) {
      log(
        `runner diagnostics: eventLoopMaxMs=${eventLoopMaxMs} appendCount=${appendCount} appendMaxMs=${appendMaxMs.toFixed(1)} replayMaxMs=${replayMaxMs.toFixed(1)} journalQueuedBytes=${journalQueuedBytes} socketQueuedBytes=${socketQueuedBytes}`,
      );
    }
  }, 60_000).unref();
  return () => {
    clearInterval(diagnostics);
    loopDelay.disable();
  };
}

async function exceeded(
  work: Promise<unknown>,
  deadlineMs: number,
  onError: (error: unknown) => void,
): Promise<boolean> {
  let timer: NodeJS.Timeout | undefined;
  try {
    return await Promise.race([
      work.then(
        () => false,
        (error: unknown) => {
          onError(error);
          return false;
        },
      ),
      new Promise<boolean>((resolve) => {
        timer = setTimeout(() => resolve(true), deadlineMs);
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
}

export async function closeRunnerProcesses({
  files,
  host,
  terminals,
  browserManager,
  supervisor,
  opts,
  log,
}: {
  files: WorkspaceFsHost;
  host: SessionHost;
  terminals: TerminalHost;
  browserManager: BrowserManager;
  supervisor: ProcessSupervisor;
  opts: Pick<StartRunnerOptions, "closeGraceMs" | "killAllGraceMs" | "sweepDescendants"> & {
    superseded?: boolean;
  };
  log: (message: string) => void;
}): Promise<void> {
  const graceful = (async () => {
    files.closeAll();
    await Promise.allSettled([
      host.closeAll(),
      terminals.closeAll(),
      browserManager.shutdown().catch((error: unknown) => log(`browser: ${String(error)}`)),
    ]);
  })();
  const graceMs = opts.superseded ? 0 : (opts.closeGraceMs ?? CLOSE_GRACE_MS);
  if (await exceeded(graceful, graceMs, (error) => log(`closing sessions: ${String(error)}`))) {
    if (!opts.superseded) {
      log(`sessions did not close within ${graceMs} ms; ending their processes`);
    }
    files.closeAll();
  }
  const killGraceMs = opts.killAllGraceMs ?? KILL_ALL_GRACE_MS;
  const killing = supervisor.killAll(opts.sweepDescendants ?? false);
  if (
    await exceeded(killing, killGraceMs, (error) => log(`stopping processes: ${String(error)}`))
  ) {
    log(`processes did not stop within ${killGraceMs} ms; continuing shutdown`);
  }
}
