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

function createFakeObjectUrlAdapter() {
  let seq = 0;
  const live = new Set<string>();
  const created: string[] = [];
  const revoked: string[] = [];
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
      revoked.push(url);
      revokeCounts.set(url, (revokeCounts.get(url) ?? 0) + 1);
      live.delete(url);
    },
  };

  return { adapter, live, created, revoked, revokeCounts };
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
    expect(topPage.needsRemoteFetch).toBe(true);
    expect(topPage.missingBeforeOffset).toBe(ring.startOffset);
    expect(topPage.hasMoreBefore).toBe(true);
  });

  it("supports on-demand scroll-up page prepending without exceeding caps and enforces oversize policy", () => {
    const ring = new BoundedStreamRingBuffer<string>({
      maxEntries: 4,
      maxBytes: 20,
      oversizePolicy: "drop",
    });

    for (let i = 0; i < 6; i++) {
      ring.push(`row${i}`);
    }
    expect(ring.toArray()).toEqual(["row2", "row3", "row4", "row5"]);
    expect(ring.droppedHeadCount).toBe(2);

    const droppedOversize = ring.push("x".repeat(25));
    expect(droppedOversize).toEqual({
      accepted: false,
      evictedCount: 0,
      evictedBytes: 0,
      oversized: true,
    });
    expect(ring.droppedOversizeCount).toBe(1);
    expect(ring.byteSize).toBeLessThanOrEqual(20);
    expect(ring.toArray()).toEqual(["row2", "row3", "row4", "row5"]);

    const prepended = ring.prependOlderPage(["row0", "row1"]);
    expect(prepended.prependedCount).toBe(2);
    expect(prepended.evictedTailCount).toBe(2);
    expect(ring.length).toBe(4);
    expect(ring.byteSize).toBeLessThanOrEqual(20);
    expect(ring.droppedHeadCount).toBe(0);
    expect(ring.toArray()).toEqual(["row0", "row1", "row2", "row3"]);

    const strictRing = new BoundedStreamRingBuffer<string>({
      maxEntries: 4,
      maxBytes: 8,
      oversizePolicy: "reject",
    });
    expect(() => strictRing.push("123456789")).toThrow(RangeError);
    expect(strictRing.length).toBe(0);

    ring.clear();
    expect(ring.length).toBe(0);
    expect(ring.byteSize).toBe(0);
    expect(ring.droppedHeadCount).toBe(0);
  });
});

describe("SessionMemoryManager", () => {
  it("enforces LRU session and byte caps while preserving pinned activeSessionId and invoking onEvict deterministically", () => {
    const managerEvents: SessionEvictionEvent<{ label: string }>[] = [];
    const entryDisposals: string[] = [];
    const manager = new SessionMemoryManager<{ label: string }>({
      onEvict: (ev) => managerEvents.push(ev),
    });

    expect(manager.maxMountedSessions).toBe(DEFAULT_MAX_MOUNTED_SESSIONS);
    expect(manager.maxTotalBytes).toBe(DEFAULT_MAX_TOTAL_BYTES);

    manager.mount({
      sessionId: "s-active",
      state: { label: "active" },
      byteSize: 1024,
      onEvict: (ev) => entryDisposals.push(ev.sessionId),
    });
    manager.setActiveSession("s-active");

    manager.mount({
      sessionId: "s-old",
      state: { label: "old" },
      byteSize: 1024,
      onEvict: (ev) => entryDisposals.push(ev.sessionId),
    });
    manager.mount({
      sessionId: "s-mid",
      state: { label: "mid" },
      byteSize: 1024,
      onEvict: (ev) => entryDisposals.push(ev.sessionId),
    });

    expect(manager.get("s-old")).toEqual({ label: "old" });

    const evicted1 = manager.mount({
      sessionId: "s-new",
      state: { label: "new" },
      byteSize: 1024,
      onEvict: (ev) => entryDisposals.push(ev.sessionId),
    });

    expect(evicted1.map((e) => e.sessionId)).toEqual(["s-mid"]);
    expect(evicted1[0]?.reason).toBe("lru_session_cap");
    expect(manager.has("s-active")).toBe(true);
    expect(manager.has("s-old")).toBe(true);
    expect(manager.has("s-new")).toBe(true);
    expect(manager.has("s-mid")).toBe(false);
    expect(entryDisposals).toEqual(["s-mid"]);
    expect(managerEvents.map((e) => e.sessionId)).toEqual(["s-mid"]);

    const tight = new SessionMemoryManager<number>({
      maxMountedSessions: 5,
      maxTotalBytes: 1000,
    });
    tight.mount({ sessionId: "pinned", state: 1, byteSize: 600 });
    tight.setActiveSession("pinned");
    tight.mount({ sessionId: "bg-1", state: 2, byteSize: 300 });
    tight.mount({ sessionId: "bg-2", state: 3, byteSize: 300 });

    expect(tight.has("pinned")).toBe(true);
    expect(tight.has("bg-1")).toBe(false);
    expect(tight.has("bg-2")).toBe(true);
    expect(tight.byteSize).toBe(900);

    tight.mount({ sessionId: "bg-oversize", state: 4, byteSize: 800 });
    expect(tight.has("pinned")).toBe(true);
    expect(tight.has("bg-2")).toBe(false);
    expect(tight.has("bg-oversize")).toBe(false);
    expect(tight.byteSize).toBe(600);

    tight.setActiveSession("pinned");
    tight.updateBytes("pinned", 1500);
    expect(tight.has("pinned")).toBe(true);
    expect(tight.mountedCount).toBe(1);

    const switchedEvictions = tight.setActiveSession(null);
    expect(switchedEvictions.map((e) => e.sessionId)).toEqual(["pinned"]);
    expect(switchedEvictions[0]?.reason).toBe("lru_byte_cap");
    expect(tight.mountedCount).toBe(0);
    expect(tight.byteSize).toBe(0);
  });

  it("coordinates with TrackedObjectUrlRegistry on eviction and isolates cleanup errors during dispose", () => {
    const fake = createFakeObjectUrlAdapter();
    const urls = new TrackedObjectUrlRegistry({ adapter: fake.adapter });
    const errors: string[] = [];
    const cleaned: string[] = [];
    const manager = new SessionMemoryManager<string>({
      maxMountedSessions: 2,
      objectUrls: urls,
      onEvictError: (_err, sid) => errors.push(sid),
    });

    manager.mount({
      sessionId: "studio-1",
      state: "xterm-1",
      byteSize: 100,
      onEvict: () => {
        cleaned.push("studio-1");
        throw new Error("xterm dispose failed");
      },
    });
    const u1 = urls.create("studio-1", new Blob(["img1"]));
    const u2 = urls.create("studio-1", new Blob(["img2"]));

    manager.mount({
      sessionId: "studio-2",
      state: "xterm-2",
      byteSize: 100,
      onEvict: () => cleaned.push("studio-2"),
    });
    const u3 = urls.create("studio-2", new Blob(["img3"]));

    manager.mount({
      sessionId: "studio-3",
      state: "xterm-3",
      byteSize: 100,
      onEvict: () => cleaned.push("studio-3"),
    });
    const u4 = urls.create("studio-3", new Blob(["img4"]));

    expect(manager.has("studio-1")).toBe(false);
    expect(errors).toEqual(["studio-1"]);
    expect(cleaned).toEqual(["studio-1"]);
    expect(fake.live.has(u1)).toBe(false);
    expect(fake.live.has(u2)).toBe(false);
    expect(fake.live.has(u3)).toBe(true);
    expect(fake.live.has(u4)).toBe(true);

    manager.dispose();
    manager.dispose();

    expect(manager.disposed).toBe(true);
    expect(urls.disposed).toBe(true);
    expect(fake.live.size).toBe(0);
    expect(cleaned).toEqual(["studio-1", "studio-2", "studio-3"]);
    for (const url of fake.created) {
      expect(fake.revokeCounts.get(url)).toBe(1);
    }
    expect(() => manager.mount({ sessionId: "after", state: "x" })).toThrow();
  });
});

