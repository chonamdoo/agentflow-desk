import { useRef, useSyncExternalStore } from "react";

const TICK_MS = 1000;
const listeners = new Set<() => void>();
let now = 0;
let timer: ReturnType<typeof setInterval> | undefined;

const hidden = () => typeof document !== "undefined" && document.hidden;

function tick() {
  now = Date.now();
  for (const listener of listeners) listener();
}

function sync() {
  const run = listeners.size > 0 && !hidden();
  if (run && timer === undefined) {
    now = Date.now();
    timer = setInterval(tick, TICK_MS);
  } else if (!run && timer !== undefined) {
    clearInterval(timer);
    timer = undefined;
  }
}

function onVisibility() {
  sync();
  if (timer !== undefined) tick();
}

function subscribe(listener: () => void) {
  if (listeners.size === 0 && typeof document !== "undefined") {
    document.addEventListener("visibilitychange", onVisibility);
  }
  listeners.add(listener);
  sync();
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", onVisibility);
    }
    sync();
  };
}

const idle = () => () => undefined;

export function useSecondClock(ticking: boolean): number {
  const last = useRef(0);
  if (last.current === 0) last.current = Date.now();
  const value = useSyncExternalStore(
    ticking ? subscribe : idle,
    ticking ? () => (timer === undefined ? last.current : now) : () => last.current,
  );
  last.current = value;
  return value;
}
