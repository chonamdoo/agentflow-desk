import { webcrypto } from "node:crypto";
import { describe, expect, it } from "vitest";
import type { PostBotRoomMessagePayload } from "@/components/bots/bots-api";
import {
  createRoomOutboxRuntime,
  OutboxUnavailableError,
  type RoomOutboxLocksLike,
  type RoomOutboxPageTransitionEvent,
  type RoomOutboxStorageLike,
  type RoomOutboxWindowNameLike,
  roomRequestId,
} from "@/components/bots/room-outbox";

import { RoomOutboxCoordinator } from "@/components/bots/room-outbox-coordinator";

const SCOPE_A = "a".repeat(64);
const SCOPE_B = "b".repeat(64);
const TEST_CRYPTO = webcrypto as unknown as Crypto;

interface MemoryStorage extends RoomOutboxStorageLike {
  readonly data: Map<string, string>;
  clone(): MemoryStorage;
  clearAll(): void;
}

function createMemoryStorage(initial?: Iterable<[string, string]>): MemoryStorage {
  const data = new Map<string, string>(initial);
  return {
    data,
    get length() {
      return data.size;
    },
    key(index: number) {
      return Array.from(data.keys())[index] ?? null;
    },
    getItem(key: string) {
      return data.get(key) ?? null;
    },
    setItem(key: string, value: string) {
      data.set(key, value);
    },
    removeItem(key: string) {
      data.delete(key);
    },
    clone() {
      return createMemoryStorage(data.entries());
    },
    clearAll() {
      data.clear();
    },
  };
}

function createWindowName(initial = ""): RoomOutboxWindowNameLike {
  let current = initial;
  return {
    get: () => current,
    set: (next: string) => {
      current = next;
    },
  };
}

function createMemoryLocks(): RoomOutboxLocksLike & { readonly held: Map<string, symbol> } {
  const held = new Map<string, symbol>();
  return {
    held,
    async request(name, _options, callback) {
      if (held.has(name)) {
        await callback(null);
        return;
      }
      const token = Symbol(name);
      held.set(name, token);
      try {
        await callback({ name });
      } finally {
        if (held.get(name) === token) held.delete(name);
      }
    },
    async query() {
      return {
        held: Array.from(held.keys(), (name) => ({ name })),
      };
    },
  };
}

interface FakeIdbHarness {
  readonly idb: IDBFactory;
  readonly stores: Map<string, Map<string, unknown>>;
  deleteCalls: number;
  seedVersion(version: number): void;
  setOnAfterPut(hook: (() => Promise<void>) | null): void;
  setFailOpen(shouldFail: boolean): void;
  setFailTx(mode: "abort" | "error" | null): void;
}

