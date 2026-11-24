export const DEFAULT_MAX_MOUNTED_SESSIONS = 3;
export const DEFAULT_MAX_TOTAL_BYTES = 32 * 1024 * 1024;
export const DEFAULT_MAX_URLS_PER_SESSION = 32;
export const DEFAULT_MAX_GLOBAL_URLS = 128;

const INITIAL_RING_CAPACITY = 64;

function assertPositiveSafeInt(value: number, label: string): number {
  if (!Number.isSafeInteger(value) || value < 1) {
    throw new RangeError(`${label} must be a positive safe integer`);
  }
  return value;
}

function assertNonNegativeSafeInt(value: number, label: string): number {
  if (!Number.isSafeInteger(value) || value < 0) {
    throw new RangeError(`${label} must be a non-negative safe integer`);
  }
  return value;
}

function assertSessionId(sessionId: string): string {
  if (typeof sessionId !== "string" || sessionId.trim().length === 0) {
    throw new RangeError("sessionId must be a non-empty string");
  }
  return sessionId;
}

export function utf8ByteLength(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code <= 0x7f) {
      bytes += 1;
    } else if (code <= 0x7ff) {
      bytes += 2;
    } else if (code >= 0xd800 && code <= 0xdbff) {
      const next = i + 1 < text.length ? text.charCodeAt(i + 1) : 0;
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i += 1;
      } else {
        bytes += 3;
      }
    } else {
      bytes += 3;
    }
  }
  return bytes;
}

export function estimateEntryBytes(entry: unknown): number {
  if (typeof entry === "string") return utf8ByteLength(entry);
  if (entry instanceof ArrayBuffer) return entry.byteLength;
  if (ArrayBuffer.isView(entry)) return entry.byteLength;
  if (typeof Blob !== "undefined" && entry instanceof Blob) return entry.size;
  if (entry === null || entry === undefined) return 0;
  if (typeof entry === "number" || typeof entry === "boolean") return 8;
  try {
    const serialized = JSON.stringify(entry);
    return serialized ? utf8ByteLength(serialized) : 0;
  } catch {
    return utf8ByteLength(String(entry));
  }
}

export interface BoundedRingBufferOptions<T> {
  maxEntries: number;
  maxBytes: number;
  initialOffset?: number;
  measureBytes?: (entry: T) => number;
  oversizePolicy?: "drop" | "reject";
}

export interface RingPushResult {
  accepted: boolean;
  offset: number;
  evictedCount: number;
  evictedBytes: number;
  oversized: boolean;
}

export interface RingPageWindow<T> {
  entries: T[];
  offsets: number[];
  startOffset: number;
  endOffset: number;
  hasMoreBefore: boolean;
  needsRemoteFetch: boolean;
  missingBeforeOffset: number | null;
}

export interface RingPrependResult {
  accepted: boolean;
  stale: boolean;
  prependedCount: number;
  skippedOversizeCount: number;
  evictedTailCount: number;
  byteSize: number;
  droppedHeadCount: number;
  droppedTailCount: number;
  startOffset: number;
  endOffset: number;
}

export interface RingBufferSnapshot {
  length: number;
  byteSize: number;
  maxEntries: number;
  maxBytes: number;
  droppedHeadCount: number;
  droppedTailCount: number;
  droppedOversizeCount: number;
  totalAppendedCount: number;
  startOffset: number;
  endOffset: number;
}

export class BoundedStreamRingBuffer<T> {
  readonly maxEntries: number;
  readonly maxBytes: number;
  private readonly initialOffset: number;
  private readonly measureBytes: (entry: T) => number;
  private readonly oversizePolicy: "drop" | "reject";
  private slots: Array<T | undefined>;
  private slotBytes: number[];
  private slotOffsets: number[];
  private slotGapIsRemote: boolean[];
  private capacity: number;
  private head = 0;
  private count = 0;
  private totalBytes = 0;
  private droppedHead = 0;
  private droppedTail = 0;
  private droppedOversize = 0;
  private appended = 0;
  private windowFloor: number;
  private streamEnd: number;
  private pendingRemoteGap = false;

  constructor(options: BoundedRingBufferOptions<T>) {
    this.maxEntries = assertPositiveSafeInt(options.maxEntries, "maxEntries");
    this.maxBytes = assertPositiveSafeInt(options.maxBytes, "maxBytes");
    this.initialOffset = assertNonNegativeSafeInt(options.initialOffset ?? 0, "initialOffset");
    this.measureBytes = options.measureBytes ?? estimateEntryBytes;
    this.oversizePolicy = options.oversizePolicy ?? "drop";
    this.capacity = Math.min(this.maxEntries, INITIAL_RING_CAPACITY);
    this.slots = new Array<T | undefined>(this.capacity);
    this.slotBytes = new Array<number>(this.capacity).fill(0);
    this.slotOffsets = new Array<number>(this.capacity).fill(0);
    this.slotGapIsRemote = new Array<boolean>(this.capacity).fill(false);
    this.windowFloor = this.initialOffset;
    this.streamEnd = this.initialOffset;
  }

  get length(): number {
    return this.count;
  }

  get byteSize(): number {
    return this.totalBytes;
  }

  get droppedHeadCount(): number {
    return this.droppedHead;
  }

  get droppedTailCount(): number {
    return this.droppedTail;
  }

