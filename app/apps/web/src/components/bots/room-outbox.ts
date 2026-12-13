import { Attachment, MAX_ATTACHMENTS_PER_MESSAGE } from "@codeden/contracts";
import { RoomReplyTargetSchema } from "@codeden/contracts/bots";
import { z } from "zod";
import type { ComposerAttachment } from "@/stores/composer";
import type { PostBotRoomMessagePayload } from "./bots-api";

const HEX_32_RE = /^[a-f0-9]{32}$/;
const HEX_64_RE = /^[a-f0-9]{64}$/;

const DB_NAME = "room-outbox";
const DB_VERSION = 2;
const STORE_NAME = "entries";
const LEGACY_STORE_NAME = "pending";
const TAB_STORAGE_KEY = "af-room-outbox:tab:v2";
const PTR_PREFIX = "af-room-outbox:ptr:v2:";
const LEGACY_PTR_PREFIX = "room-outbox:";
const PROBE_PREFIX = "af-room-outbox:probe:";
const WINDOW_NAME_PREFIX = "af-room-tab:";
const LOCK_PREFIX = "af-room-outbox-tab:";
const LEASE_PREFIX = "af-room-outbox-lease:";
const HKDF_DOMAIN = "af-room-outbox-v2";
const MAX_RECORD_AGE_MS = 7 * 24 * 3600_000;
const DEAD_TAB_GRACE_MS = 60_000;
const RELOAD_LOCK_RETRY_MS = 50;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export type OutboxUnavailableReason =
  | "webcrypto_unavailable"
  | "indexeddb_unavailable"
  | "session_storage_unavailable"
  | "web_locks_unavailable"
  | "ownership_conflict"
  | "persist_write_failed";

export class OutboxUnavailableError extends Error {
  readonly reason: OutboxUnavailableReason;

  constructor(reason: OutboxUnavailableReason, message?: string) {
    super(message ?? reason);
    this.name = "OutboxUnavailableError";
    this.reason = reason;
  }
}

const TabSessionRecordSchema = z.object({
  v: z.literal(2),
  tabId: z.string().regex(HEX_32_RE),
  secret: z.string().regex(HEX_64_RE),
});

const PointerRecordSchema = z.object({
  v: z.literal(2),
  recordId: z.string().regex(HEX_32_RE),
  clientMessageId: z.string().regex(HEX_32_RE),
  tabId: z.string().regex(HEX_32_RE),
});

export type RoomOutboxDeliveryState = "retryable" | "unknown" | "reserved";

const PendingRoomRequestSchema = z.object({
  clientMessageId: z.string().regex(HEX_32_RE),
  roomSendScope: z.string().regex(HEX_64_RE),
  content: z.string(),
  sendMode: z.enum(["steer", "queue", "stop_and_send"]),
  resume: z.literal(true).optional(),
  turnSeq: z.number().int().nonnegative().optional(),
  replyTarget: RoomReplyTargetSchema.optional(),
  attachments: z.array(Attachment).max(MAX_ATTACHMENTS_PER_MESSAGE).optional(),
  deliveryState: z.enum(["retryable", "unknown", "reserved"]).optional(),
});

interface StoredCipherRecord {
  readonly v: 2;
  readonly tabId: string;
  readonly iv: Uint8Array;
  readonly cipher: ArrayBuffer;
  readonly savedAt: number;
}

export interface RoomOutboxLockHandle {
  readonly name: string;
}

export interface RoomOutboxLocksLike {
  request(
    name: string,
    options: { ifAvailable: true },
    callback: (lock: RoomOutboxLockHandle | null) => Promise<void> | void,
  ): Promise<void>;
  query?: () => Promise<{
    readonly held?: ReadonlyArray<{ readonly name?: string }>;
  }>;
}

export interface RoomOutboxWindowNameLike {
  get(): string;
  set(value: string): void;
}