function createFakeIdb(): FakeIdbHarness {
  let dbVersion = 0;
  let onAfterPut: (() => Promise<void>) | null = null;
  let failOpen = false;
  let failTx: "abort" | "error" | null = null;
  const stores = new Map<string, Map<string, unknown>>();
  const harness: FakeIdbHarness = {
    idb: undefined as unknown as IDBFactory,
    stores,
    deleteCalls: 0,
    seedVersion: (version: number) => {
      dbVersion = version;
    },
    setOnAfterPut: (hook: (() => Promise<void>) | null) => {
      onAfterPut = hook;
    },
    setFailOpen: (shouldFail: boolean) => {
      failOpen = shouldFail;
    },
    setFailTx: (mode: "abort" | "error" | null) => {
      failTx = mode;
    },
  };

  const makeStoreObject = (storeName: string, markPut?: () => void): IDBObjectStore => {
    const entries = stores.get(storeName);
    if (!entries) throw new Error(`Missing object store ${storeName}`);

    const makeReq = <T>(result: T): IDBRequest<T> => {
      const req: Record<string, unknown> = { result, error: null, onsuccess: null, onerror: null };
      queueMicrotask(() => {
        if (typeof req.onsuccess === "function") {
          (req.onsuccess as (ev: Event) => void)(new Event("success"));
        }
      });
      return req as unknown as IDBRequest<T>;
    };

    const storeObj = {
      createIndex: () => ({}),
      put: (value: unknown, key: IDBValidKey) => {
        entries.set(String(key), value);
        markPut?.();
        return makeReq(key);
      },
      get: (key: IDBValidKey) => {
        return makeReq(entries.get(String(key)));
      },
      delete: (key: IDBValidKey) => {
        harness.deleteCalls += 1;
        entries.delete(String(key));
        return makeReq(undefined);
      },
      openCursor: () => {
        const snapshot = Array.from(entries.entries());
        let index = 0;
        const req: Record<string, unknown> = {
          result: null,
          error: null,
          onsuccess: null,
          onerror: null,
        };
        const advance = () => {
          queueMicrotask(() => {
            if (index >= snapshot.length) {
              req.result = null;
              if (typeof req.onsuccess === "function") {
                (req.onsuccess as (ev: Event) => void)(new Event("success"));
              }
              return;
            }
            const pair = snapshot[index];
            if (!pair) {
              req.result = null;
              if (typeof req.onsuccess === "function") {
                (req.onsuccess as (ev: Event) => void)(new Event("success"));
              }
              return;
            }
            const [primaryKey, value] = pair;
            index += 1;
            req.result = {
              primaryKey,
              value,
              delete: () => {
                entries.delete(primaryKey);
              },
              continue: () => {
                advance();
              },
            };
            if (typeof req.onsuccess === "function") {
              (req.onsuccess as (ev: Event) => void)(new Event("success"));
            }
          });
        };
        advance();
        return req as unknown as IDBRequest<IDBCursorWithValue | null>;
      },
    };
    return storeObj as unknown as IDBObjectStore;
  };

  const makeDb = (): IDBDatabase => {
    const db = {
      objectStoreNames: {
        contains: (name: string) => stores.has(name),
      },
      createObjectStore: (name: string) => {
        if (!stores.has(name)) stores.set(name, new Map());
        return makeStoreObject(name);
      },
      deleteObjectStore: (name: string) => {
        stores.delete(name);
      },
      transaction: (storeName: string) => {
        let didPut = false;
        const tx: Record<string, unknown> = {
          error: null,
          oncomplete: null,
          onabort: null,
          onerror: null,
          objectStore: () =>
            makeStoreObject(storeName, () => {
              didPut = true;
            }),
        };
        setTimeout(() => {
          if (failTx === "abort") {
            tx.error = new Error("AbortError");
            if (typeof tx.onabort === "function") {
              (tx.onabort as (ev: Event) => void)(new Event("abort"));
            }
            return;
          }
          if (failTx === "error") {
            tx.error = new Error("UnknownError");
            if (typeof tx.onerror === "function") {
              (tx.onerror as (ev: Event) => void)(new Event("error"));
            }
            return;
          }
          const finish = () => {
            if (typeof tx.oncomplete === "function") {
              (tx.oncomplete as (ev: Event) => void)(new Event("complete"));
            }
          };
          const hook = didPut ? onAfterPut : null;
          if (hook) {
            void hook().then(finish);
            return;
          }
          finish();
        }, 0);
        return tx as unknown as IDBTransaction;
      },
      close: () => {},
    };
    return db as unknown as IDBDatabase;
  };

  const idb = {
    open: (_name: string, version?: number) => {
      const targetVersion = version ?? 1;
      const req: Record<string, unknown> = {
        result: null,
        error: null,
        onupgradeneeded: null,
        onsuccess: null,
        onerror: null,
        onblocked: null,
      };
      queueMicrotask(() => {
        if (failOpen) {
          req.error = new Error("IDBOpenBlocked");
          if (typeof req.onerror === "function") {
            (req.onerror as (ev: Event) => void)(new Event("error"));
          }
          return;
        }
        const db = makeDb();
        req.result = db;
        if (dbVersion < targetVersion) {
          dbVersion = targetVersion;
          if (typeof req.onupgradeneeded === "function") {
            (req.onupgradeneeded as (ev: Event) => void)(new Event("upgradeneeded"));
          }
        }
        if (typeof req.onsuccess === "function") {
          (req.onsuccess as (ev: Event) => void)(new Event("success"));
        }
      });
      return req as unknown as IDBOpenDBRequest;
    },
  } as unknown as IDBFactory;

  return Object.assign(harness, { idb });
}

function samplePayload(
  scope: string,
  content: string,
  overrides: Partial<PostBotRoomMessagePayload> = {},
): PostBotRoomMessagePayload {
  return {
    clientMessageId: roomRequestId(),
    roomSendScope: scope,
    content,
    sendMode: "queue",
    turnSeq: 7,
    replyTarget: { mode: "bot", botId: "bot-architect" },
    attachments: [
      {
        type: "file",
        name: "secret-doc.txt",
        path: "secret-doc.txt",
        mediaType: "text/plain",
        source: { type: "base64", data: "c2VjcmV0LWJ5dGVz" },
      },
    ],
    ...overrides,
  };
}

