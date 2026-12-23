import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  DEFAULT_MAX_MOUNTED_SESSIONS,
  DEFAULT_MAX_TOTAL_BYTES,
  type ObjectUrlAdapter,
  type RevokedObjectUrl,
  type SessionEvictionEvent,
  SessionMemoryManager,
  TrackedObjectUrlRegistry,
} from "../src/lib/bounded-session-memory";

function createFakeObjectUrlAdapter(opts?: { failRevokeUrls?: ReadonlySet<string> }) {
  let seq = 0;
  const live = new Set<string>();
  const created: string[] = [];
  const revoked: string[] = [];
  const revokeAttempts: string[] = [];
  const revokeCounts = new Map<string, number>();

  const adapter: ObjectUrlAdapter = {
    createObjectURL: () => {
      seq += 1;
      const url = `blob:codeden-studio/${seq}`;
      live.add(url);
      created.push(url);
      return url;
    },
    revokeObjectURL: (url: string) => {
      revokeAttempts.push(url);
      if (opts?.failRevokeUrls?.has(url)) {
        throw new Error(`revoke failed for ${url}`);
      }
      revoked.push(url);
      revokeCounts.set(url, (revokeCounts.get(url) ?? 0) + 1);
      live.delete(url);
    },
  };

  return { adapter, live, created, revoked, revokeAttempts, revokeCounts };
}

