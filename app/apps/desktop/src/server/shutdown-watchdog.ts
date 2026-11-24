export const DEFAULT_SHUTDOWN_DEADLINE_MS = 10_000;

export interface ShutdownWatchdogOptions {
  hasIpc: boolean;
  isConnected: () => boolean;
  close: (stopRunner: boolean) => Promise<void>;
  exit: (code: number) => void;
  deadlineMs?: number;
  onLog?: (message: string) => void;
  onError?: (error: unknown) => void;
}

export interface ShutdownWatchdog {
  readonly isClosing: boolean;
  markClosing(): void;
  requestClose(stopRunner: boolean): void;
  onDisconnect(): void;
  onSignal(signal: string): void;
  checkInitialConnection(): void;
  dispose(): void;
}

export function createShutdownWatchdog(opts: ShutdownWatchdogOptions): ShutdownWatchdog {
  const deadlineMs = opts.deadlineMs ?? DEFAULT_SHUTDOWN_DEADLINE_MS;
  let closing = false;
  let exited = false;
  let deadlineTimer: ReturnType<typeof setTimeout> | undefined;

  const clearDeadline = () => {
    if (!deadlineTimer) return;
    clearTimeout(deadlineTimer);
    deadlineTimer = undefined;
  };

  const finish = (code: number) => {
    if (exited) return;
    exited = true;
    clearDeadline();
    opts.exit(code);
  };

  const armDeadline = () => {
    if (deadlineTimer || !Number.isFinite(deadlineMs) || deadlineMs <= 0) return;
    deadlineTimer = setTimeout(() => {
      deadlineTimer = undefined;
      opts.onLog?.(`server: shutdown timed out after ${deadlineMs}ms; forcing exit`);
      finish(1);
    }, deadlineMs);
    deadlineTimer.unref?.();
  };

  const requestClose = (stopRunner: boolean) => {
    if (closing) {
      armDeadline();
      return;
    }
    closing = true;
    armDeadline();
    void opts.close(stopRunner).then(
      () => finish(0),
      (error: unknown) => {
        opts.onError?.(error);
        finish(1);
      },
    );
  };

  return {
    get isClosing() {
      return closing;
    },
    markClosing() {
      closing = true;
      armDeadline();
    },
    requestClose,
    onDisconnect() {
      opts.onLog?.("server: parent IPC disconnected; shutting down");
      requestClose(false);
    },
    onSignal(signal: string) {
      opts.onLog?.(`server: received ${signal}`);
      if (closing) {
        finish(1);
        return;
      }
      requestClose(false);
    },
    checkInitialConnection() {
      if (opts.hasIpc && !opts.isConnected()) {
        opts.onLog?.("server: parent IPC already disconnected at startup; shutting down");
        requestClose(false);
      }
    },
    dispose() {
      clearDeadline();
    },
  };
}