describe("room-outbox per-tab secret, exclusive lease ownership, cloned-tab isolation, and zero-orphan invariants", () => {
  it("separates per-tab secret from ciphertext storage so IndexedDB + scope cannot derive decryption key", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storage = createMemoryStorage();
    const windowName = createWindowName();

    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName,
    });

    const box = await runtime.open(SCOPE_A);
    const payload = samplePayload(SCOPE_A, "민감한 본문 내용");
    await box.save(payload);

    const entries = fakeIdb.stores.get("entries");
    expect(entries?.size).toBe(1);
    const firstEntry = Array.from(entries?.entries() ?? [])[0];
    if (!firstEntry) throw new Error("expected stored outbox entry");
    const [recordId, rawRecord] = firstEntry;
    expect(recordId).toMatch(/^[a-f0-9]{32}$/);
    expect(recordId).not.toBe(payload.clientMessageId);

    const record = rawRecord as {
      v: number;
      tabId: string;
      iv: Uint8Array;
      cipher: ArrayBuffer;
      savedAt: number;
    };
    const serializedMeta = JSON.stringify({
      recordId,
      tabId: record.tabId,
      savedAt: record.savedAt,
    });
    expect(serializedMeta).not.toContain(payload.clientMessageId);
    expect(serializedMeta).not.toContain(SCOPE_A);
    expect(serializedMeta).not.toContain("민감한 본문 내용");
    expect(serializedMeta).not.toContain("secret-doc.txt");

    const cipherTextStr = Buffer.from(record.cipher).toString("utf8");
    expect(cipherTextStr).not.toContain("민감한 본문 내용");
    expect(cipherTextStr).not.toContain(payload.clientMessageId);

    const guessedBits = await TEST_CRYPTO.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(`room-request-v1:${recordId}:${SCOPE_A}`),
    );
    const guessedKey = await TEST_CRYPTO.subtle.importKey("raw", guessedBits, "AES-GCM", false, [
      "decrypt",
    ]);
    const guessedIv = new Uint8Array(new ArrayBuffer(record.iv.byteLength));
    guessedIv.set(record.iv);
    await expect(
      TEST_CRYPTO.subtle.decrypt({ name: "AES-GCM", iv: guessedIv }, guessedKey, record.cipher),
    ).rejects.toThrow();

    runtime.releaseTabLock();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const reloaded = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName,
    });
    const restoredBox = await reloaded.open(SCOPE_A);
    expect(restoredBox.clonedFromParent).toBe(false);
    const restored = await restoredBox.read();
    expect(restored).toEqual({
      payload,
      deliveryState: "retryable",
      recoveryLost: false,
      clonedFromParent: false,
    });

    await restoredBox.clear(payload.clientMessageId);
    expect(entries?.size).toBe(0);
    reloaded.releaseTabLock();
  });

  it("isolates a tab cloned AFTER failure without leaking or deleting the parent tab pending retry", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storageA = createMemoryStorage();
    const windowNameA = createWindowName();

    const tabA = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageA,
      locks,
      windowName: windowNameA,
    });
    const boxA = await tabA.open(SCOPE_A);
    const payloadA = samplePayload(SCOPE_A, "탭 A 보류 요청");
    await boxA.save(payloadA);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    const storageB = storageA.clone();
    const tabB = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageB,
      locks,
      windowName: createWindowName(""),
    });
    const boxB = await tabB.open(SCOPE_A);
    expect(boxB.clonedFromParent).toBe(true);
    expect(await boxB.read()).toEqual({
      payload: null,
      recoveryLost: false,
      clonedFromParent: true,
    });
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    const payloadB = samplePayload(SCOPE_A, "탭 B 독립 요청");
    await boxB.save(payloadB);
    expect(fakeIdb.stores.get("entries")?.size).toBe(2);
    await boxB.clear(payloadB.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    tabA.releaseTabLock();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const tabAReloaded = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageA,
      locks,
      windowName: windowNameA,
    });
    const boxAReloaded = await tabAReloaded.open(SCOPE_A);
    expect(await boxAReloaded.read()).toEqual({
      payload: payloadA,
      deliveryState: "retryable",
      recoveryLost: false,
      clonedFromParent: false,
    });

    await boxAReloaded.clear(payloadA.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    tabAReloaded.releaseTabLock();
    tabB.releaseTabLock();
  });

  it("fails closed when a same-tabId clone holds the exclusive lock while original tab returns via pageshow", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storageA = createMemoryStorage();
    const windowNameA = createWindowName();

    let firePagehideA: ((event?: RoomOutboxPageTransitionEvent) => void) | null = null;
    let firePageshowA: ((event?: RoomOutboxPageTransitionEvent) => void) | null = null;

    const tabA = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageA,
      locks,
      windowName: windowNameA,
      addPagehideListener: (listener) => {
        firePagehideA = listener;
      },
      addPageshowListener: (listener) => {
        firePageshowA = listener;
      },
    });
    const boxA = await tabA.open(SCOPE_A);
    const payloadA = samplePayload(SCOPE_A, "원본 탭 요청");
    await boxA.save(payloadA);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    const pagehideA = firePagehideA as ((event?: RoomOutboxPageTransitionEvent) => void) | null;
    const pageshowA = firePageshowA as ((event?: RoomOutboxPageTransitionEvent) => void) | null;
    pagehideA?.({ persisted: true });

    locks.held.clear();

    const storageB = storageA.clone();
    const tabB = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageB,
      locks,
      windowName: createWindowName(windowNameA.get()),
    });
    const boxB = await tabB.open(SCOPE_A);
    const payloadB = samplePayload(SCOPE_A, "동일 tabId 타 탭 요청");
    await boxB.save(payloadB);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    pageshowA?.({ persisted: true });
    const resumedOk = await tabA.resumeFromBfcache();
    expect(resumedOk).toBe(false);

    await expect(boxA.read()).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "ownership_conflict",
    });
    await expect(boxA.save(samplePayload(SCOPE_A, "충돌 쓰기 금지"))).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "ownership_conflict",
    });
    await boxA.clear(payloadA.clientMessageId);

    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    expect((await boxB.read()).payload).toEqual(payloadB);

    await boxB.clear(payloadB.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    tabB.releaseTabLock();
  });

  it("fails closed when Web Locks API is missing or throws during ownership probe", async () => {
    const fakeIdb = createFakeIdb();
    const runtimeWithoutLocks = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: createMemoryStorage(),
      locks: undefined,
      windowName: createWindowName(),
    });
    await expect(runtimeWithoutLocks.open(SCOPE_A)).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "web_locks_unavailable",
    });
    expect(fakeIdb.stores.get("entries")?.size ?? 0).toBe(0);

    const baseLocks = createMemoryLocks();
    let failLeaseProbe = false;
    const flakyLocks: RoomOutboxLocksLike = {
      request: (name, options, callback) => {
        if (failLeaseProbe && name.startsWith("af-room-outbox-lease:")) {
          return Promise.reject(new Error("locks failed"));
        }
        return baseLocks.request(name, options, callback);
      },
      query: () => baseLocks.query?.() ?? Promise.resolve({ held: [] }),
    };

    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: createMemoryStorage(),
      locks: flakyLocks,
      windowName: createWindowName(),
    });
    const box = await runtime.open(SCOPE_A);
    const payload = samplePayload(SCOPE_A, "락 오류 fail-closed");
    await box.save(payload);

    failLeaseProbe = true;
    await expect(box.read()).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "ownership_conflict",
    });
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    runtime.releaseTabLock();
  });

  it("leaves zero orphan entries when sessionStorage is blocked at open or fails during pointer commit", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();

    const blockedStorage: RoomOutboxStorageLike = {
      length: 0,
      key: () => null,
      getItem: () => null,
      setItem: () => {
        throw new Error("QuotaExceededError");
      },
      removeItem: () => {},
    };
    const blockedRuntime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: blockedStorage,
      locks,
      windowName: createWindowName(),
    });
    await expect(blockedRuntime.open(SCOPE_A)).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "session_storage_unavailable",
    });
    expect(fakeIdb.stores.get("entries")?.size ?? 0).toBe(0);

    const backing = createMemoryStorage();
    let failPointerWrite = false;
    const flakyStorage: RoomOutboxStorageLike = {
      get length() {
        return backing.length;
      },
      key: (i) => backing.key(i),
      getItem: (k) => backing.getItem(k),
      setItem: (k, v) => {
        if (failPointerWrite && k.startsWith("af-room-outbox:ptr:v2:")) {
          throw new Error("QuotaExceededError");
        }
        backing.setItem(k, v);
      },
      removeItem: (k) => backing.removeItem(k),
    };
    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: flakyStorage,
      locks,
      windowName: createWindowName(),
    });
    const box = await runtime.open(SCOPE_A);
    failPointerWrite = true;
    await expect(box.save(samplePayload(SCOPE_A, "롤백 대상"))).rejects.toBeInstanceOf(
      OutboxUnavailableError,
    );
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    runtime.releaseTabLock();
  });

  it("never deletes a newly saved or in-flight record when sweepOrphans interleaves with save", async () => {
    const fakeIdb = createFakeIdb();
    const baseLocks = createMemoryLocks();
    const storage = createMemoryStorage();
    const windowName = createWindowName();

    const queryStarted = Promise.withResolvers<void>();
    const releaseQuery = Promise.withResolvers<void>();
    let pauseNextQuery = false;

    const interleavedLocks: RoomOutboxLocksLike = {
      request: (name, options, callback) => baseLocks.request(name, options, callback),
      async query() {
        const snapshot = await baseLocks.query?.();
        if (pauseNextQuery) {
          pauseNextQuery = false;
          queryStarted.resolve();
          await releaseQuery.promise;
        }
        return snapshot ?? { held: [] };
      },
    };

    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks: interleavedLocks,
      windowName,
    });
    const box = await runtime.open(SCOPE_A);

    pauseNextQuery = true;
    const sweepDuringQuery = runtime.sweepOrphans();
    await queryStarted.promise;

    const payload1 = samplePayload(SCOPE_A, "스윕 쿼리 중 저장");
    await box.save(payload1);
    releaseQuery.resolve();
    expect(await sweepDuringQuery).toBe(0);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    expect((await box.read()).payload).toEqual(payload1);
    await box.clear(payload1.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);

    const putEntered = Promise.withResolvers<void>();
    const releasePut = Promise.withResolvers<void>();
    fakeIdb.setOnAfterPut(async () => {
      putEntered.resolve();
      await releasePut.promise;
    });

    const payload2 = samplePayload(SCOPE_A, "put과 setItem 사이 스윕");
    const savePromise = box.save(payload2);
    await putEntered.promise;
    fakeIdb.setOnAfterPut(null);

    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    expect(await runtime.sweepOrphans()).toBe(0);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    releasePut.resolve();
    await savePromise;
    expect((await box.read()).payload).toEqual(payload2);
    await box.clear(payload2.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    runtime.releaseTabLock();
  });

  it("reports recoveryLost=true when tab secret is missing or corrupted without deleting live peer tab IDB records", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storageA = createMemoryStorage();
    const windowNameA = createWindowName();

    const tabA = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageA,
      locks,
      windowName: windowNameA,
    });
    const boxA = await tabA.open(SCOPE_A);
    const payloadA = samplePayload(SCOPE_A, "활성 탭 A 보류 요청");
    await boxA.save(payloadA);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    const storagePeerMissingSecret = storageA.clone();
    storagePeerMissingSecret.removeItem("af-room-outbox:tab:v2");
    const tabMissing = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storagePeerMissingSecret,
      locks,
      windowName: createWindowName(""),
    });
    const boxMissing = await tabMissing.open(SCOPE_A);
    expect(await boxMissing.read()).toEqual({
      payload: null,
      recoveryLost: true,
      clonedFromParent: false,
    });
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    const storagePeerCorruptSecret = storageA.clone();
    storagePeerCorruptSecret.setItem("af-room-outbox:tab:v2", "{corrupt");
    const tabCorrupt = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storagePeerCorruptSecret,
      locks,
      windowName: createWindowName(""),
    });
    const boxCorrupt = await tabCorrupt.open(SCOPE_A);
    expect(await boxCorrupt.read()).toEqual({
      payload: null,
      recoveryLost: true,
      clonedFromParent: false,
    });
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    expect((await boxA.read()).payload).toEqual(payloadA);
    await boxA.clear(payloadA.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    tabA.releaseTabLock();
    tabMissing.releaseTabLock();
    tabCorrupt.releaseTabLock();
  });

  it("preserves ownership across bfcache pagehide, reacquires dropped lock when uncontested, and sweeps dead tabs after 60s", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    let clock = 2_000_000;
    const storageA = createMemoryStorage();
    const windowNameA = createWindowName();

    let firePagehide: ((event?: RoomOutboxPageTransitionEvent) => void) | null = null;
    let firePageshow: ((event?: RoomOutboxPageTransitionEvent) => void) | null = null;

    const tabA = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageA,
      locks,
      windowName: windowNameA,
      now: () => clock,
      deadTabGraceMs: 60_000,
      addPagehideListener: (listener) => {
        firePagehide = listener;
      },
      addPageshowListener: (listener) => {
        firePageshow = listener;
      },
    });
    const boxA = await tabA.open(SCOPE_A);
    const payloadA = samplePayload(SCOPE_A, "bfcache 보류 요청");
    await boxA.save(payloadA);
    const initialGen = tabA.currentLockGeneration();
    expect(initialGen).toBeGreaterThan(0);

    let resumeCount = 0;
    const unsub = boxA.onResume?.(() => {
      resumeCount += 1;
    });

    const pagehideHandler = firePagehide as
      | ((event?: RoomOutboxPageTransitionEvent) => void)
      | null;
    const pageshowHandler = firePageshow as
      | ((event?: RoomOutboxPageTransitionEvent) => void)
      | null;
    pagehideHandler?.({ persisted: true });

    clock += 120_000;
    const tabB = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: createMemoryStorage(),
      locks,
      windowName: createWindowName(),
      now: () => clock,
      deadTabGraceMs: 60_000,
    });
    await tabB.open(SCOPE_A);
    expect(await tabB.sweepOrphans()).toBe(0);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    const [tabALockName] = Array.from(locks.held.keys()).filter((name) =>
      name.startsWith("af-room-outbox-tab:"),
    );
    const [tabALeaseName] = Array.from(locks.held.keys()).filter((name) =>
      name.startsWith("af-room-outbox-lease:"),
    );
    if (tabALockName) locks.held.delete(tabALockName);
    if (tabALeaseName) locks.held.delete(tabALeaseName);

    pageshowHandler?.({ persisted: true });
    expect(await tabA.resumeFromBfcache()).toBe(true);
    expect(tabA.currentLockGeneration()).toBeGreaterThan(initialGen);
    expect(locks.held.has(tabALockName ?? "")).toBe(true);
    expect(resumeCount).toBeGreaterThanOrEqual(1);
    expect((await boxA.read()).payload).toEqual(payloadA);

    pagehideHandler?.({ persisted: false });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(locks.held.has(tabALockName ?? "")).toBe(false);

    clock += 120_000;
    expect(await tabB.sweepOrphans()).toBe(1);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);

    unsub?.();
    tabB.releaseTabLock();
  });

  it("prevents cross-scope pointer replay via HKDF info and AES-GCM AAD authentication and cleans legacy v1 store", async () => {
    const fakeIdb = createFakeIdb();
    fakeIdb.seedVersion(1);
    fakeIdb.stores.set("pending", new Map([["legacy-client-msg-id", { saved: Date.now() }]]));

    const locks = createMemoryLocks();
    const storage = createMemoryStorage();
    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName: createWindowName(),
    });
    const boxA = await runtime.open(SCOPE_A);
    expect(fakeIdb.stores.has("pending")).toBe(false);
    expect(fakeIdb.stores.has("entries")).toBe(true);

    const boxB = await runtime.open(SCOPE_B);
    const payloadA = samplePayload(SCOPE_A, "계정 A 기밀 메시지");
    await boxA.save(payloadA);
    expect((await boxB.read()).payload).toBeNull();

    const ptrKeyA = Array.from(storage.data.keys()).find((k) =>
      k.startsWith("af-room-outbox:ptr:v2:"),
    );
    if (!ptrKeyA) throw new Error("expected scope A pointer");
    const ptrValA = storage.getItem(ptrKeyA);
    if (!ptrValA) throw new Error("expected scope A pointer value");

    const digestB = Buffer.from(
      await TEST_CRYPTO.subtle.digest("SHA-256", new TextEncoder().encode(SCOPE_B)),
    ).toString("hex");
    const ptrKeyB = `af-room-outbox:ptr:v2:${digestB}`;
    storage.setItem(ptrKeyB, ptrValA);

    expect(await boxB.read()).toEqual({
      payload: null,
      recoveryLost: true,
      clonedFromParent: false,
    });
    expect(storage.getItem(ptrKeyB)).toBeNull();
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    runtime.releaseTabLock();
  });

  it("skips IDB delete in clear() and isolates when same-tabId clone took exclusive lock before bfcache resume finishes", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storageA = createMemoryStorage();
    const windowNameA = createWindowName();

    let firePagehideA: ((event?: RoomOutboxPageTransitionEvent) => void) | null = null;
    const tabA = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageA,
      locks,
      windowName: windowNameA,
      addPagehideListener: (listener) => {
        firePagehideA = listener;
      },
    });
    const boxA = await tabA.open(SCOPE_A);
    const payloadA = samplePayload(SCOPE_A, "원본 탭 보류 요청");
    await boxA.save(payloadA);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    const pagehideA = firePagehideA as ((event?: RoomOutboxPageTransitionEvent) => void) | null;
    pagehideA?.({ persisted: true });
    locks.held.clear();

    const storageB = storageA.clone();
    const tabB = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageB,
      locks,
      windowName: createWindowName(windowNameA.get()),
    });
    const boxB = await tabB.open(SCOPE_A);
    expect((await boxB.read()).payload).toEqual(payloadA);

    const deletesBefore = fakeIdb.deleteCalls;
    await boxA.clear(payloadA.clientMessageId);

    expect(fakeIdb.deleteCalls).toBe(deletesBefore);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    const ptrKeysA = Array.from(storageA.data.keys()).filter((k) =>
      k.startsWith("af-room-outbox:ptr:v2:"),
    );
    expect(ptrKeysA.length).toBe(0);
    await expect(boxA.read()).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "ownership_conflict",
    });
    expect((await boxB.read()).payload).toEqual(payloadA);

    await boxB.clear(payloadA.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    tabB.releaseTabLock();
  });

  it("serializes concurrent multi-room session reacquisition in the same tab without self-conflict", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storage = createMemoryStorage();
    const windowName = createWindowName();

    let firePagehide: ((event?: RoomOutboxPageTransitionEvent) => void) | null = null;
    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName,
      addPagehideListener: (listener) => {
        firePagehide = listener;
      },
    });
    const boxA = await runtime.open(SCOPE_A);
    const boxB = await runtime.open(SCOPE_B);
    const initialGen = runtime.currentLockGeneration();

    const pagehide = firePagehide as ((event?: RoomOutboxPageTransitionEvent) => void) | null;
    pagehide?.({ persisted: true });
    locks.held.clear();

    const payloadA = samplePayload(SCOPE_A, "방 A 동시 재획득");
    const payloadB = samplePayload(SCOPE_B, "방 B 동시 재획득");
    const [, , resumed] = await Promise.all([
      boxA.save(payloadA),
      boxB.save(payloadB),
      runtime.resumeFromBfcache(),
    ]);

    expect(resumed).toBe(true);
    expect(runtime.currentLockGeneration()).toBeGreaterThan(initialGen);
    expect((await boxA.read()).payload).toEqual(payloadA);
    expect((await boxB.read()).payload).toEqual(payloadB);
    expect(fakeIdb.stores.get("entries")?.size).toBe(2);

    await boxA.clear(payloadA.clientMessageId);
    await boxB.clear(payloadB.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    runtime.releaseTabLock();
  });

  it("reports keyLost=true in preSendCheck when IDB ciphertext was swept while sessionStorage pointer remains", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storage = createMemoryStorage();
    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName: createWindowName(),
    });
    const box = await runtime.open(SCOPE_A);
    const payload = samplePayload(SCOPE_A, "60초 정리 대상");
    await box.save(payload);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);

    fakeIdb.stores.get("entries")?.clear();

    const check = await box.preSendCheck(payload.clientMessageId);
    expect(check).toEqual({
      ok: true,
      clonedFromParent: false,
      keyLost: true,
    });
    runtime.releaseTabLock();
  });

  it("rethrows OutboxUnavailableError from read() without deleting the sessionStorage pointer", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storage = createMemoryStorage();
    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName: createWindowName(),
    });
    const box = await runtime.open(SCOPE_A);
    const payload = samplePayload(SCOPE_A, "IDB 장애 보존 대상");
    await box.save(payload);
    const ptrKeysBefore = Array.from(storage.data.keys()).filter((k) =>
      k.startsWith("af-room-outbox:ptr:v2:"),
    );
    expect(ptrKeysBefore.length).toBe(1);

    fakeIdb.setFailOpen(true);
    await expect(box.read()).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "indexeddb_unavailable",
    });

    const ptrKeysAfter = Array.from(storage.data.keys()).filter((k) =>
      k.startsWith("af-room-outbox:ptr:v2:"),
    );
    expect(ptrKeysAfter).toEqual(ptrKeysBefore);

    fakeIdb.setFailOpen(false);
    expect((await box.read()).payload).toEqual(payload);
    await box.clear(payload.clientMessageId);
    runtime.releaseTabLock();
  });

  it("persists unknown and reserved deliveryState in encrypted payload across reload without leaking into wire payload", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storage = createMemoryStorage();
    const windowName = createWindowName();

    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName,
    });
    const box = await runtime.open(SCOPE_A);
    const payload = samplePayload(SCOPE_A, "unknown 새로고침 유지");
    await box.save(payload, "unknown");

    runtime.releaseTabLock();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const reloaded = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName,
    });
    const restoredBox = await reloaded.open(SCOPE_A);
    const restored = await restoredBox.read();
    expect(restored).toEqual({
      payload,
      deliveryState: "unknown",
      recoveryLost: false,
      clonedFromParent: false,
    });
    expect(restored.payload && "deliveryState" in restored.payload).toBe(false);

    await restoredBox.save(payload, "reserved");
    expect((await restoredBox.read()).deliveryState).toBe("reserved");

    await restoredBox.clear(payload.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    reloaded.releaseTabLock();
  });

  it("re-verifies bfcacheEpoch when pagehide and peer lock takeover overlap an in-flight lease probe so clear and save fail closed", async () => {
    const fakeIdb = createFakeIdb();
    const baseLocks = createMemoryLocks();
    const storageA = createMemoryStorage();
    const windowNameA = createWindowName();

    let pauseNextLeaseProbe = false;
    const probeEntered = Promise.withResolvers<void>();
    const releaseProbe = Promise.withResolvers<void>();

    const interleavedLocks: RoomOutboxLocksLike = {
      async request(name, options, callback) {
        if (pauseNextLeaseProbe && name.startsWith("af-room-outbox-lease:")) {
          pauseNextLeaseProbe = false;
          const result = baseLocks.request(name, options, async (lock) => {
            probeEntered.resolve();
            await releaseProbe.promise;
            await callback(lock);
          });
          return result;
        }
        return baseLocks.request(name, options, callback);
      },
      query: () => baseLocks.query?.() ?? Promise.resolve({ held: [] }),
    };

    let firePagehideA: ((event?: RoomOutboxPageTransitionEvent) => void) | null = null;
    const tabA = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageA,
      locks: interleavedLocks,
      windowName: windowNameA,
      addPagehideListener: (listener) => {
        firePagehideA = listener;
      },
    });
    const boxA = await tabA.open(SCOPE_A);
    const payloadA = samplePayload(SCOPE_A, "진행 중 probe 경합 대상");
    await boxA.save(payloadA);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    const storageB = storageA.clone();

    pauseNextLeaseProbe = true;
    const deletesBefore = fakeIdb.deleteCalls;
    const clearPromise = boxA.clear(payloadA.clientMessageId);
    await probeEntered.promise;

    const pagehideA = firePagehideA as ((event?: RoomOutboxPageTransitionEvent) => void) | null;
    pagehideA?.({ persisted: true });
    baseLocks.held.clear();

    const tabB = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storageB,
      locks: baseLocks,
      windowName: createWindowName(windowNameA.get()),
    });
    const boxB = await tabB.open(SCOPE_A);
    expect((await boxB.read()).payload).toEqual(payloadA);

    releaseProbe.resolve();
    await clearPromise;

    expect(fakeIdb.deleteCalls).toBe(deletesBefore);
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    await expect(boxA.save(samplePayload(SCOPE_A, "탈취 뒤 쓰기 금지"))).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "ownership_conflict",
    });
    expect(fakeIdb.stores.get("entries")?.size).toBe(1);
    expect((await boxB.read()).payload).toEqual(payloadA);

    await boxB.clear(payloadA.clientMessageId);
    expect(fakeIdb.stores.get("entries")?.size).toBe(0);
    tabB.releaseTabLock();
  });

  it("wraps withStore tx.onabort and tx.onerror as OutboxUnavailableError so read() preserves the sessionStorage pointer", async () => {
    const fakeIdb = createFakeIdb();
    const locks = createMemoryLocks();
    const storage = createMemoryStorage();
    const runtime = createRoomOutboxRuntime({
      crypto: TEST_CRYPTO,
      indexedDB: fakeIdb.idb,
      sessionStorage: storage,
      locks,
      windowName: createWindowName(),
    });
    const box = await runtime.open(SCOPE_A);
    const payload = samplePayload(SCOPE_A, "트랜잭션 오류 보존 대상");
    await box.save(payload);
    const ptrKeysBefore = Array.from(storage.data.keys()).filter((k) =>
      k.startsWith("af-room-outbox:ptr:v2:"),
    );
    expect(ptrKeysBefore.length).toBe(1);

    fakeIdb.setFailTx("abort");
    await expect(box.read()).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "indexeddb_unavailable",
    });
    expect(
      Array.from(storage.data.keys()).filter((k) => k.startsWith("af-room-outbox:ptr:v2:")),
    ).toEqual(ptrKeysBefore);

    fakeIdb.setFailTx("error");
    await expect(box.read()).rejects.toMatchObject({
      name: "OutboxUnavailableError",
      reason: "indexeddb_unavailable",
    });
    expect(
      Array.from(storage.data.keys()).filter((k) => k.startsWith("af-room-outbox:ptr:v2:")),
    ).toEqual(ptrKeysBefore);

    fakeIdb.setFailTx(null);
    expect((await box.read()).payload).toEqual(payload);
    await box.clear(payload.clientMessageId);
    runtime.releaseTabLock();
  });
});