describe("SessionMemoryManager", () => {
  it("enforces LRU session and byte caps, preserves activeSessionId, handles remount replace, and does not let background updateBytes bump viewed sessions", () => {
    const managerEvents: SessionEvictionEvent<{ label: string }>[] = [];
    const entryDisposals: Array<{ id: string; reason: string; label: string }> = [];
    const manager = new SessionMemoryManager<{ label: string }>({
      onEvict: (ev) => managerEvents.push(ev),
    });

    expect(manager.maxMountedSessions).toBe(DEFAULT_MAX_MOUNTED_SESSIONS);
    expect(manager.maxTotalBytes).toBe(DEFAULT_MAX_TOTAL_BYTES);

    manager.mount({
      sessionId: "s-active",
      state: { label: "active-v1" },
      byteSize: 1024,
      onEvict: (ev) =>
        entryDisposals.push({ id: ev.sessionId, reason: ev.reason, label: ev.state.label }),
    });
    manager.setActiveSession("s-active");

    const replaceEvents = manager.mount({
      sessionId: "s-active",
      state: { label: "active-v2" },
      byteSize: 1024,
      onEvict: (ev) =>
        entryDisposals.push({ id: ev.sessionId, reason: ev.reason, label: ev.state.label }),
    });
    expect(replaceEvents).toHaveLength(1);
    expect(replaceEvents[0]).toMatchObject({
      sessionId: "s-active",
      reason: "replace",
      state: { label: "active-v1" },
    });
    expect(entryDisposals).toEqual([{ id: "s-active", reason: "replace", label: "active-v1" }]);

    manager.mount({
      sessionId: "s-old",
      state: { label: "old" },
      byteSize: 1024,
      onEvict: (ev) =>
        entryDisposals.push({ id: ev.sessionId, reason: ev.reason, label: ev.state.label }),
    });
    manager.mount({
      sessionId: "s-mid",
      state: { label: "mid" },
      byteSize: 1024,
      onEvict: (ev) =>
        entryDisposals.push({ id: ev.sessionId, reason: ev.reason, label: ev.state.label }),
    });

    expect(manager.touch("s-old")).toBe(true);
    expect(manager.touch("missing")).toBe(false);

    const evicted1 = manager.mount({
      sessionId: "s-new",
      state: { label: "new" },
      byteSize: 1024,
      onEvict: (ev) =>
        entryDisposals.push({ id: ev.sessionId, reason: ev.reason, label: ev.state.label }),
    });

    expect(evicted1.map((e) => e.sessionId)).toEqual(["s-mid"]);
    expect(evicted1[0]?.reason).toBe("lru_session_cap");
    expect(manager.has("s-active")).toBe(true);
    expect(manager.has("s-old")).toBe(true);
    expect(manager.has("s-new")).toBe(true);
    expect(manager.has("s-mid")).toBe(false);
    expect(manager.unmount("s-new")).toBe(true);
    expect(manager.unmount("s-new")).toBe(false);
    expect(manager.stats().evictedCount).toBe(1);
    expect(manager.stats().unmountedCount).toBe(1);
    expect(managerEvents.map((e) => `${e.sessionId}:${e.reason}`)).toEqual([
      "s-active:replace",
      "s-mid:lru_session_cap",
      "s-new:unmount",
    ]);

    const tight = new SessionMemoryManager<number>({
      maxMountedSessions: 5,
      maxTotalBytes: 1000,
    });
    tight.mount({ sessionId: "pinned", state: 1, byteSize: 400 });
    tight.setActiveSession("pinned");
    tight.mount({ sessionId: "bg-noisy", state: 2, byteSize: 200 });
    tight.mount({ sessionId: "user-viewed", state: 3, byteSize: 300 });
    expect(tight.get("user-viewed")).toBe(3);

    const byteEvictions = tight.updateBytes("bg-noisy", 400);
    expect(byteEvictions.map((e) => e.sessionId)).toEqual(["bg-noisy"]);
    expect(tight.has("user-viewed")).toBe(true);
    expect(tight.has("pinned")).toBe(true);
    expect(tight.byteSize).toBe(700);

    tight.updateBytes("pinned", 1500);
    expect(tight.has("pinned")).toBe(true);
    expect(tight.has("user-viewed")).toBe(false);

    const switchedEvictions = tight.setActiveSession(null);
    expect(switchedEvictions.map((e) => e.sessionId)).toEqual(["pinned"]);
    expect(switchedEvictions[0]?.reason).toBe("lru_byte_cap");
    expect(tight.mountedCount).toBe(0);
    expect(tight.byteSize).toBe(0);
  });

  it("coordinates with TrackedObjectUrlRegistry and never leaks remaining cleanups even when onEvict and onEvictError throw", () => {
    const fake = createFakeObjectUrlAdapter();
    const urls = new TrackedObjectUrlRegistry({ adapter: fake.adapter });
    const cleaned: string[] = [];
    const manager = new SessionMemoryManager<string>({
      maxMountedSessions: 3,
      objectUrls: urls,
      onEvictError: (_err, sid) => {
        throw new Error(`handler failed for ${sid}`);
      },
    });

    manager.mount({
      sessionId: "studio-1",
      state: "xterm-1",
      byteSize: 100,
      onEvict: () => {
        cleaned.push("studio-1");
        throw new Error("xterm-1 dispose failed");
      },
    });
    const u1 = urls.create("studio-1", new Blob(["img1"]));

    manager.mount({
      sessionId: "studio-2",
      state: "xterm-2",
      byteSize: 100,
      onEvict: () => {
        cleaned.push("studio-2");
        throw new Error("xterm-2 dispose failed");
      },
    });
    const u2 = urls.create("studio-2", new Blob(["img2"]));

    manager.mount({
      sessionId: "studio-3",
      state: "xterm-3",
      byteSize: 100,
      onEvict: () => {
        cleaned.push("studio-3");
      },
    });
    const u3 = urls.create("studio-3", new Blob(["img3"]));

    let thrown: unknown;
    try {
      manager.dispose();
    } catch (err) {
      thrown = err;
    }

    expect(thrown).toBeInstanceOf(AggregateError);
    expect(manager.disposed).toBe(true);
    expect(urls.disposed).toBe(true);
    expect(cleaned).toEqual(["studio-1", "studio-2", "studio-3"]);
    expect(fake.live.size).toBe(0);
    expect(fake.revokeCounts.get(u1)).toBe(1);
    expect(fake.revokeCounts.get(u2)).toBe(1);
    expect(fake.revokeCounts.get(u3)).toBe(1);
    expect(manager.dispose()).toEqual([]);
    expect(() => manager.mount({ sessionId: "after", state: "x" })).toThrow();
  });

  it("synchronizes activeSessionId pin state into TrackedObjectUrlRegistry on activate, unmount, and dispose", () => {
    const fake = createFakeObjectUrlAdapter();
    const urls = new TrackedObjectUrlRegistry({
      maxPerSession: 2,
      maxGlobal: 2,
      adapter: fake.adapter,
    });
    const manager = new SessionMemoryManager<string>({
      maxMountedSessions: 3,
      objectUrls: urls,
    });

    manager.mount({ sessionId: "sA", state: "A", byteSize: 10 });
    manager.mount({ sessionId: "sB", state: "B", byteSize: 10 });
    manager.setActiveSession("sA");
    expect(urls.pinnedSessionId).toBe("sA");

    const uA = urls.create("sA", new Blob(["a"]));
    const uB = urls.create("sB", new Blob(["b"]));
    const uC = urls.create("sC", new Blob(["c"]));

    expect(urls.has(uA)).toBe(true);
    expect(urls.has(uB)).toBe(false);
    expect(urls.has(uC)).toBe(true);

    expect(manager.unmount("sA")).toBe(true);
    expect(urls.pinnedSessionId).toBeNull();
    expect(urls.has(uA)).toBe(false);

    manager.setActiveSession("sB");
    expect(urls.pinnedSessionId).toBe("sB");
    manager.dispose();
    expect(urls.pinnedSessionId).toBeNull();
    expect(urls.disposed).toBe(true);
  });
});

