import { type ExpiryDeadline, MAX_EXPIRY_RECHECK_MS, remainingPreviewMs } from "./page-preview";

export interface ExpiryMonitorEnv {
  readonly nowMonotonic: () => number;
  readonly nowWall: () => number;
  readonly isVisible: () => boolean;
  readonly setTimeout: (cb: () => void, ms: number) => number;
  readonly clearTimeout: (id: number) => void;
  readonly addWindowListener: (type: "focus" | "pageshow", cb: () => void) => void;
  readonly removeWindowListener: (type: "focus" | "pageshow", cb: () => void) => void;
  readonly addDocumentListener: (type: "visibilitychange" | "resume", cb: () => void) => void;
  readonly removeDocumentListener: (type: "visibilitychange" | "resume", cb: () => void) => void;
}

export interface ExpiryMonitor {
  readonly isExpired: () => boolean;
  readonly evaluate: () => boolean;
  readonly dispose: () => void;
}

export interface ExpiryStore {
  readonly subscribe: (notify: () => void) => () => void;
  readonly getSnapshot: () => boolean;
}

const browserEnv: ExpiryMonitorEnv = {
  nowMonotonic: () => performance.now(),
  nowWall: () => Date.now(),
  isVisible: () => typeof document === "undefined" || document.visibilityState !== "hidden",
  setTimeout: (cb, ms) => window.setTimeout(cb, ms),
  clearTimeout: (id) => window.clearTimeout(id),
  addWindowListener: (type, cb) => window.addEventListener(type, cb),
  removeWindowListener: (type, cb) => window.removeEventListener(type, cb),
  addDocumentListener: (type, cb) => document.addEventListener(type, cb),
  removeDocumentListener: (type, cb) => document.removeEventListener(type, cb),
};

export function createExpiryMonitor(
  deadline: ExpiryDeadline | null,
  onExpired: () => void,
  env: ExpiryMonitorEnv = browserEnv,
): ExpiryMonitor {
  if (deadline === null) {
    return {
      isExpired: () => false,
      evaluate: () => false,
      dispose: () => {},
    };
  }

  let expired = false;
  let disposed = false;
  let listenersAttached = false;
  let timerId: number | null = null;

  const clearTimer = () => {
    if (timerId !== null) {
      env.clearTimeout(timerId);
      timerId = null;
    }
  };

  const handleWake = () => {
    evaluate();
  };

  const detachListeners = () => {
    if (!listenersAttached) return;
    listenersAttached = false;
    env.removeWindowListener("focus", handleWake);
    env.removeWindowListener("pageshow", handleWake);
    env.removeDocumentListener("visibilitychange", handleWake);
    env.removeDocumentListener("resume", handleWake);
  };

  const evaluate = (): boolean => {
    clearTimer();
    if (disposed) return expired;
    if (expired) return true;
    const remaining = remainingPreviewMs(deadline, {
      monotonic: env.nowMonotonic(),
      wall: env.nowWall(),
    });
    if (remaining <= 0) {
      expired = true;
      detachListeners();
      onExpired();
      return true;
    }
    if (!env.isVisible()) {
      return false;
    }
    const delay = Math.max(1, Math.min(Math.ceil(remaining), MAX_EXPIRY_RECHECK_MS));
    timerId = env.setTimeout(evaluate, delay);
    return false;
  };

  listenersAttached = true;
  env.addWindowListener("focus", handleWake);
  env.addWindowListener("pageshow", handleWake);
  env.addDocumentListener("visibilitychange", handleWake);
  env.addDocumentListener("resume", handleWake);
  evaluate();

  return {
    isExpired: () => expired,
    evaluate,
    dispose: () => {
      if (disposed) return;
      disposed = true;
      clearTimer();
      detachListeners();
    },
  };
}

export function createExpiryStore(
  deadline: ExpiryDeadline | null,
  env: ExpiryMonitorEnv = browserEnv,
): ExpiryStore {
  if (deadline === null) {
    return {
      subscribe: () => () => {},
      getSnapshot: () => false,
    };
  }

  let latched = false;

  const getSnapshot = (): boolean => {
    if (latched) return true;
    const remaining = remainingPreviewMs(deadline, {
      monotonic: env.nowMonotonic(),
      wall: env.nowWall(),
    });
    if (remaining <= 0) {
      latched = true;
      return true;
    }
    return false;
  };

  const subscribe = (notify: () => void): (() => void) => {
    if (getSnapshot()) {
      return () => {};
    }
    const monitor = createExpiryMonitor(
      deadline,
      () => {
        latched = true;
        notify();
      },
      env,
    );
    return () => {
      monitor.dispose();
    };
  };

  return { subscribe, getSnapshot };
}