  get droppedOversizeCount(): number {
    return this.droppedOversize;
  }

  get totalAppendedCount(): number {
    return this.appended;
  }

  get startOffset(): number {
    return this.windowFloor;
  }

  get endOffset(): number {
    return this.streamEnd;
  }

  get hasDroppedHead(): boolean {
    return this.droppedHead > 0;
  }

  private growIfNeeded(): void {
    if (this.count < this.capacity || this.capacity >= this.maxEntries) return;
    const nextCapacity = Math.min(this.maxEntries, this.capacity * 2);
    const nextSlots = new Array<T | undefined>(nextCapacity);
    const nextBytes = new Array<number>(nextCapacity).fill(0);
    const nextOffsets = new Array<number>(nextCapacity).fill(0);
    const nextGaps = new Array<boolean>(nextCapacity).fill(false);
    for (let i = 0; i < this.count; i++) {
      const idx = (this.head + i) % this.capacity;
      nextSlots[i] = this.slots[idx];
      nextBytes[i] = this.slotBytes[idx] ?? 0;
      nextOffsets[i] = this.slotOffsets[idx] ?? 0;
      nextGaps[i] = this.slotGapIsRemote[idx] ?? false;
    }
    this.slots = nextSlots;
    this.slotBytes = nextBytes;
    this.slotOffsets = nextOffsets;
    this.slotGapIsRemote = nextGaps;
    this.capacity = nextCapacity;
    this.head = 0;
  }

  private evictHeadOne(): number {
    const evicted = this.slotBytes[this.head] ?? 0;
    this.slots[this.head] = undefined;
    this.slotBytes[this.head] = 0;
    this.slotOffsets[this.head] = 0;
    this.slotGapIsRemote[this.head] = false;
    this.head = (this.head + 1) % this.capacity;
    this.count -= 1;
    this.totalBytes -= evicted;
    this.droppedHead += 1;
    if (this.count > 0) {
      this.slotGapIsRemote[this.head] = false;
      this.windowFloor = this.slotOffsets[this.head] ?? this.streamEnd;
    } else {
      this.windowFloor = this.streamEnd;
    }
    return evicted;
  }

  private evictTailOne(): number {
    const tailIdx = (this.head + this.count - 1) % this.capacity;
    const evicted = this.slotBytes[tailIdx] ?? 0;
    this.slots[tailIdx] = undefined;
    this.slotBytes[tailIdx] = 0;
    this.slotOffsets[tailIdx] = 0;
    this.slotGapIsRemote[tailIdx] = false;
    this.count -= 1;
    this.totalBytes -= evicted;
    this.droppedTail += 1;
    this.pendingRemoteGap = true;
    return evicted;
  }

  push(entry: T): RingPushResult {
    const bytes = assertNonNegativeSafeInt(this.measureBytes(entry), "entryBytes");
    if (bytes > this.maxBytes) {
      if (this.oversizePolicy === "reject") {
        throw new RangeError(`Entry byte size ${bytes} exceeds maxBytes ${this.maxBytes}`);
      }
      const offset = this.streamEnd;
      this.streamEnd += 1;
      this.droppedOversize += 1;
      if (this.count === 0 && !this.pendingRemoteGap) {
        this.windowFloor = this.streamEnd;
      }
      return { accepted: false, offset, evictedCount: 0, evictedBytes: 0, oversized: true };
    }
    let evictedCount = 0;
    let evictedBytes = 0;
    while (
      this.count > 0 &&
      (this.count >= this.maxEntries || this.totalBytes + bytes > this.maxBytes)
    ) {
      evictedBytes += this.evictHeadOne();
      evictedCount += 1;
    }
    this.growIfNeeded();
    const offset = this.streamEnd;
    const tailIdx = (this.head + this.count) % this.capacity;
    this.slots[tailIdx] = entry;
    this.slotBytes[tailIdx] = bytes;
    this.slotOffsets[tailIdx] = offset;
    this.slotGapIsRemote[tailIdx] = this.count > 0 && this.pendingRemoteGap;
    if (this.count === 0) {
      this.windowFloor = Math.min(this.windowFloor, offset);
    }
    this.pendingRemoteGap = false;
    this.count += 1;
    this.totalBytes += bytes;
    this.appended += 1;
    this.streamEnd += 1;
    return { accepted: true, offset, evictedCount, evictedBytes, oversized: false };
  }

  pushMany(entries: Iterable<T>): {
    acceptedCount: number;
    evictedCount: number;
    evictedBytes: number;
    oversizedCount: number;
  } {
    let acceptedCount = 0;
    let evictedCount = 0;
    let evictedBytes = 0;
    let oversizedCount = 0;
    for (const entry of entries) {
      const res = this.push(entry);
      if (res.accepted) acceptedCount += 1;
      if (res.oversized) oversizedCount += 1;
      evictedCount += res.evictedCount;
      evictedBytes += res.evictedBytes;
    }
    return { acceptedCount, evictedCount, evictedBytes, oversizedCount };
  }