describe("TrackedObjectUrlRegistry", () => {
  it("enforces per-session, global, and byte LRU limits while protecting the pinned active session and revoking every URL once", () => {
    const fake = createFakeObjectUrlAdapter();
    const events: RevokedObjectUrl[] = [];
    const registry = new TrackedObjectUrlRegistry({
      maxPerSession: 2,
      maxGlobal: 3,
      maxTotalBytes: 12,
      adapter: fake.adapter,
      onRevoke: (rec) => events.push(rec),
    });

    registry.setPinnedSession("sActive");
    const act1 = registry.create("sActive", new Blob(["1234"]));
    const bg1 = registry.create("sBg1", new Blob(["5678"]));
    const bg2 = registry.create("sBg2", new Blob(["9012"]));

    const bg3 = registry.create("sBg3", new Blob(["abcd"]));
    expect(registry.has(act1)).toBe(true);
    expect(registry.has(bg1)).toBe(false);
    expect(registry.has(bg2)).toBe(true);
    expect(registry.has(bg3)).toBe(true);
    expect(events.at(-1)).toMatchObject({ url: bg1, sessionId: "sBg1", reason: "global_lru" });

    expect(registry.touch(bg2)).toBe(true);
    const act2 = registry.create("sActive", new Blob(["efgh"]), 4);
    expect(registry.has(act1)).toBe(true);
    expect(registry.has(act2)).toBe(true);
    expect(registry.has(bg3)).toBe(false);
    expect(registry.has(bg2)).toBe(true);

    const act3 = registry.create("sActive", new Blob(["ijkl"]));
    expect(registry.has(act1)).toBe(false);
    expect(registry.has(act2)).toBe(true);
    expect(registry.has(act3)).toBe(true);
    expect(events.at(-1)).toMatchObject({ url: act1, sessionId: "sActive", reason: "session_lru" });

    expect(() => registry.create("sBg2", new Blob(["x".repeat(13)]))).toThrow(RangeError);
    expect(registry.activeCount).toBe(3);

    expect(registry.revoke(bg2)).toBe(true);
    expect(registry.revoke(bg2)).toBe(false);

    expect(registry.revokeSession("sActive")).toBe(2);
    expect(registry.revokeSession("sActive")).toBe(0);
    expect(registry.dispose()).toBe(0);
    expect(fake.live.size).toBe(0);
    for (const url of fake.created) {
      expect(fake.revokeCounts.get(url)).toBe(1);
    }
    expect(registry.stats()).toMatchObject({
      activeCount: 0,
      sessionCount: 0,
      totalBytes: 0,
      createdCount: fake.created.length,
      revokedCount: fake.created.length,
      revokeFailedCount: 0,
      disposed: true,
    });
    expect(() => registry.create("sC", new Blob(["no"]))).toThrow();
  });

  it("evicts before createObjectURL so eviction errors never orphan new URLs, rejects empty/duplicate URLs, and revokes all remaining URLs when handlers throw", () => {
    const failing = createFakeObjectUrlAdapter({
      failRevokeUrls: new Set(["blob:codeden-studio/1"]),
    });
    const registry = new TrackedObjectUrlRegistry({
      maxPerSession: 1,
      maxGlobal: 1,
      adapter: failing.adapter,
    });
    const u1 = registry.create("s1", new Blob(["a"]));
    expect(u1).toBe("blob:codeden-studio/1");

    expect(() => registry.create("s1", new Blob(["b"]))).toThrow("revoke failed");
    expect(failing.created).toEqual(["blob:codeden-studio/1"]);
    expect(registry.activeCount).toBe(0);
    expect(registry.stats().revokedCount).toBe(0);
    expect(registry.stats().revokeFailedCount).toBe(1);

    const multiFail = createFakeObjectUrlAdapter({
      failRevokeUrls: new Set(["blob:codeden-studio/1"]),
    });
    const leakyGuard = new TrackedObjectUrlRegistry({
      adapter: multiFail.adapter,
      onRevokeError: (_err, url) => {
        throw new Error(`onRevokeError exploded for ${url}`);
      },
    });
    const m1 = leakyGuard.create("s", new Blob(["1"]));
    const m2 = leakyGuard.create("s", new Blob(["2"]));
    const m3 = leakyGuard.create("s", new Blob(["3"]));

    expect(() => leakyGuard.dispose()).toThrow("onRevokeError exploded");
    expect(multiFail.revokeAttempts).toEqual([m1, m2, m3]);
    expect(multiFail.live.has(m2)).toBe(false);
    expect(multiFail.live.has(m3)).toBe(false);
    expect(leakyGuard.activeCount).toBe(0);
    expect(leakyGuard.stats().revokedCount).toBe(2);
    expect(leakyGuard.stats().revokeFailedCount).toBe(1);

    const badAdapter = new TrackedObjectUrlRegistry({
      adapter: {
        createObjectURL: () => "",
        revokeObjectURL: () => undefined,
      },
    });
    expect(() => badAdapter.create("s", new Blob(["x"]))).toThrow("empty URL");

    const dupAdapter = new TrackedObjectUrlRegistry({
      adapter: {
        createObjectURL: () => "blob:same",
        revokeObjectURL: () => undefined,
      },
    });
    dupAdapter.create("s", new Blob(["x"]));
    expect(() => dupAdapter.create("s", new Blob(["y"]))).toThrow("Duplicate object URL");
  });
});

describe("browser-safety and boundary invariants", () => {
  it("contains zero Node built-ins, zero Buffer/process globals, zero .agent-flow/ writes, and zero comments in bounded-session-memory.ts", () => {
    const sourcePath = resolve(__dirname, "../src/lib/bounded-session-memory.ts");
    const source = readFileSync(sourcePath, "utf8");
    expect(source).not.toMatch(/["']node:/);
    expect(source).not.toMatch(
      /\bfrom\s+["'](?:fs|path|crypto|os|child_process|buffer|stream|url|worker_threads)["']/,
    );
    expect(source).not.toMatch(/\b(?:process|Buffer)\b/);
    expect(source).not.toContain(".agent-flow");
    expect(source).not.toMatch(/\/\/|\/\*/);
  });
});