it.each(["unknown", "reserved"] as const)(
  "retains %s POST guard without rewriting an existing storage pointer",
  async (launchState) => {
    const storage = createMemoryStorage();
    const env = {
      crypto: TEST_CRYPTO,
      indexedDB: createFakeIdb().idb,
      sessionStorage: storage,
      locks: createMemoryLocks(),
      windowName: createWindowName(),
    };
    const runtime = createRoomOutboxRuntime(env);
    const coord = new RoomOutboxCoordinator({ openOutbox: (scope) => runtime.open(scope) });
    await coord.ensureHydrated(SCOPE_A);
    const payload = samplePayload(SCOPE_A, "test");
    const ticket = coord.beginSend(SCOPE_A, payload.clientMessageId);
    if (!ticket) throw Error("no ticket");
    await coord.persistBeforeSend(ticket, payload, false);
    const original = storage.setItem;
    let denied = 0;
    storage.setItem = (key, value) => {
      if (value.includes(payload.clientMessageId)) {
        denied++;
        throw new Error("QuotaExceededError");
      }
      original(key, value);
    };
    await coord.failSend(ticket, payload, {
      ok: false,
      statusCode: 409,
      code:
        launchState === "unknown" ? "room_queue_launch_uncertain" : "room_queue_launch_reserved",
      launchState,
      error: launchState,
    });
    expect(denied).toBe(0);
    expect(coord.getPending(SCOPE_A)?.deliveryState).toBe(launchState);
    storage.setItem = original;
    runtime.releaseTabLock();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const reloaded = createRoomOutboxRuntime(env);
    const next = new RoomOutboxCoordinator({ openOutbox: (scope) => reloaded.open(scope) });
    await next.ensureHydrated(SCOPE_A);
    const restored = next.getPending(SCOPE_A)?.deliveryState;
    expect(next.getPending(SCOPE_A)?.payload).toEqual(payload);
    const ticket2 = next.beginSend(SCOPE_A, payload.clientMessageId);
    reloaded.releaseTabLock();
    expect({ restored, allowed: Boolean(ticket2) }).toEqual({
      restored: launchState,
      allowed: false,
    });
  },
);
