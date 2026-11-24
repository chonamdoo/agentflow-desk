import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  BoundedStreamRingBuffer,
  DEFAULT_MAX_MOUNTED_SESSIONS,
  DEFAULT_MAX_TOTAL_BYTES,
  type ObjectUrlAdapter,
  type RevokedObjectUrl,
  type SessionEvictionEvent,
  SessionMemoryManager,
  TrackedObjectUrlRegistry,
  utf8ByteLength,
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

describe("BoundedStreamRingBuffer", () => {
  it("handles a 100,000-line stream stress test strictly within maxEntries and maxBytes with exact droppedHeadCount", () => {
    const maxEntries = 256;
    const maxBytes = 8 * 1024;
    const ring = new BoundedStreamRingBuffer<string>({ maxEntries, maxBytes });
    const totalLines = 100_000;

    for (let i = 0; i < totalLines; i++) {
      const line = `line-${String(i).padStart(6, "0")} stdout payload 한국어-${i % 17}\n`;
      const res = ring.push(line);
      expect(res.accepted).toBe(true);
      expect(res.offset).toBe(i);
      expect(ring.length).toBeLessThanOrEqual(maxEntries);
      expect(ring.byteSize).toBeLessThanOrEqual(maxBytes);
    }

    expect(ring.totalAppendedCount).toBe(totalLines);
    expect(ring.droppedHeadCount + ring.length).toBe(totalLines);
    expect(ring.endOffset).toBe(totalLines);
    expect(ring.startOffset).toBe(ring.droppedHeadCount);
    expect(ring.hasDroppedHead).toBe(true);

    const retained = ring.toArray();
    expect(retained.length).toBe(ring.length);
    const recomputedBytes = retained.reduce((sum, item) => sum + utf8ByteLength(item), 0);
    expect(ring.byteSize).toBe(recomputedBytes);
    expect(ring.at(0)).toBe(retained[0]);
    expect(ring.getByOffset(ring.startOffset)).toBe(retained[0]);
    expect(ring.getByOffset(ring.endOffset - 1)).toBe(retained.at(-1));
    expect(ring.getByOffset(ring.startOffset - 1)).toBeUndefined();
    expect(ring.getByOffset(ring.endOffset)).toBeUndefined();
    expect(retained.at(-1)).toContain("line-099999");

    const topPage = ring.getPageWindow(ring.startOffset + 5, 20);
    expect(topPage.entries).toHaveLength(5);
    expect(topPage.startOffset).toBe(ring.startOffset);
    expect(topPage.endOffset).toBe(ring.startOffset + 5);
    expect(topPage.needsRemoteFetch).toBe(true);
    expect(topPage.missingBeforeOffset).toBe(ring.startOffset);
    expect(topPage.hasMoreBefore).toBe(true);

    const belowWindow = ring.getPageWindow(50, 20);
    expect(belowWindow.entries).toEqual([]);
    expect(belowWindow.startOffset).toBe(50);
    expect(belowWindow.endOffset).toBe(50);
    expect(belowWindow.needsRemoteFetch).toBe(true);
    expect(belowWindow.missingBeforeOffset).toBe(50);
    expect(belowWindow.hasMoreBefore).toBe(true);
  });

  it("preserves monotonic logical offsets across scroll-up prepend, tail eviction, stale pages, and oversize drops", () => {
    const ring = new BoundedStreamRingBuffer<string>({
      maxEntries: 4,
      maxBytes: 20,
      oversizePolicy: "drop",
    });

    for (let i = 0; i < 6; i++) {
      ring.push(`row${i}`);
    }
    expect(ring.toArray()).toEqual(["row2", "row3", "row4", "row5"]);
    expect(ring.startOffset).toBe(2);
    expect(ring.endOffset).toBe(6);
    expect(ring.droppedHeadCount).toBe(2);

    expect(() => ring.prependOlderPage(2, ["a", "b", "c"])).toThrow(RangeError);
    const stale = ring.prependOlderPage(1, ["row0"]);
    expect(stale.accepted).toBe(false);
    expect(stale.stale).toBe(true);
    expect(ring.toArray()).toEqual(["row2", "row3", "row4", "row5"]);

    const prepended = ring.prependOlderPage(2, ["row0", "row1"]);
    expect(prepended.accepted).toBe(true);
    expect(prepended.stale).toBe(false);
    expect(prepended.prependedCount).toBe(2);
    expect(prepended.evictedTailCount).toBe(2);
    expect(ring.droppedHeadCount).toBe(0);
    expect(ring.droppedTailCount).toBe(2);
    expect(ring.startOffset).toBe(0);
    expect(ring.endOffset).toBe(6);
    expect(ring.toArray()).toEqual(["row0", "row1", "row2", "row3"]);

    const afterLivePush = ring.push("row6");
    expect(afterLivePush.accepted).toBe(true);
    expect(afterLivePush.offset).toBe(6);
    expect(ring.endOffset).toBe(7);
    expect(ring.getByOffset(4)).toBeUndefined();
    expect(ring.getByOffset(5)).toBeUndefined();
    expect(ring.getByOffset(6)).toBe("row6");

    const gapWindow = ring.getPageWindow(6, 2);
    expect(gapWindow.entries).toEqual([]);
    expect(gapWindow.offsets).toEqual([]);
    expect(gapWindow.needsRemoteFetch).toBe(true);
    expect(gapWindow.missingBeforeOffset).toBe(6);

    const acrossInternalGap = ring.getPageWindow(7, 4);
    expect(acrossInternalGap.entries).toEqual(["row6"]);
    expect(acrossInternalGap.offsets).toEqual([6]);
    expect(acrossInternalGap.startOffset).toBe(6);
    expect(acrossInternalGap.endOffset).toBe(7);
    expect(acrossInternalGap.needsRemoteFetch).toBe(true);
    expect(acrossInternalGap.missingBeforeOffset).toBe(6);

    const oversizeRing = new BoundedStreamRingBuffer<string>({
      maxEntries: 4,
      maxBytes: 8,
      oversizePolicy: "drop",
    });
    expect(oversizeRing.push("a").offset).toBe(0);
    const dropped = oversizeRing.push("123456789");
    expect(dropped).toEqual({
      accepted: false,
      offset: 1,
      evictedCount: 0,
      evictedBytes: 0,
      oversized: true,
    });
    expect(oversizeRing.push("c").offset).toBe(2);
    expect(oversizeRing.endOffset).toBe(3);
    expect(oversizeRing.droppedOversizeCount).toBe(1);
    expect(oversizeRing.getByOffset(0)).toBe("a");
    expect(oversizeRing.getByOffset(1)).toBeUndefined();
    expect(oversizeRing.getByOffset(2)).toBe("c");

    const oversizeWindow = oversizeRing.getPageWindow(3, 3);
    expect(oversizeWindow.entries).toEqual(["a", "c"]);
    expect(oversizeWindow.offsets).toEqual([0, 2]);
    expect(oversizeWindow.needsRemoteFetch).toBe(false);
    expect(oversizeWindow.missingBeforeOffset).toBeNull();
    expect(oversizeWindow.hasMoreBefore).toBe(false);

    const onlyOversizeSpan = oversizeRing.getPageWindow(2, 1);
    expect(onlyOversizeSpan.entries).toEqual([]);
    expect(onlyOversizeSpan.offsets).toEqual([]);
    expect(onlyOversizeSpan.startOffset).toBe(1);
    expect(onlyOversizeSpan.endOffset).toBe(2);
    expect(onlyOversizeSpan.hasMoreBefore).toBe(true);
    expect(onlyOversizeSpan.needsRemoteFetch).toBe(false);
    expect(onlyOversizeSpan.missingBeforeOffset).toBeNull();
    const belowOversizeSpan = oversizeRing.getPageWindow(onlyOversizeSpan.startOffset, 1);
    expect(belowOversizeSpan.entries).toEqual(["a"]);
    expect(belowOversizeSpan.offsets).toEqual([0]);
    expect(belowOversizeSpan.startOffset).toBe(0);
    expect(belowOversizeSpan.hasMoreBefore).toBe(false);

    const prependOversizeRing = new BoundedStreamRingBuffer<string>({
      maxEntries: 4,
      maxBytes: 20,
      oversizePolicy: "drop",
    });
    for (let i = 0; i < 7; i++) {
      prependOversizeRing.push(`r${i}`);
    }
    expect(prependOversizeRing.startOffset).toBe(3);
    const prependWithOversize = prependOversizeRing.prependOlderPage(3, [
      "r0",
      "x".repeat(25),
      "r2",
    ]);
    expect(prependWithOversize.accepted).toBe(true);
    expect(prependWithOversize.prependedCount).toBe(2);
    expect(prependWithOversize.skippedOversizeCount).toBe(1);
    expect(prependWithOversize.startOffset).toBe(0);
    expect(prependOversizeRing.getByOffset(0)).toBe("r0");
    expect(prependOversizeRing.getByOffset(1)).toBeUndefined();
    expect(prependOversizeRing.getByOffset(2)).toBe("r2");

    const afterPrependWindow = prependOversizeRing.getPageWindow(5, 5);
    expect(afterPrependWindow.entries).toEqual(["r0", "r2", "r3", "r4"]);
    expect(afterPrependWindow.offsets).toEqual([0, 2, 3, 4]);
    expect(afterPrependWindow.needsRemoteFetch).toBe(false);
    expect(afterPrependWindow.missingBeforeOffset).toBeNull();

    const strictRing = new BoundedStreamRingBuffer<string>({
      maxEntries: 4,
      maxBytes: 8,
      oversizePolicy: "reject",
    });
    expect(() => strictRing.push("123456789")).toThrow(RangeError);
    expect(strictRing.length).toBe(0);
    expect(strictRing.endOffset).toBe(0);

    const resumedRing = new BoundedStreamRingBuffer<string>({
      maxEntries: 4,
      maxBytes: 32,
      initialOffset: 500,
    });
    expect(resumedRing.push("tail").offset).toBe(500);
    expect(resumedRing.startOffset).toBe(500);
    expect(resumedRing.endOffset).toBe(501);

    resumedRing.clear(900);
    expect(resumedRing.startOffset).toBe(900);
    expect(resumedRing.endOffset).toBe(900);
    expect(resumedRing.push("after-clear").offset).toBe(900);

    ring.clear();
    expect(ring.length).toBe(0);
    expect(ring.byteSize).toBe(0);
    expect(ring.droppedHeadCount).toBe(0);
    expect(ring.droppedTailCount).toBe(0);
    expect(ring.endOffset).toBe(0);
  });

  it("grows backing capacity cleanly when ring head has wrapped past zero and matches TextEncoder UTF-8 byte lengths", () => {
    const ring = new BoundedStreamRingBuffer<string>({
      maxEntries: 128,
      maxBytes: 128,
    });
    for (let i = 0; i < 40; i++) {
      ring.push(`big-${String(i).padStart(6, "0")}`);
    }
    expect(ring.droppedHeadCount).toBe(28);
    expect(ring.length).toBe(12);

    for (let i = 0; i < 80; i++) {
      ring.push(String.fromCharCode(65 + (i % 26)));
    }
    expect(ring.length).toBe(84);
    expect(ring.byteSize).toBe(120);
    const items = ring.toArray();
    expect(items).toHaveLength(84);
    expect(items.slice(0, 4)).toEqual(["big-000036", "big-000037", "big-000038", "big-000039"]);
    expect(items[4]).toBe("A");
    expect(items[83]).toBe(String.fromCharCode(65 + (79 % 26)));
    expect(ring.getByOffset(36)).toBe("big-000036");
    expect(ring.getByOffset(39)).toBe("big-000039");
    expect(ring.getByOffset(40)).toBe("A");
    expect(ring.getByOffset(119)).toBe(String.fromCharCode(65 + (79 % 26)));

    const encoder = new TextEncoder();
    const samples = [
      "",
      "ascii-123",
      "café naïve",
      "한국어 스튜디오 세션",
      "🚀🔥🎬",
      `lone-\ud800-high-\udfff-low`,
    ];
    for (const sample of samples) {
      expect(utf8ByteLength(sample)).toBe(encoder.encode(sample).byteLength);
    }
  });
});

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