  prependOlderPage(beforeOffset: number, olderEntries: readonly T[]): RingPrependResult {
    const safeBefore = assertNonNegativeSafeInt(beforeOffset, "beforeOffset");
    if (olderEntries.length > safeBefore) {
      throw new RangeError(
        `olderEntries length ${olderEntries.length} exceeds beforeOffset ${safeBefore}`,
      );
    }
    if (safeBefore !== this.windowFloor) {
      return {
        accepted: false,
        stale: true,
        prependedCount: 0,
        skippedOversizeCount: 0,
        evictedTailCount: 0,
        byteSize: this.totalBytes,
        droppedHeadCount: this.droppedHead,
        droppedTailCount: this.droppedTail,
        startOffset: this.windowFloor,
        endOffset: this.streamEnd,
      };
    }
    const measured: Array<{ entry: T; bytes: number; offset: number }> = [];
    const baseOffset = safeBefore - olderEntries.length;
    for (let i = 0; i < olderEntries.length; i++) {
      const entry = olderEntries[i] as T;
      const bytes = assertNonNegativeSafeInt(this.measureBytes(entry), "entryBytes");
      if (bytes > this.maxBytes && this.oversizePolicy === "reject") {
        throw new RangeError(`Entry byte size ${bytes} exceeds maxBytes ${this.maxBytes}`);
      }
      measured.push({ entry, bytes, offset: baseOffset + i });
    }
    let prependedCount = 0;
    let skippedOversizeCount = 0;
    let evictedTailCount = 0;
    let newlyPrependedBytes = 0;
    for (let i = measured.length - 1; i >= 0; i--) {
      const item = measured[i];
      if (!item) break;
      if (item.bytes > this.maxBytes) {
        this.droppedOversize += 1;
        skippedOversizeCount += 1;
        this.windowFloor = item.offset;
        continue;
      }
      if (prependedCount >= this.maxEntries || newlyPrependedBytes + item.bytes > this.maxBytes) {
        break;
      }
      while (
        this.count > prependedCount &&
        (this.count >= this.maxEntries || this.totalBytes + item.bytes > this.maxBytes)
      ) {
        this.evictTailOne();
        evictedTailCount += 1;
      }
      if (this.count >= this.maxEntries || this.totalBytes + item.bytes > this.maxBytes) {
        break;
      }
      this.growIfNeeded();
      if (this.count > 0) {
        this.slotGapIsRemote[this.head] = false;
      }
      this.head = (this.head - 1 + this.capacity) % this.capacity;
      this.slots[this.head] = item.entry;
      this.slotBytes[this.head] = item.bytes;
      this.slotOffsets[this.head] = item.offset;
      this.slotGapIsRemote[this.head] = false;
      this.count += 1;
      this.totalBytes += item.bytes;
      this.windowFloor = item.offset;
      prependedCount += 1;
      newlyPrependedBytes += item.bytes;
    }
    const coveredCount = prependedCount + skippedOversizeCount;
    this.droppedHead = Math.max(0, this.droppedHead - coveredCount);
    return {
      accepted: true,
      stale: false,
      prependedCount,
      skippedOversizeCount,
      evictedTailCount,
      byteSize: this.totalBytes,
      droppedHeadCount: this.droppedHead,
      droppedTailCount: this.droppedTail,
      startOffset: this.windowFloor,
      endOffset: this.streamEnd,
    };
  }

  at(index: number): T | undefined {
    if (!Number.isSafeInteger(index) || index < 0 || index >= this.count) return undefined;
    return this.slots[(this.head + index) % this.capacity];
  }

