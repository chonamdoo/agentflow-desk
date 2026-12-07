import { type Item, isAgentEnvelope } from "@codeden/contracts";
import { useEffect, useMemo, useSyncExternalStore } from "react";
import { onLiveEvent } from "@/lib/realtime";
import {
  type AgentActivity,
  activityOf,
  NO_ACTIVITY,
  nextChange,
  noteActivity,
  tickActivity,
} from "../scene/activity";

export class ActivityStore {
  private bySession = new Map<string, AgentActivity>();
  private listeners = new Set<() => void>();
  private version = 0;
  private timer = 0;

  constructor(private readonly clock: () => number = Date.now) {}

  note(sessionId: string, item: Item) {
    const activity = activityOf(item);
    if (!activity) return;
    const before = this.bySession.get(sessionId) ?? NO_ACTIVITY;
    const after = noteActivity(before, activity, this.clock());
    if (after === before) return;
    this.bySession.set(sessionId, after);
    this.changed();
  }

  get(sessionId: string | null): AgentActivity {
    return (sessionId && this.bySession.get(sessionId)) || NO_ACTIVITY;
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  getVersion = () => this.version;

  dispose() {
    window.clearTimeout(this.timer);
    this.listeners.clear();
  }

  private changed() {
    this.version += 1;
    for (const l of this.listeners) l();
    this.schedule();
  }

  private schedule() {
    window.clearTimeout(this.timer);
    const now = this.clock();
    let next = Number.POSITIVE_INFINITY;
    for (const s of this.bySession.values()) next = Math.min(next, nextChange(s, now) ?? next);
    if (next === Number.POSITIVE_INFINITY) return;
    this.timer = window.setTimeout(() => this.tick(), Math.max(16, next - now));
  }

  private tick() {
    const now = this.clock();
    for (const [id, s] of this.bySession) this.bySession.set(id, tickActivity(s, now));
    this.changed();
  }
}

export function useAgentActivity(sessionIds: readonly string[]): ActivityStore {
  const store = useMemo(() => new ActivityStore(), []);
  useEffect(() => () => store.dispose(), [store]);
  const key = [...sessionIds].sort().join(",");
  useEffect(() => {
    const ids = key ? key.split(",") : [];
    if (ids.length === 0) return;
    const watched = new Set(ids);
    return onLiveEvent((env) => {
      if (!isAgentEnvelope(env) || !watched.has(env.sessionId)) return;
      const e = env.payload;
      if (e.type === "item.started" || e.type === "item.updated" || e.type === "item.completed")
        store.note(env.sessionId, e.item);
    });
  }, [store, key]);
  return store;
}

export function useActivityVersion(store: ActivityStore): number {
  return useSyncExternalStore(store.subscribe, store.getVersion, store.getVersion);
}
