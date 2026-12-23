export const DEFAULT_MAX_MOUNTED_SESSIONS = 3;
export const DEFAULT_MAX_TOTAL_BYTES = 32 * 1024 * 1024;
export const DEFAULT_MAX_URLS_PER_SESSION = 32;
export const DEFAULT_MAX_GLOBAL_URLS = 128;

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