  getByOffset(logicalOffset: number): T | undefined {
    if (!Number.isSafeInteger(logicalOffset) || logicalOffset < 0 || this.count === 0) {
      return undefined;
    }
    let lo = 0;
    let hi = this.count - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >>> 1;
      const idx = (this.head + mid) % this.capacity;
      const offset = this.slotOffsets[idx] ?? -1;
      if (offset === logicalOffset) return this.slots[idx];
      if (offset < logicalOffset) lo = mid + 1;
      else hi = mid - 1;
    }
    return undefined;
  }

  slice(start = 0, end = this.count): T[] {
    const s = Math.max(0, Math.min(this.count, start));
    const e = Math.max(s, Math.min(this.count, end));
    const out = new Array<T>(e - s);
    for (let i = s; i < e; i++) {
      out[i - s] = this.slots[(this.head + i) % this.capacity] as T;
    }
    return out;
  }

  toArray(): T[] {
    return this.slice(0, this.count);
  }

  getPageWindow(beforeOffset: number, limit: number): RingPageWindow<T> {
    const safeLimit = assertPositiveSafeInt(limit, "limit");
    const safeBefore = assertNonNegativeSafeInt(beforeOffset, "beforeOffset");
    const clampedEnd = Math.min(safeBefore, this.streamEnd);
    const requestedStart = Math.max(0, clampedEnd - safeLimit);

    const lastIdx = this.count > 0 ? (this.head + this.count - 1) % this.capacity : -1;
    const lastRetainedOffset = lastIdx >= 0 ? (this.slotOffsets[lastIdx] ?? -1) : -1;
    if (this.pendingRemoteGap && clampedEnd > lastRetainedOffset + 1) {
      return {
        entries: [],
        offsets: [],
        startOffset: clampedEnd,
        endOffset: clampedEnd,
        hasMoreBefore: clampedEnd > 0,
        needsRemoteFetch: true,
        missingBeforeOffset: clampedEnd,
      };
    }

    const revEntries: T[] = [];
    const revOffsets: number[] = [];
    let internalGapBefore: number | null = null;
    let firstAtOrAboveIdx = -1;
    let firstAtOrAbovePos = -1;
    for (let i = this.count - 1; i >= 0; i--) {
      const idx = (this.head + i) % this.capacity;
      const offset = this.slotOffsets[idx] ?? -1;
      if (offset >= clampedEnd) {
        firstAtOrAboveIdx = idx;
        firstAtOrAbovePos = i;
        continue;
      }
      if (offset < requestedStart) break;
      revEntries.push(this.slots[idx] as T);
      revOffsets.push(offset);
      if (i > 0 && this.slotGapIsRemote[idx] && offset > requestedStart) {
        internalGapBefore = offset;
        break;
      }
    }

    if (
      firstAtOrAboveIdx >= 0 &&
      firstAtOrAbovePos > 0 &&
      this.slotGapIsRemote[firstAtOrAboveIdx]
    ) {
      const prevIdx = (this.head + firstAtOrAbovePos - 1) % this.capacity;
      const prevOffset = this.slotOffsets[prevIdx] ?? -1;
      if (clampedEnd > prevOffset + 1) {
        return {
          entries: [],
          offsets: [],
          startOffset: clampedEnd,
          endOffset: clampedEnd,
          hasMoreBefore: clampedEnd > 0,
          needsRemoteFetch: true,
          missingBeforeOffset: clampedEnd,
        };
      }
    }

    revEntries.reverse();
    revOffsets.reverse();
    const firstOffset = revOffsets[0];
    const lastOffset = revOffsets[revOffsets.length - 1];

    if (internalGapBefore !== null) {
      return {
        entries: revEntries,
        offsets: revOffsets,
        startOffset: internalGapBefore,
        endOffset: lastOffset !== undefined ? lastOffset + 1 : clampedEnd,
        hasMoreBefore: internalGapBefore > 0,
        needsRemoteFetch: true,
        missingBeforeOffset: internalGapBefore,
      };
    }

    const needsHeadFetch = requestedStart < this.windowFloor;
    const missingBeforeOffset = needsHeadFetch ? Math.min(clampedEnd, this.windowFloor) : null;
    const windowStart =
      firstOffset !== undefined ? Math.max(requestedStart, this.windowFloor) : clampedEnd;
    const windowEnd = lastOffset !== undefined ? clampedEnd : clampedEnd;
    return {
      entries: revEntries,
      offsets: revOffsets,
      startOffset: firstOffset !== undefined ? Math.min(firstOffset, windowStart) : clampedEnd,
      endOffset: windowEnd,
      hasMoreBefore:
        (firstOffset !== undefined ? Math.min(firstOffset, windowStart) : clampedEnd) > 0,
      needsRemoteFetch: needsHeadFetch,
      missingBeforeOffset,
    };
  }

  snapshot(): RingBufferSnapshot {
    return {
      length: this.count,
      byteSize: this.totalBytes,
      maxEntries: this.maxEntries,
      maxBytes: this.maxBytes,
      droppedHeadCount: this.droppedHead,
      droppedTailCount: this.droppedTail,
      droppedOversizeCount: this.droppedOversize,
      totalAppendedCount: this.appended,
      startOffset: this.windowFloor,
      endOffset: this.streamEnd,
    };
  }

  clear(nextStartOffset?: number): void {
    const floor = assertNonNegativeSafeInt(
      nextStartOffset ?? this.initialOffset,
      "nextStartOffset",
    );
    this.capacity = Math.min(this.maxEntries, INITIAL_RING_CAPACITY);
    this.slots = new Array<T | undefined>(this.capacity);
    this.slotBytes = new Array<number>(this.capacity).fill(0);
    this.slotOffsets = new Array<number>(this.capacity).fill(0);
    this.slotGapIsRemote = new Array<boolean>(this.capacity).fill(false);
    this.head = 0;
    this.count = 0;
    this.totalBytes = 0;
    this.droppedHead = 0;
    this.droppedTail = 0;
    this.droppedOversize = 0;
    this.appended = 0;
    this.windowFloor = floor;
    this.streamEnd = floor;
    this.pendingRemoteGap = false;
  }
}

export type SessionEvictionReason =
  | "lru_session_cap"
  | "lru_byte_cap"
  | "replace"
  | "unmount"
  | "dispose";

export interface SessionEvictionEvent<TState = unknown> {
  sessionId: string;
  reason: SessionEvictionReason;
  freedBytes: number;
  state: TState;
}

export interface SessionMountInput<TState = unknown> {
  sessionId: string;
  state: TState;
  byteSize?: number;
  onEvict?: (event: SessionEvictionEvent<TState>) => void;
}

export interface SessionMemoryManagerOptions<TState = unknown> {
  maxMountedSessions?: number;
  maxTotalBytes?: number;
  objectUrls?: TrackedObjectUrlRegistry;
  onEvict?: (event: SessionEvictionEvent<TState>) => void;
  onEvictError?: (error: unknown, sessionId: string) => void;
}

interface MountedSessionRecord<TState> {
  sessionId: string;
  state: TState;
  byteSize: number;
  onEvict?: (event: SessionEvictionEvent<TState>) => void;
}

export interface SessionMemoryStats {
  mountedCount: number;
  totalBytes: number;
  maxMountedSessions: number;
  maxTotalBytes: number;
  activeSessionId: string | null;
  evictedCount: number;
  unmountedCount: number;
  mountedSessionIds: string[];
  disposed: boolean;
}