export interface RoomOutboxStorageLike {
  readonly length: number;
  key(index: number): string | null;
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export interface RoomOutboxPageTransitionEvent {
  readonly persisted?: boolean;
}

export interface RoomOutboxEnv {
  readonly crypto?: Crypto;
  readonly indexedDB?: IDBFactory;
  readonly sessionStorage?: RoomOutboxStorageLike;
  readonly locks?: RoomOutboxLocksLike;
  readonly windowName?: RoomOutboxWindowNameLike;
  readonly now?: () => number;
  readonly addPagehideListener?: (
    listener: (event?: RoomOutboxPageTransitionEvent) => void,
  ) => void;
  readonly addPageshowListener?: (
    listener: (event?: RoomOutboxPageTransitionEvent) => void,
  ) => void;
  readonly reloadLockRetryMs?: number;
  readonly deadTabGraceMs?: number;
  readonly maxRecordAgeMs?: number;
}

export interface RoomOutboxReadResult {
  readonly payload: PostBotRoomMessagePayload | null;
  readonly deliveryState?: RoomOutboxDeliveryState;
  readonly recoveryLost: boolean;
  readonly clonedFromParent: boolean;
}

export interface RoomOutboxPreSendStatus {
  readonly ok: boolean;
  readonly reason?: OutboxUnavailableReason;
  readonly clonedFromParent: boolean;
  readonly keyLost: boolean;
}

export interface RoomOutbox {
  readonly clonedFromParent: boolean;
  read(): Promise<RoomOutboxReadResult>;
  preSendCheck(pendingClientMessageId?: string): Promise<RoomOutboxPreSendStatus>;
  save(payload: PostBotRoomMessagePayload, deliveryState?: RoomOutboxDeliveryState): Promise<void>;
  clear(clientMessageId: string): Promise<void>;
  onResume?: (listener: () => void) => () => void;
}

export interface RoomOutboxRuntime {
  open(scope: string): Promise<RoomOutbox>;
  sweepOrphans(): Promise<number>;
  releaseTabLock(): void;
  resumeFromBfcache(): Promise<boolean>;
  currentLockGeneration(): number;
}

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function hexToBytes(hex: string): Uint8Array<ArrayBuffer> {
  const buffer = new ArrayBuffer(hex.length / 2);
  const bytes = new Uint8Array(buffer);
  for (let i = 0; i < bytes.length; i += 1) {
    bytes[i] = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }
  return bytes;
}

function randomHex(cryptoApi: Crypto, byteLength: number): string {
  const bytes = cryptoApi.getRandomValues(new Uint8Array(byteLength));
  return bytesToHex(bytes);
}

export function roomRequestId(): string {
  return randomHex(globalThis.crypto, 16);
}

export function restoredAttachments(payload: PostBotRoomMessagePayload): ComposerAttachment[] {
  return (payload.attachments ?? []).map((attachment, index) => {
    const id = `${payload.clientMessageId}-${index}`;
    const name = attachment.name ?? "";
    const data = attachment.source?.type === "base64" ? attachment.source.data : undefined;
    if (attachment.type === "file") {
      return {
        id,
        name,
        type: attachment.type,
        path: attachment.path,
        ...(attachment.mediaType ? { mediaType: attachment.mediaType } : {}),
        ...(data !== undefined ? { data } : {}),
      };
    }
    if (data === undefined) throw new Error("첨부 이미지를 복원할 수 없어요.");
    return {
      id,
      name,
      type: attachment.type,
      mediaType: attachment.mediaType,
      data,
      previewUrl: `data:${attachment.mediaType};base64,${data}`,
    };
  });
}

function defaultEnv(): RoomOutboxEnv {
  return {
    crypto: globalThis.crypto,
    indexedDB: typeof globalThis.indexedDB !== "undefined" ? globalThis.indexedDB : undefined,
    sessionStorage:
      typeof globalThis.sessionStorage !== "undefined" ? globalThis.sessionStorage : undefined,
    locks:
      typeof globalThis.navigator !== "undefined" &&
      globalThis.navigator.locks &&
      typeof globalThis.navigator.locks.request === "function"
        ? (globalThis.navigator.locks as unknown as RoomOutboxLocksLike)
        : undefined,
    windowName:
      typeof globalThis.window !== "undefined"
        ? {
            get: () => globalThis.window.name,
            set: (value: string) => {
              globalThis.window.name = value;
            },
          }
        : undefined,
    now: () => Date.now(),
    addPagehideListener:
      typeof globalThis.window !== "undefined" &&
      typeof globalThis.window.addEventListener === "function"
        ? (listener: (event?: RoomOutboxPageTransitionEvent) => void) => {
            globalThis.window.addEventListener("pagehide", (event) => {
              listener({ persisted: event.persisted });
            });
          }
        : undefined,
    addPageshowListener:
      typeof globalThis.window !== "undefined" &&
      typeof globalThis.window.addEventListener === "function"
        ? (listener: (event?: RoomOutboxPageTransitionEvent) => void) => {
            globalThis.window.addEventListener("pageshow", (event) => {
              listener({ persisted: event.persisted });
            });
          }
        : undefined,
  };
}

function isArrayBufferLike(value: unknown): value is ArrayBuffer {
  if (value instanceof ArrayBuffer) return true;
  return Object.prototype.toString.call(value) === "[object ArrayBuffer]";
}

function isStoredCipherRecord(raw: unknown): raw is StoredCipherRecord {
  if (!raw || typeof raw !== "object") return false;
  const candidate = raw as Record<string, unknown>;
  return (
    candidate.v === 2 &&
    typeof candidate.tabId === "string" &&
    HEX_32_RE.test(candidate.tabId) &&
    ArrayBuffer.isView(candidate.iv) &&
    candidate.iv.byteLength === 12 &&
    isArrayBufferLike(candidate.cipher) &&
    typeof candidate.savedAt === "number" &&
    Number.isFinite(candidate.savedAt)
  );
}

interface ExclusiveTabSession {
  readonly tabId: string;
  readonly secret: string;
  readonly leaseNonce: string;
  readonly lockGeneration: number;
  readonly clonedFromParent: boolean;
  readonly isAlive: () => boolean;
  readonly releaseLock: () => void;
}

export function createRoomOutboxRuntime(customEnv?: RoomOutboxEnv): RoomOutboxRuntime {
  const getEnv = (): RoomOutboxEnv => customEnv ?? defaultEnv();
  let activeSession: ExclusiveTabSession | null = null;
  let pendingSessionOp: Promise<ExclusiveTabSession> | null = null;
  let pendingResume: Promise<boolean> | null = null;
  let lifecycleBound = false;
  let suspendedInBfcache = false;
  let needsOwnershipReverify = false;
  let bfcacheEpoch = 0;
  let ownershipIsolated = false;
  let nextLockGeneration = 0;
  const inFlightRecordIds = new Set<string>();
  const resumeListeners = new Set<() => void>();

  const requireCrypto = (): Crypto => {
    const api = getEnv().crypto;
    if (
      !api ||
      typeof api.getRandomValues !== "function" ||
      !api.subtle ||
      typeof api.subtle.digest !== "function" ||
      typeof api.subtle.importKey !== "function" ||
      typeof api.subtle.deriveKey !== "function" ||
      typeof api.subtle.encrypt !== "function" ||
      typeof api.subtle.decrypt !== "function"
    ) {
      throw new OutboxUnavailableError("webcrypto_unavailable");
    }
    return api;
  };

  const requireIndexedDb = (): IDBFactory => {
    const idb = getEnv().indexedDB;
    if (!idb || typeof idb.open !== "function") {
      throw new OutboxUnavailableError("indexeddb_unavailable");
    }
    return idb;
  };

  const requireLocks = (): RoomOutboxLocksLike => {
    const locks = getEnv().locks;
    if (!locks || typeof locks.request !== "function") {
      throw new OutboxUnavailableError("web_locks_unavailable");
    }
    return locks;
  };

  const requireWritableSessionStorage = (cryptoApi: Crypto): RoomOutboxStorageLike => {
    const storage = getEnv().sessionStorage;
    if (!storage) {
      throw new OutboxUnavailableError("session_storage_unavailable");
    }
    const probeKey = `${PROBE_PREFIX}${randomHex(cryptoApi, 8)}`;
    try {
      storage.setItem(probeKey, "1");
      if (storage.getItem(probeKey) !== "1") {
        throw new OutboxUnavailableError("session_storage_unavailable");
      }
      storage.removeItem(probeKey);
      return storage;
    } catch (error) {
      try {
        storage.removeItem(probeKey);
      } catch (cleanupError) {
        console.debug("room-outbox probe cleanup failed", cleanupError);
      }
      if (error instanceof OutboxUnavailableError) throw error;
      throw new OutboxUnavailableError("session_storage_unavailable");
    }
  };

  const openDb = async (): Promise<IDBDatabase> => {
    const idb = requireIndexedDb();
    const opened = Promise.withResolvers<IDBDatabase>();
    let request: IDBOpenDBRequest;
    try {
      request = idb.open(DB_NAME, DB_VERSION);
    } catch {
      throw new OutboxUnavailableError("indexeddb_unavailable");
    }
    request.onupgradeneeded = () => {
      const db = request.result;
      if (db.objectStoreNames.contains(LEGACY_STORE_NAME)) {
        db.deleteObjectStore(LEGACY_STORE_NAME);
      }
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME).createIndex("savedAt", "savedAt");
      }
    };
    request.onerror = () => opened.reject(new OutboxUnavailableError("indexeddb_unavailable"));
    request.onblocked = () => opened.reject(new OutboxUnavailableError("indexeddb_unavailable"));
    request.onsuccess = () => opened.resolve(request.result);
    return opened.promise;
  };

  const withStore = async <T>(
    mode: IDBTransactionMode,
    run: (store: IDBObjectStore) => IDBRequest<T>,
  ): Promise<T> => {
    const db = await openDb();
    try {
      const done = Promise.withResolvers<T>();
      const tx = db.transaction(STORE_NAME, mode);
      const store = tx.objectStore(STORE_NAME);
      const req = run(store);
      tx.oncomplete = () => done.resolve(req.result);
      tx.onabort = () => done.reject(new OutboxUnavailableError("indexeddb_unavailable"));
      tx.onerror = () => done.reject(new OutboxUnavailableError("indexeddb_unavailable"));
      return await done.promise;
    } catch (error) {
      if (error instanceof OutboxUnavailableError) throw error;
      throw new OutboxUnavailableError("indexeddb_unavailable");
    } finally {
      db.close();
    }
  };

  const putRecord = async (recordId: string, record: StoredCipherRecord): Promise<void> => {
    await withStore("readwrite", (store) => store.put(record, recordId));
  };

  const getRecord = async (recordId: string): Promise<unknown> => {
    return withStore("readonly", (store) => store.get(recordId));
  };

  const deleteRecord = async (recordId: string): Promise<void> => {
    await withStore("readwrite", (store) => store.delete(recordId));
  };

  const readStoredTabSession = (
    storage: RoomOutboxStorageLike,
  ): z.infer<typeof TabSessionRecordSchema> | null => {
    const raw = storage.getItem(TAB_STORAGE_KEY);
    if (!raw) return null;
    try {
      const parsed = TabSessionRecordSchema.safeParse(JSON.parse(raw));
      return parsed.success ? parsed.data : null;
    } catch {
      return null;
    }
  };

  const snapshotStorageKeys = (storage: RoomOutboxStorageLike): string[] => {
    const keys: string[] = [];
    for (let i = 0; i < storage.length; i += 1) {
      const k = storage.key(i);
      if (k !== null) keys.push(k);
    }
    return keys;
  };

  const collectOwnPointerRecordIds = (storage: RoomOutboxStorageLike): Set<string> => {
    const ids = new Set<string>();
    for (const key of snapshotStorageKeys(storage)) {
      if (!key.startsWith(PTR_PREFIX)) continue;
      const raw = storage.getItem(key);
      if (!raw) continue;
      try {
        const parsed = PointerRecordSchema.safeParse(JSON.parse(raw));
        if (parsed.success) ids.add(parsed.data.recordId);
      } catch (parseError) {
        console.debug("room-outbox pointer parse skipped", parseError);
      }
    }
    return ids;
  };

  const clearLegacySessionPointers = (storage: RoomOutboxStorageLike): void => {
    for (const key of snapshotStorageKeys(storage)) {
      if (key.startsWith(LEGACY_PTR_PREFIX)) {
        storage.removeItem(key);
      }
    }
  };

  const clearOwnSessionPointers = (storage: RoomOutboxStorageLike): void => {
    for (const key of snapshotStorageKeys(storage)) {
      if (!key.startsWith(PTR_PREFIX) && !key.startsWith(LEGACY_PTR_PREFIX)) continue;
      storage.removeItem(key);
    }
  };

  const checkWindowNameOwnership = (tabId: string): "match" | "cloned" | "neutral" => {
    const wn = getEnv().windowName;
    if (!wn) return "neutral";
    try {
      const current = wn.get();
      if (current === `${WINDOW_NAME_PREFIX}${tabId}`) return "match";
      if (current === "" || current.startsWith(WINDOW_NAME_PREFIX)) return "cloned";
      return "neutral";
    } catch {
      return "neutral";
    }
  };

  const stampWindowName = (tabId: string): void => {
    const wn = getEnv().windowName;
    if (!wn) return;
    try {
      const current = wn.get();
      if (current === "" || current.startsWith(WINDOW_NAME_PREFIX)) {
        wn.set(`${WINDOW_NAME_PREFIX}${tabId}`);
      }
    } catch (windowNameError) {
      console.debug("room-outbox window.name stamp skipped", windowNameError);
    }
  };

  const acquireExclusiveLeaseOnce = async (
    locks: RoomOutboxLocksLike,
    tabId: string,
    leaseNonce: string,
  ): Promise<
    | {
        readonly acquired: true;
        readonly lockGeneration: number;
        readonly isAlive: () => boolean;
        readonly release: () => void;
      }
    | { readonly acquired: false }
  > => {
    const result = Promise.withResolvers<
      | {
          readonly acquired: true;
          readonly lockGeneration: number;
          readonly isAlive: () => boolean;
          readonly release: () => void;
        }
      | { readonly acquired: false }
    >();
    const tabLockName = `${LOCK_PREFIX}${tabId}`;
    const leaseLockName = `${LEASE_PREFIX}${tabId}:${leaseNonce}`;
    let settled = false;
    const resolveOnce = (
      value:
        | {
            readonly acquired: true;
            readonly lockGeneration: number;
            readonly isAlive: () => boolean;
            readonly release: () => void;
          }
        | { readonly acquired: false },
    ) => {
      if (settled) return;
      settled = true;
      result.resolve(value);
    };

    void locks
      .request(tabLockName, { ifAvailable: true }, async (tabLock) => {
        if (!tabLock) {
          resolveOnce({ acquired: false });
          return;
        }
        await locks.request(leaseLockName, { ifAvailable: true }, async (leaseLock) => {
          if (!leaseLock) {
            resolveOnce({ acquired: false });
            return;
          }
          const hold = Promise.withResolvers<void>();
          let alive = true;
          const lockGeneration = ++nextLockGeneration;
          resolveOnce({
            acquired: true,
            lockGeneration,
            isAlive: () => alive,
            release: () => {
              if (!alive) return;
              alive = false;
              hold.resolve();
            },
          });
          try {
            await hold.promise;
          } finally {
            alive = false;
          }
        });
      })
      .catch((lockError) => {
        console.debug("room-outbox exclusive lock acquisition failed", lockError);
        resolveOnce({ acquired: false });
      });

    return result.promise;
  };

  const tryAcquireExclusiveLease = async (
    locks: RoomOutboxLocksLike,
    cryptoApi: Crypto,
    tabId: string,
    allowReloadRetry: boolean,
  ): Promise<
    | {
        readonly acquired: true;
        readonly leaseNonce: string;
        readonly lockGeneration: number;
        readonly isAlive: () => boolean;
        readonly release: () => void;
      }
    | { readonly acquired: false }
  > => {
    const firstNonce = randomHex(cryptoApi, 16);
    const first = await acquireExclusiveLeaseOnce(locks, tabId, firstNonce);
    if (first.acquired) {
      return {
        acquired: true,
        leaseNonce: firstNonce,
        lockGeneration: first.lockGeneration,
        isAlive: first.isAlive,
        release: first.release,
      };
    }
    if (!allowReloadRetry) return { acquired: false };
    const retryDelay = getEnv().reloadLockRetryMs ?? RELOAD_LOCK_RETRY_MS;
    await new Promise((resolve) => setTimeout(resolve, retryDelay));
    const secondNonce = randomHex(cryptoApi, 16);
    const second = await acquireExclusiveLeaseOnce(locks, tabId, secondNonce);
    if (!second.acquired) return { acquired: false };
    return {
      acquired: true,
      leaseNonce: secondNonce,
      lockGeneration: second.lockGeneration,
      isAlive: second.isAlive,
      release: second.release,
    };
  };

  const probeOwnLeaseHeld = async (
    locks: RoomOutboxLocksLike,
    session: ExclusiveTabSession,
  ): Promise<boolean> => {
    if (!session.isAlive()) return false;
    const leaseLockName = `${LEASE_PREFIX}${session.tabId}:${session.leaseNonce}`;
    try {
      let ownLeaseStillHeld = false;
      await locks.request(leaseLockName, { ifAvailable: true }, (lock) => {
        ownLeaseStillHeld = lock === null;
      });
      return ownLeaseStillHeld && session.isAlive();
    } catch (probeError) {
      console.debug("room-outbox lease probe failed closed", probeError);
      return false;
    }
  };

  const runSingleFlightSessionOp = async (
    task: () => Promise<ExclusiveTabSession>,
  ): Promise<ExclusiveTabSession> => {
    if (pendingSessionOp) return pendingSessionOp;
    const op = task();
    pendingSessionOp = op;
    try {
      return await op;
    } finally {
      if (pendingSessionOp === op) pendingSessionOp = null;
    }
  };

  const verifyOrReacquireSession = (): Promise<ExclusiveTabSession> => {
    return runSingleFlightSessionOp(async () => {
      while (true) {
        const epochAtStart = bfcacheEpoch;
        const cryptoApi = requireCrypto();
        const locks = requireLocks();
        const storage = requireWritableSessionStorage(cryptoApi);
        if (ownershipIsolated) {
          throw new OutboxUnavailableError("ownership_conflict");
        }
        const current = activeSession;
        if (current) {
          const stored = readStoredTabSession(storage);
          const nameState = checkWindowNameOwnership(current.tabId);
          if (
            current.isAlive() &&
            stored &&
            stored.tabId === current.tabId &&
            stored.secret === current.secret &&
            nameState !== "cloned"
          ) {
            const ownHeld = await probeOwnLeaseHeld(locks, current);
            if (bfcacheEpoch !== epochAtStart) continue;
            if (ownHeld && activeSession === current) {
              needsOwnershipReverify = false;
              ownershipIsolated = false;
              return current;
            }
          }
          if (activeSession === current) {
            current.releaseLock();
            activeSession = null;
          }
        }

        const stored = readStoredTabSession(storage);
        if (!stored) {
          clearLegacySessionPointers(storage);
          const fresh = await createFreshSession(cryptoApi, locks, storage, false);
          activeSession = fresh;
          if (bfcacheEpoch !== epochAtStart) continue;
          needsOwnershipReverify = false;
          ownershipIsolated = false;
          return fresh;
        }

        const nameState = checkWindowNameOwnership(stored.tabId);
        if (nameState === "cloned") {
          clearOwnSessionPointers(storage);
          if (needsOwnershipReverify || current !== null) {
            ownershipIsolated = true;
            needsOwnershipReverify = false;
            throw new OutboxUnavailableError("ownership_conflict");
          }
          const rotated = await createFreshSession(cryptoApi, locks, storage, true);
          activeSession = rotated;
          if (bfcacheEpoch !== epochAtStart) continue;
          needsOwnershipReverify = false;
          ownershipIsolated = false;
          return rotated;
        }

        const allowReloadRetry =
          !needsOwnershipReverify && current === null && nameState === "match";
        const lease = await tryAcquireExclusiveLease(
          locks,
          cryptoApi,
          stored.tabId,
          allowReloadRetry,
        );
        if (!lease.acquired) {
          clearOwnSessionPointers(storage);
          if (needsOwnershipReverify || current !== null) {
            ownershipIsolated = true;
            needsOwnershipReverify = false;
            throw new OutboxUnavailableError("ownership_conflict");
          }
          const rotated = await createFreshSession(cryptoApi, locks, storage, true);
          activeSession = rotated;
          if (bfcacheEpoch !== epochAtStart) continue;
          needsOwnershipReverify = false;
          ownershipIsolated = false;
          return rotated;
        }

        stampWindowName(stored.tabId);
        bindLifecycleListeners();
        const resumed: ExclusiveTabSession = {
          tabId: stored.tabId,
          secret: stored.secret,
          leaseNonce: lease.leaseNonce,
          lockGeneration: lease.lockGeneration,
          clonedFromParent: false,
          isAlive: lease.isAlive,
          releaseLock: lease.release,
        };
        activeSession = resumed;
        if (bfcacheEpoch !== epochAtStart) continue;
        needsOwnershipReverify = false;
        ownershipIsolated = false;
        return resumed;
      }
    });
  };

  const resumeFromBfcache = async (): Promise<boolean> => {
    if (pendingResume) return pendingResume;
    const run = (async (): Promise<boolean> => {
      suspendedInBfcache = false;
      needsOwnershipReverify = true;
      bfcacheEpoch += 1;
      let ok = false;
      try {
        await verifyOrReacquireSession();
        if (needsOwnershipReverify) {
          await verifyOrReacquireSession();
        }
        ok = true;
      } catch (resumeError) {
        console.debug("room-outbox bfcache resume failed closed", resumeError);
        ownershipIsolated = true;
        needsOwnershipReverify = false;
        ok = false;
      }
      for (const listener of Array.from(resumeListeners)) {
        listener();
      }
      return ok;
    })();
    pendingResume = run;
    try {
      return await run;
    } finally {
      if (pendingResume === run) pendingResume = null;
    }
  };

  const bindLifecycleListeners = (): void => {
    if (lifecycleBound) return;
    lifecycleBound = true;
    const addPagehide = getEnv().addPagehideListener;
    if (addPagehide) {
      addPagehide((event) => {
        if (event?.persisted) {
          suspendedInBfcache = true;
          needsOwnershipReverify = true;
          bfcacheEpoch += 1;
          return;
        }
        suspendedInBfcache = false;
        needsOwnershipReverify = false;
        if (activeSession) {
          activeSession.releaseLock();
          activeSession = null;
        }
      });
    }
    const addPageshow = getEnv().addPageshowListener;
    if (addPageshow) {
      addPageshow((event) => {
        if (event?.persisted || suspendedInBfcache || needsOwnershipReverify) {
          void resumeFromBfcache();
        }
      });
    }
  };

  const createFreshSession = async (
    cryptoApi: Crypto,
    locks: RoomOutboxLocksLike,
    storage: RoomOutboxStorageLike,
    clonedFromParent: boolean,
  ): Promise<ExclusiveTabSession> => {
    const tabId = randomHex(cryptoApi, 16);
    const secret = randomHex(cryptoApi, 32);
    const lease = await tryAcquireExclusiveLease(locks, cryptoApi, tabId, false);
    if (!lease.acquired) {
      throw new OutboxUnavailableError("ownership_conflict");
    }
    storage.setItem(TAB_STORAGE_KEY, JSON.stringify({ v: 2, tabId, secret }));
    stampWindowName(tabId);
    bindLifecycleListeners();
    return {
      tabId,
      secret,
      leaseNonce: lease.leaseNonce,
      lockGeneration: lease.lockGeneration,
      clonedFromParent,
      isAlive: lease.isAlive,
      releaseLock: lease.release,
    };
  };

  const ensureOwnedTabSession = async (): Promise<ExclusiveTabSession> => {
    if (ownershipIsolated) {
      throw new OutboxUnavailableError("ownership_conflict");
    }
    return verifyOrReacquireSession();
  };

  const deriveKey = async (
    cryptoApi: Crypto,
    secretHex: string,
    recordIdHex: string,
    scope: string,
  ): Promise<CryptoKey> => {
    const baseKey = await cryptoApi.subtle.importKey("raw", hexToBytes(secretHex), "HKDF", false, [
      "deriveKey",
    ]);
    return cryptoApi.subtle.deriveKey(
      {
        name: "HKDF",
        hash: "SHA-256",
        salt: hexToBytes(recordIdHex),
        info: encoder.encode(`${HKDF_DOMAIN}:${scope}`),
      },
      baseKey,
      { name: "AES-GCM", length: 256 },
      false,
      ["encrypt", "decrypt"],
    );
  };

  const buildAad = (tabId: string, recordId: string, scope: string): Uint8Array<ArrayBuffer> => {
    return encoder.encode(`${HKDF_DOMAIN}:${tabId}:${recordId}:${scope}`);
  };

  const sweepOrphans = async (): Promise<number> => {
    const cryptoApi = requireCrypto();
    const locks = requireLocks();
    const storage = requireWritableSessionStorage(cryptoApi);
    const session = await ensureOwnedTabSession();
    let heldTabIds: Set<string> | null = null;
    if (typeof locks.query === "function") {
      try {
        const snapshot = await locks.query();
        heldTabIds = new Set<string>();
        for (const held of snapshot.held ?? []) {
          if (typeof held.name === "string" && held.name.startsWith(LOCK_PREFIX)) {
            heldTabIds.add(held.name.slice(LOCK_PREFIX.length));
          }
        }
      } catch (queryError) {
        console.debug("room-outbox locks.query unavailable for dead-tab sweep", queryError);
        heldTabIds = null;
      }
    }
    const now = (getEnv().now ?? Date.now)();
    const maxAge = getEnv().maxRecordAgeMs ?? MAX_RECORD_AGE_MS;
    const deadGrace = getEnv().deadTabGraceMs ?? DEAD_TAB_GRACE_MS;

    const db = await openDb();
    try {
      const done = Promise.withResolvers<number>();
      const tx = db.transaction(STORE_NAME, "readwrite");
      const store = tx.objectStore(STORE_NAME);
      const cursorReq = store.openCursor();
      let deleted = 0;
      cursorReq.onsuccess = () => {
        const cursor = cursorReq.result;
        if (!cursor) return;
        const key = typeof cursor.primaryKey === "string" ? cursor.primaryKey : "";
        if (inFlightRecordIds.has(key)) {
          cursor.continue();
          return;
        }
        const val = cursor.value;
        if (!isStoredCipherRecord(val)) {
          cursor.delete();
          deleted += 1;
          cursor.continue();
          return;
        }
        const referenced = collectOwnPointerRecordIds(storage);
        if (referenced.has(key)) {
          cursor.continue();
          return;
        }
        const age = now - val.savedAt;
        const isExpired = age > maxAge;
        const isOwnUnreferenced = val.tabId === session.tabId;
        const isDeadOtherTab =
          heldTabIds !== null &&
          val.tabId !== session.tabId &&
          !heldTabIds.has(val.tabId) &&
          age > deadGrace;
        if (isExpired || isOwnUnreferenced || isDeadOtherTab) {
          cursor.delete();
          deleted += 1;
        }
        cursor.continue();
      };
      tx.oncomplete = () => done.resolve(deleted);
      tx.onabort = () => done.reject(tx.error ?? new Error("sweep aborted"));
      tx.onerror = () => done.reject(tx.error ?? new Error("sweep failed"));
      return await done.promise;
    } finally {
      db.close();
    }
  };

  const open = async (scope: string): Promise<RoomOutbox> => {
    if (!HEX_64_RE.test(scope)) {
      throw new Error("유효하지 않은 전송 범위예요.");
    }
    const cryptoApi = requireCrypto();
    requireIndexedDb();
    requireLocks();
    const initialSession = await ensureOwnedTabSession();
    const probeDb = await openDb();
    probeDb.close();

    const scopeDigest = bytesToHex(
      new Uint8Array(await cryptoApi.subtle.digest("SHA-256", encoder.encode(scope))),
    );
    const pointerKey = `${PTR_PREFIX}${scopeDigest}`;
    const recordIdsByMessageId = new Map<
      string,
      { readonly recordId: string; readonly tabId: string }
    >();

    void sweepOrphans().catch((sweepError) => {
      console.debug("room-outbox initial orphan sweep skipped", sweepError);
    });

    const readPointer = (
      storage: RoomOutboxStorageLike,
    ): z.infer<typeof PointerRecordSchema> | null => {
      const raw = storage.getItem(pointerKey);
      if (!raw) return null;
      try {
        const parsed = PointerRecordSchema.safeParse(JSON.parse(raw));
        return parsed.success ? parsed.data : null;
      } catch {
        return null;
      }
    };

    const removePointerIfMatches = (storage: RoomOutboxStorageLike, recordId: string): void => {
      const current = readPointer(storage);
      if (current?.recordId === recordId) {
        storage.removeItem(pointerKey);
      }
    };

    return {
      clonedFromParent: initialSession.clonedFromParent,

      async read(): Promise<RoomOutboxReadResult> {
        const currentCrypto = requireCrypto();
        const storage = requireWritableSessionStorage(currentCrypto);
        const session = await ensureOwnedTabSession();
        const raw = storage.getItem(pointerKey);
        if (!raw) {
          return {
            payload: null,
            recoveryLost: false,
            clonedFromParent: session.clonedFromParent,
          };
        }
        const pointer = readPointer(storage);
        if (!pointer) {
          storage.removeItem(pointerKey);
          return {
            payload: null,
            recoveryLost: true,
            clonedFromParent: session.clonedFromParent,
          };
        }
        if (pointer.tabId !== session.tabId) {
          storage.removeItem(pointerKey);
          return {
            payload: null,
            recoveryLost: true,
            clonedFromParent: session.clonedFromParent,
          };
        }
        try {
          const rawRecord = await getRecord(pointer.recordId);
          if (!isStoredCipherRecord(rawRecord)) {
            removePointerIfMatches(storage, pointer.recordId);
            if (rawRecord !== undefined) {
              await deleteRecord(pointer.recordId).catch((deleteError) => {
                console.debug("room-outbox corrupt record cleanup skipped", deleteError);
              });
            }
            return {
              payload: null,
              recoveryLost: true,
              clonedFromParent: session.clonedFromParent,
            };
          }
          if (rawRecord.tabId !== session.tabId) {
            removePointerIfMatches(storage, pointer.recordId);
            return {
              payload: null,
              recoveryLost: true,
              clonedFromParent: session.clonedFromParent,
            };
          }
          const key = await deriveKey(currentCrypto, session.secret, pointer.recordId, scope);
          const ivBytes = new Uint8Array(new ArrayBuffer(rawRecord.iv.byteLength));
          ivBytes.set(
            new Uint8Array(rawRecord.iv.buffer, rawRecord.iv.byteOffset, rawRecord.iv.byteLength),
          );
          const cipherBytes = new Uint8Array(new ArrayBuffer(rawRecord.cipher.byteLength));
          cipherBytes.set(new Uint8Array(rawRecord.cipher));
          const plainBuffer = await currentCrypto.subtle.decrypt(
            {
              name: "AES-GCM",
              iv: ivBytes,
              additionalData: buildAad(session.tabId, pointer.recordId, scope),
            },
            key,
            cipherBytes,
          );
          const parsedRecord = PendingRoomRequestSchema.parse(
            JSON.parse(decoder.decode(plainBuffer)),
          );
          if (
            parsedRecord.roomSendScope !== scope ||
            parsedRecord.clientMessageId !== pointer.clientMessageId
          ) {
            removePointerIfMatches(storage, pointer.recordId);
            await deleteRecord(pointer.recordId).catch((deleteError) => {
              console.debug("room-outbox mismatched record cleanup skipped", deleteError);
            });
            return {
              payload: null,
              recoveryLost: true,
              clonedFromParent: session.clonedFromParent,
            };
          }
          const { deliveryState, ...payload } = parsedRecord;
          recordIdsByMessageId.set(payload.clientMessageId, {
            recordId: pointer.recordId,
            tabId: session.tabId,
          });
          return {
            payload,
            deliveryState: deliveryState ?? "retryable",
            recoveryLost: false,
            clonedFromParent: session.clonedFromParent,
          };
        } catch (error) {
          if (error instanceof OutboxUnavailableError) throw error;
          removePointerIfMatches(storage, pointer.recordId);
          await deleteRecord(pointer.recordId).catch((deleteError) => {
            console.debug("room-outbox undecryptable record cleanup skipped", deleteError);
          });
          return {
            payload: null,
            recoveryLost: true,
            clonedFromParent: session.clonedFromParent,
          };
        }
      },

      async preSendCheck(pendingClientMessageId?: string): Promise<RoomOutboxPreSendStatus> {
        try {
          const currentCrypto = requireCrypto();
          requireIndexedDb();
          requireLocks();
          const storage = requireWritableSessionStorage(currentCrypto);
          const storedBefore = readStoredTabSession(storage);
          const priorTabId = activeSession?.tabId ?? null;
          const keyWasCleared =
            priorTabId !== null && (!storedBefore || storedBefore.tabId !== priorTabId);
          const session = await ensureOwnedTabSession();
          let pointerMissing = false;
          let recordMissing = false;
          if (pendingClientMessageId) {
            const ptr = readPointer(storage);
            pointerMissing =
              !ptr || ptr.tabId !== session.tabId || ptr.clientMessageId !== pendingClientMessageId;
            if (!pointerMissing && ptr) {
              const rawRecord = await getRecord(ptr.recordId);
              recordMissing = !isStoredCipherRecord(rawRecord) || rawRecord.tabId !== session.tabId;
            }
          }
          return {
            ok: true,
            clonedFromParent: session.clonedFromParent,
            keyLost: keyWasCleared || pointerMissing || recordMissing,
          };
        } catch (error) {
          const reason: OutboxUnavailableReason =
            error instanceof OutboxUnavailableError ? error.reason : "session_storage_unavailable";
          return {
            ok: false,
            reason,
            clonedFromParent: false,
            keyLost: true,
          };
        }
      },

      async save(
        payload: PostBotRoomMessagePayload,
        deliveryState: RoomOutboxDeliveryState = "retryable",
      ): Promise<void> {
        const validated = PendingRoomRequestSchema.parse(
          deliveryState === "retryable" ? payload : { ...payload, deliveryState },
        );
        if (validated.roomSendScope !== scope) {
          throw new Error("전송 계정이 바뀌었어요.");
        }
        const currentCrypto = requireCrypto();
        requireIndexedDb();
        requireLocks();
        const storage = requireWritableSessionStorage(currentCrypto);
        const session = await ensureOwnedTabSession();
        const previousPointer = readPointer(storage);

        const tracked = recordIdsByMessageId.get(validated.clientMessageId);
        const updateInPlace =
          deliveryState !== "retryable" &&
          previousPointer?.tabId === session.tabId &&
          previousPointer.clientMessageId === validated.clientMessageId &&
          tracked?.tabId === session.tabId &&
          tracked.recordId === previousPointer.recordId;
        const recordId = updateInPlace ? previousPointer.recordId : randomHex(currentCrypto, 16);
        const key = await deriveKey(currentCrypto, session.secret, recordId, scope);
        const iv = currentCrypto.getRandomValues(new Uint8Array(12));
        const cipher = await currentCrypto.subtle.encrypt(
          {
            name: "AES-GCM",
            iv,
            additionalData: buildAad(session.tabId, recordId, scope),
          },
          key,
          encoder.encode(JSON.stringify(validated)),
        );
        const now = (getEnv().now ?? Date.now)();
        inFlightRecordIds.add(recordId);
        try {
          await putRecord(recordId, {
            v: 2,
            tabId: session.tabId,
            iv,
            cipher,
            savedAt: now,
          });
          if (updateInPlace) return;
          try {
            storage.setItem(
              pointerKey,
              JSON.stringify({
                v: 2,
                recordId,
                clientMessageId: validated.clientMessageId,
                tabId: session.tabId,
              }),
            );
          } catch {
            await deleteRecord(recordId).catch((rollbackError) => {
              console.debug("room-outbox rollback delete failed", rollbackError);
            });
            throw new OutboxUnavailableError("persist_write_failed");
          }
        } finally {
          inFlightRecordIds.delete(recordId);
        }
        recordIdsByMessageId.set(validated.clientMessageId, {
          recordId,
          tabId: session.tabId,
        });
        if (
          previousPointer &&
          previousPointer.tabId === session.tabId &&
          previousPointer.recordId !== recordId
        ) {
          await deleteRecord(previousPointer.recordId).catch((cleanupError) => {
            console.debug("room-outbox previous record cleanup skipped", cleanupError);
          });
        }
      },

      async clear(clientMessageId: string): Promise<void> {
        const candidates: Array<{ readonly recordId: string; readonly tabId: string }> = [];
        const storage = getEnv().sessionStorage;
        if (storage) {
          try {
            const ptr = readPointer(storage);
            if (ptr && ptr.clientMessageId === clientMessageId) {
              candidates.push({ recordId: ptr.recordId, tabId: ptr.tabId });
              storage.removeItem(pointerKey);
            }
          } catch (clearError) {
            console.warn("room-outbox session pointer clear failed", clearError);
          }
        }
        const tracked = recordIdsByMessageId.get(clientMessageId);
        if (tracked) {
          candidates.push(tracked);
          recordIdsByMessageId.delete(clientMessageId);
        }
        if (candidates.length === 0) return;

        let verifiedSession: ExclusiveTabSession;
        try {
          verifiedSession = await ensureOwnedTabSession();
        } catch (ownershipError) {
          ownershipIsolated = true;
          console.debug(
            "room-outbox clear skipped IDB delete after ownership loss",
            ownershipError,
          );
          return;
        }

        const deletedIds = new Set<string>();
        for (const candidate of candidates) {
          if (candidate.tabId !== verifiedSession.tabId) continue;
          if (deletedIds.has(candidate.recordId)) continue;
          deletedIds.add(candidate.recordId);
          await deleteRecord(candidate.recordId);
        }
      },

      onResume(listener: () => void): () => void {
        resumeListeners.add(listener);
        return () => {
          resumeListeners.delete(listener);
        };
      },
    };
  };

  const releaseTabLock = (): void => {
    suspendedInBfcache = false;
    needsOwnershipReverify = false;
    if (activeSession) {
      activeSession.releaseLock();
      activeSession = null;
    }
  };

  const currentLockGeneration = (): number => activeSession?.lockGeneration ?? 0;

  return {
    open,
    sweepOrphans,
    releaseTabLock,
    resumeFromBfcache,
    currentLockGeneration,
  };
}

const defaultRuntime = createRoomOutboxRuntime();

export function openRoomOutbox(scope: string): Promise<RoomOutbox> {
  return defaultRuntime.open(scope);
}