describe("TrackedObjectUrlRegistry", () => {
  it("enforces per-session, global, and byte LRU limits and revokes every Blob URL exactly once with zero leaks", () => {
    const fake = createFakeObjectUrlAdapter();
    const events: RevokedObjectUrl[] = [];
    const registry = new TrackedObjectUrlRegistry({
      maxPerSession: 2,
      maxGlobal: 3,
      maxTotalBytes: 12,
      adapter: fake.adapter,
      onRevoke: (rec) => events.push(rec),
    });

    const a1 = registry.create("sA", new Blob(["1234"]));
    const a2 = registry.create("sA", new Blob(["5678"]));
    expect(registry.touch(a1)).toBe(true);
    const a3 = registry.create("sA", new Blob(["9012"]));

    expect(registry.has(a2)).toBe(false);
    expect(registry.has(a1)).toBe(true);
    expect(registry.has(a3)).toBe(true);
    expect(events.at(-1)).toMatchObject({ url: a2, sessionId: "sA", reason: "session_lru" });

    const b1 = registry.create("sB", new Blob(["abcd"]));
    expect(registry.activeCount).toBe(3);
    expect(registry.byteSize).toBe(12);

    const b2 = registry.create("sB", new Blob(["efgh"]));
    expect(registry.has(a1)).toBe(false);
    expect(registry.activeCount).toBe(3);
    expect(registry.byteSize).toBe(12);
    expect(events.at(-1)).toMatchObject({ url: a1, sessionId: "sA", reason: "global_lru" });

    expect(() => registry.create("sB", new Blob(["x".repeat(13)]))).toThrow(RangeError);
    expect(registry.activeCount).toBe(3);

    expect(registry.revoke(b1)).toBe(true);
    expect(registry.revoke(b1)).toBe(false);

    const clearedCount = registry.revokeSession("sA");
    expect(clearedCount).toBe(1);
    expect(registry.has(a3)).toBe(false);
    expect(registry.revokeSession("sA")).toBe(0);

    const disposedCount = registry.dispose();
    expect(disposedCount).toBe(1);
    expect(registry.dispose()).toBe(0);
    expect(registry.has(b2)).toBe(false);
    expect(registry.activeCount).toBe(0);
    expect(registry.byteSize).toBe(0);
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
      disposed: true,
    });
    expect(() => registry.create("sC", new Blob(["no"]))).toThrow();
  });
});

describe("browser-safety and boundary invariants", () => {
  it("contains zero node:* imports and zero .agent-flow/ writes in bounded-session-memory.ts", () => {
    const sourcePath = resolve(__dirname, "../src/lib/bounded-session-memory.ts");
    const source = readFileSync(sourcePath, "utf8");
    expect(source).not.toMatch(/["']node:/);
    expect(source).not.toContain(".agent-flow");
    expect(source).not.toMatch(/\/\/|\/\*/);
  });
});