export class SessionMemoryManager<TState = unknown> {
  readonly maxMountedSessions: number;
  readonly maxTotalBytes: number;
  private readonly objectUrls?: TrackedObjectUrlRegistry;
  private readonly managerOnEvict?: (event: SessionEvictionEvent<TState>) => void;
  private readonly onEvictError?: (error: unknown, sessionId: string) => void;
  private readonly sessions = new Map<string, MountedSessionRecord<TState>>();
  private activeId: string | null = null;
  private totalBytes = 0;
  private evictedCount = 0;
  private unmountedCount = 0;
  private isDisposed = false;

  constructor(options: SessionMemoryManagerOptions<TState> = {}) {
    this.maxMountedSessions = assertPositiveSafeInt(
      options.maxMountedSessions ?? DEFAULT_MAX_MOUNTED_SESSIONS,
      "maxMountedSessions",
    );
    this.maxTotalBytes = assertPositiveSafeInt(
      options.maxTotalBytes ?? DEFAULT_MAX_TOTAL_BYTES,
      "maxTotalBytes",
    );
    this.objectUrls = options.objectUrls;
    this.managerOnEvict = options.onEvict;
    this.onEvictError = options.onEvictError;
  }

  get disposed(): boolean {
    return this.isDisposed;
  }

  get activeSessionId(): string | null {
    return this.activeId;
  }

  get mountedCount(): number {
    return this.sessions.size;
  }

  get byteSize(): number {
    return this.totalBytes;
  }

  has(sessionId: string): boolean {
    return this.sessions.has(sessionId);
  }

  get(sessionId: string): TState | undefined {
    const rec = this.sessions.get(sessionId);
    if (!rec) return undefined;
    this.promoteLru(rec);
    return rec.state;
  }

  peek(sessionId: string): TState | undefined {
    return this.sessions.get(sessionId)?.state;
  }

  setActiveSession(sessionId: string | null): SessionEvictionEvent<TState>[] {
    if (this.isDisposed) throw new Error("SessionMemoryManager is disposed");
    if (sessionId !== null) assertSessionId(sessionId);
    this.activeId = sessionId;
    if (this.objectUrls && !this.objectUrls.disposed) {
      this.objectUrls.setPinnedSession(sessionId);
    }
    if (sessionId !== null) {
      const existing = this.sessions.get(sessionId);
      if (existing) this.promoteLru(existing);
    }
    return this.evictToLimits();
  }

  touch(sessionId: string): boolean {
    if (this.isDisposed) return false;
    const existing = this.sessions.get(sessionId);
    if (!existing) return false;
    this.promoteLru(existing);
    return true;
  }

  mount(input: SessionMountInput<TState>): SessionEvictionEvent<TState>[] {
    if (this.isDisposed) throw new Error("SessionMemoryManager is disposed");
    const sessionId = assertSessionId(input.sessionId);
    const byteSize = assertNonNegativeSafeInt(input.byteSize ?? 0, "byteSize");
    const existing = this.sessions.get(sessionId);
    const replaced: Array<{
      event: SessionEvictionEvent<TState>;
      entryOnEvict?: (event: SessionEvictionEvent<TState>) => void;
      revokeUrls: boolean;
    }> = [];
    if (existing) {
      const prevState = existing.state;
      const prevOnEvict = existing.onEvict;
      const prevBytes = existing.byteSize;
      this.totalBytes -= prevBytes;
      existing.state = input.state;
      existing.byteSize = byteSize;
      existing.onEvict = input.onEvict;
      this.totalBytes += byteSize;
      this.promoteLru(existing);
      if (!Object.is(prevState, input.state)) {
        replaced.push({
          event: {
            sessionId,
            reason: "replace",
            freedBytes: prevBytes,
            state: prevState,
          },
          entryOnEvict: prevOnEvict,
          revokeUrls: false,
        });
      }
    } else {
      const rec: MountedSessionRecord<TState> = {
        sessionId,
        state: input.state,
        byteSize,
        onEvict: input.onEvict,
      };
      this.sessions.set(sessionId, rec);
      this.totalBytes += byteSize;
    }
    const pendingEvictions = this.collectEvictions(sessionId);
    const allPending = [...replaced, ...pendingEvictions];
    if (allPending.length > 0) this.runEvictionCallbacks(allPending);
    return allPending.map((item) => item.event);
  }

  updateBytes(sessionId: string, byteSize: number): SessionEvictionEvent<TState>[] {
    if (this.isDisposed) throw new Error("SessionMemoryManager is disposed");
    const nextBytes = assertNonNegativeSafeInt(byteSize, "byteSize");
    const existing = this.sessions.get(sessionId);
    if (!existing) {
      throw new RangeError(`Session ${sessionId} is not mounted`);
    }
    this.totalBytes -= existing.byteSize;
    existing.byteSize = nextBytes;
    this.totalBytes += nextBytes;
    return this.evictToLimits();
  }

  unmount(sessionId: string): boolean {
    const existing = this.sessions.get(sessionId);
    if (!existing) return false;
    if (this.activeId === sessionId) {
      this.activeId = null;
      if (this.objectUrls && !this.objectUrls.disposed) {
        this.objectUrls.setPinnedSession(null);
      }
    }
    const evicted = this.detachRecord(existing, "unmount");
    this.runEvictionCallbacks([evicted]);
    return true;
  }

  dispose(): SessionEvictionEvent<TState>[] {
    if (this.isDisposed) return [];
    this.isDisposed = true;
    this.activeId = null;
    if (this.objectUrls && !this.objectUrls.disposed) {
      this.objectUrls.setPinnedSession(null);
    }
    const pending: Array<{
      event: SessionEvictionEvent<TState>;
      entryOnEvict?: (event: SessionEvictionEvent<TState>) => void;
      revokeUrls: boolean;
    }> = [];
    for (const rec of Array.from(this.sessions.values())) {
      pending.push(this.detachRecord(rec, "dispose"));
    }
    const errors: unknown[] = [];
    this.runEvictionCallbacks(pending, errors);
    if (this.objectUrls && !this.objectUrls.disposed) {
      try {
        this.objectUrls.dispose();
      } catch (error) {
        this.reportEvictError(error, "*", errors);
      }
    }
    if (errors.length === 1) throw errors[0];
    if (errors.length > 1) throw new AggregateError(errors, "Errors during session disposal");
    return pending.map((item) => item.event);
  }

  stats(): SessionMemoryStats {
    return {
      mountedCount: this.sessions.size,
      totalBytes: this.totalBytes,
      maxMountedSessions: this.maxMountedSessions,
      maxTotalBytes: this.maxTotalBytes,
      activeSessionId: this.activeId,
      evictedCount: this.evictedCount,
      unmountedCount: this.unmountedCount,
      mountedSessionIds: Array.from(this.sessions.keys()),
      disposed: this.isDisposed,
    };
  }

  private promoteLru(rec: MountedSessionRecord<TState>): void {
    this.sessions.delete(rec.sessionId);
    this.sessions.set(rec.sessionId, rec);
  }

  private detachRecord(
    rec: MountedSessionRecord<TState>,
    reason: SessionEvictionReason,
  ): {
    event: SessionEvictionEvent<TState>;
    entryOnEvict?: (event: SessionEvictionEvent<TState>) => void;
    revokeUrls: boolean;
  } {
    this.sessions.delete(rec.sessionId);
    this.totalBytes -= rec.byteSize;
    if (reason === "lru_session_cap" || reason === "lru_byte_cap") {
      this.evictedCount += 1;
    } else if (reason === "unmount" || reason === "dispose") {
      this.unmountedCount += 1;
    }
    return {
      event: {
        sessionId: rec.sessionId,
        reason,
        freedBytes: rec.byteSize,
        state: rec.state,
      },
      entryOnEvict: rec.onEvict,
      revokeUrls: true,
    };
  }

  private collectEvictions(preferKeepSessionId?: string): Array<{
    event: SessionEvictionEvent<TState>;
    entryOnEvict?: (event: SessionEvictionEvent<TState>) => void;
    revokeUrls: boolean;
  }> {
    const pending: Array<{
      event: SessionEvictionEvent<TState>;
      entryOnEvict?: (event: SessionEvictionEvent<TState>) => void;
      revokeUrls: boolean;
    }> = [];
    const pickReason = (): SessionEvictionReason | null => {
      if (this.sessions.size > this.maxMountedSessions) return "lru_session_cap";
      if (this.totalBytes > this.maxTotalBytes) return "lru_byte_cap";
      return null;
    };
    for (const pass of [0, 1]) {
      let reason = pickReason();
      while (reason !== null) {
        let candidate: MountedSessionRecord<TState> | undefined;
        for (const rec of this.sessions.values()) {
          if (rec.sessionId === this.activeId) continue;
          if (pass === 0 && rec.sessionId === preferKeepSessionId) continue;
          candidate = rec;
          break;
        }
        if (!candidate) break;
        pending.push(this.detachRecord(candidate, reason));
        reason = pickReason();
      }
    }
    return pending;
  }

  private evictToLimits(preferKeepSessionId?: string): SessionEvictionEvent<TState>[] {
    const pending = this.collectEvictions(preferKeepSessionId);
    if (pending.length > 0) this.runEvictionCallbacks(pending);
    return pending.map((item) => item.event);
  }

  private reportEvictError(error: unknown, sessionId: string, errors: unknown[]): void {
    if (!this.onEvictError) {
      errors.push(error);
      return;
    }
    try {
      this.onEvictError(error, sessionId);
    } catch (handlerError) {
      errors.push(handlerError);
    }
  }

  private runEvictionCallbacks(
    pending: ReadonlyArray<{
      event: SessionEvictionEvent<TState>;
      entryOnEvict?: (event: SessionEvictionEvent<TState>) => void;
      revokeUrls: boolean;
    }>,
    collector?: unknown[],
  ): void {
    const errors = collector ?? [];
    for (const { event, entryOnEvict, revokeUrls } of pending) {
      if (revokeUrls && this.objectUrls && !this.objectUrls.disposed) {
        try {
          this.objectUrls.revokeSession(event.sessionId);
        } catch (error) {
          this.reportEvictError(error, event.sessionId, errors);
        }
      }
      if (entryOnEvict) {
        try {
          entryOnEvict(event);
        } catch (error) {
          this.reportEvictError(error, event.sessionId, errors);
        }
      }
      if (this.managerOnEvict) {
        try {
          this.managerOnEvict(event);
        } catch (error) {
          this.reportEvictError(error, event.sessionId, errors);
        }
      }
    }
    if (!collector) {
      if (errors.length === 1) throw errors[0];
      if (errors.length > 1) throw new AggregateError(errors, "Errors during session eviction");
    }
  }
}

export interface ObjectUrlAdapter {
  createObjectURL: (obj: Blob | MediaSource) => string;
  revokeObjectURL: (url: string) => void;
}

export type ObjectUrlRevokeReason =
  | "manual"
  | "session_lru"
  | "global_lru"
  | "byte_cap"
  | "session_clear"
  | "dispose";

export interface RevokedObjectUrl {
  url: string;
  sessionId: string;
  byteSize: number;
  reason: ObjectUrlRevokeReason;
}

export interface TrackedObjectUrlOptions {
  maxPerSession?: number;
  maxGlobal?: number;
  maxTotalBytes?: number;
  adapter?: ObjectUrlAdapter;
  onRevoke?: (record: RevokedObjectUrl) => void;
  onRevokeError?: (error: unknown, url: string, sessionId: string) => void;
}

interface TrackedUrlRecord {
  url: string;
  sessionId: string;
  byteSize: number;
}

export interface ObjectUrlRegistryStats {
  activeCount: number;
  sessionCount: number;
  totalBytes: number;
  createdCount: number;
  revokedCount: number;
  revokeFailedCount: number;
  evictedCount: number;
  pinnedSessionId: string | null;
  disposed: boolean;
}

function defaultObjectUrlAdapter(): ObjectUrlAdapter {
  return {
    createObjectURL: (obj) => globalThis.URL.createObjectURL(obj),
    revokeObjectURL: (url) => globalThis.URL.revokeObjectURL(url),
  };
}

function objectByteSize(obj: Blob | MediaSource): number {
  if (typeof Blob !== "undefined" && obj instanceof Blob) {
    return assertNonNegativeSafeInt(obj.size, "blob.size");
  }
  return 0;
}

export class TrackedObjectUrlRegistry {
  readonly maxPerSession: number;
  readonly maxGlobal: number;
  readonly maxTotalBytes: number | null;
  private readonly adapter: ObjectUrlAdapter;
  private readonly onRevoke?: (record: RevokedObjectUrl) => void;
  private readonly onRevokeError?: (error: unknown, url: string, sessionId: string) => void;
  private readonly globalRecords = new Map<string, TrackedUrlRecord>();
  private readonly sessionRecords = new Map<string, Map<string, TrackedUrlRecord>>();
  private pinnedSession: string | null = null;
  private totalBytes = 0;
  private createdCount = 0;
  private revokedCount = 0;
  private revokeFailedCount = 0;
  private evictedCount = 0;
  private isDisposed = false;

  constructor(options: TrackedObjectUrlOptions = {}) {
    this.maxPerSession = assertPositiveSafeInt(
      options.maxPerSession ?? DEFAULT_MAX_URLS_PER_SESSION,
      "maxPerSession",
    );
    this.maxGlobal = assertPositiveSafeInt(
      options.maxGlobal ?? DEFAULT_MAX_GLOBAL_URLS,
      "maxGlobal",
    );
    this.maxTotalBytes =
      options.maxTotalBytes !== undefined
        ? assertPositiveSafeInt(options.maxTotalBytes, "maxTotalBytes")
        : null;
    this.adapter = options.adapter ?? defaultObjectUrlAdapter();
    this.onRevoke = options.onRevoke;
    this.onRevokeError = options.onRevokeError;
  }

  get disposed(): boolean {
    return this.isDisposed;
  }

  get activeCount(): number {
    return this.globalRecords.size;
  }

  get byteSize(): number {
    return this.totalBytes;
  }

  get pinnedSessionId(): string | null {
    return this.pinnedSession;
  }

  setPinnedSession(sessionId: string | null): void {
    if (sessionId !== null) assertSessionId(sessionId);
    this.pinnedSession = sessionId;
  }

  has(url: string): boolean {
    return this.globalRecords.has(url);
  }

  listForSession(sessionId: string): string[] {
    const bucket = this.sessionRecords.get(sessionId);
    return bucket ? Array.from(bucket.keys()) : [];
  }

  create(sessionId: string, obj: Blob | MediaSource, explicitBytes?: number): string {
    if (this.isDisposed) throw new Error("TrackedObjectUrlRegistry is disposed");
    const safeSessionId = assertSessionId(sessionId);
    const bytes =
      explicitBytes !== undefined
        ? assertNonNegativeSafeInt(explicitBytes, "explicitBytes")
        : objectByteSize(obj);
    if (this.maxTotalBytes !== null && bytes > this.maxTotalBytes) {
      throw new RangeError(`Object byte size ${bytes} exceeds maxTotalBytes ${this.maxTotalBytes}`);
    }

    const toRevoke: Array<{ record: TrackedUrlRecord; reason: ObjectUrlRevokeReason }> = [];
    const existingBucket = this.sessionRecords.get(safeSessionId);
    if (existingBucket) {
      while (existingBucket.size >= this.maxPerSession) {
        const oldest = existingBucket.values().next().value;
        if (!oldest) break;
        this.detachUrl(oldest);
        this.evictedCount += 1;
        toRevoke.push({ record: oldest, reason: "session_lru" });
      }
    }
    while (this.globalRecords.size >= this.maxGlobal) {
      const oldest = this.findEvictableGlobal();
      if (!oldest) break;
      this.detachUrl(oldest);
      this.evictedCount += 1;
      toRevoke.push({ record: oldest, reason: "global_lru" });
    }
    while (this.maxTotalBytes !== null && this.totalBytes + bytes > this.maxTotalBytes) {
      const oldest = this.findEvictableGlobal();
      if (!oldest) break;
      this.detachUrl(oldest);
      this.evictedCount += 1;
      toRevoke.push({ record: oldest, reason: "byte_cap" });
    }
    if (toRevoke.length > 0) this.finishRevocations(toRevoke);

    const url = this.adapter.createObjectURL(obj);
    if (typeof url !== "string" || url.length === 0) {
      throw new Error("createObjectURL returned an empty URL");
    }
    if (this.globalRecords.has(url)) {
      throw new Error(`Duplicate object URL tracked: ${url}`);
    }
    const record: TrackedUrlRecord = { url, sessionId: safeSessionId, byteSize: bytes };
    let bucket = this.sessionRecords.get(safeSessionId);
    if (!bucket) {
      bucket = new Map();
      this.sessionRecords.set(safeSessionId, bucket);
    }
    bucket.set(url, record);
    this.globalRecords.set(url, record);
    this.totalBytes += bytes;
    this.createdCount += 1;
    return url;
  }

  touch(url: string): boolean {
    if (this.isDisposed) return false;
    const record = this.globalRecords.get(url);
    if (!record) return false;
    this.globalRecords.delete(url);
    this.globalRecords.set(url, record);
    const bucket = this.sessionRecords.get(record.sessionId);
    if (bucket) {
      bucket.delete(url);
      bucket.set(url, record);
    }
    return true;
  }

  revoke(url: string): boolean {
    const record = this.globalRecords.get(url);
    if (!record) return false;
    this.detachUrl(record);
    this.finishRevocations([{ record, reason: "manual" }]);
    return true;
  }

  revokeSession(sessionId: string): number {
    const bucket = this.sessionRecords.get(sessionId);
    if (!bucket || bucket.size === 0) return 0;
    const toRevoke: Array<{ record: TrackedUrlRecord; reason: ObjectUrlRevokeReason }> = [];
    for (const record of Array.from(bucket.values())) {
      this.detachUrl(record);
      toRevoke.push({ record, reason: "session_clear" });
    }
    this.finishRevocations(toRevoke);
    return toRevoke.length;
  }

  dispose(): number {
    if (this.isDisposed) return 0;
    this.isDisposed = true;
    this.pinnedSession = null;
    const toRevoke: Array<{ record: TrackedUrlRecord; reason: ObjectUrlRevokeReason }> = [];
    for (const record of Array.from(this.globalRecords.values())) {
      this.detachUrl(record);
      toRevoke.push({ record, reason: "dispose" });
    }
    this.finishRevocations(toRevoke);
    return toRevoke.length;
  }

  stats(): ObjectUrlRegistryStats {
    return {
      activeCount: this.globalRecords.size,
      sessionCount: this.sessionRecords.size,
      totalBytes: this.totalBytes,
      createdCount: this.createdCount,
      revokedCount: this.revokedCount,
      revokeFailedCount: this.revokeFailedCount,
      evictedCount: this.evictedCount,
      pinnedSessionId: this.pinnedSession,
      disposed: this.isDisposed,
    };
  }

  private findEvictableGlobal(): TrackedUrlRecord | undefined {
    if (this.pinnedSession !== null) {
      for (const record of this.globalRecords.values()) {
        if (record.sessionId !== this.pinnedSession) return record;
      }
    }
    return this.globalRecords.values().next().value;
  }

  private detachUrl(record: TrackedUrlRecord): void {
    this.globalRecords.delete(record.url);
    const bucket = this.sessionRecords.get(record.sessionId);
    if (bucket) {
      bucket.delete(record.url);
      if (bucket.size === 0) this.sessionRecords.delete(record.sessionId);
    }
    this.totalBytes -= record.byteSize;
  }

  private reportRevokeError(
    error: unknown,
    url: string,
    sessionId: string,
    errors: unknown[],
  ): void {
    if (!this.onRevokeError) {
      errors.push(error);
      return;
    }
    try {
      this.onRevokeError(error, url, sessionId);
    } catch (handlerError) {
      errors.push(handlerError);
    }
  }

  private finishRevocations(
    items: ReadonlyArray<{ record: TrackedUrlRecord; reason: ObjectUrlRevokeReason }>,
  ): void {
    const errors: unknown[] = [];
    for (const { record, reason } of items) {
      let revokedOk = false;
      try {
        this.adapter.revokeObjectURL(record.url);
        this.revokedCount += 1;
        revokedOk = true;
      } catch (error) {
        this.revokeFailedCount += 1;
        this.reportRevokeError(error, record.url, record.sessionId, errors);
      }
      if (revokedOk && this.onRevoke) {
        try {
          this.onRevoke({
            url: record.url,
            sessionId: record.sessionId,
            byteSize: record.byteSize,
            reason,
          });
        } catch (error) {
          this.reportRevokeError(error, record.url, record.sessionId, errors);
        }
      }
    }
    if (errors.length === 1) throw errors[0];
    if (errors.length > 1) throw new AggregateError(errors, "Errors revoking object URLs");
  }
}
