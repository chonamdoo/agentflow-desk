import { describe, expect, it, vi } from "vitest";
import type { PostBotRoomMessagePayload } from "@/components/bots/bots-api";
import {
  OutboxUnavailableError,
  type RoomOutbox,
  type RoomOutboxDeliveryState,
  type RoomOutboxReadResult,
  roomRequestId,
} from "@/components/bots/room-outbox";
import { RoomOutboxCoordinator } from "@/components/bots/room-outbox-coordinator";

const SCOPE_A = "a".repeat(64);
const SCOPE_B = "b".repeat(64);

function makePayload(scope: string, content: string): PostBotRoomMessagePayload {
  return {
    clientMessageId: roomRequestId(),
    roomSendScope: scope,
    content,
    sendMode: "steer",
  };
}

interface ControllableOutbox {
  readonly box: RoomOutbox;
  readonly stored: Map<string, PostBotRoomMessagePayload>;
  readonly unsubSpy: ReturnType<typeof vi.fn>;
  readonly saveSpy: ReturnType<typeof vi.fn>;
  readonly clearSpy: ReturnType<typeof vi.fn>;
  readonly readSpy: ReturnType<typeof vi.fn>;
  triggerResume(): void;
  setReadHook(fn: (() => Promise<RoomOutboxReadResult>) | null): void;
  setSaveHook(fn: ((payload: PostBotRoomMessagePayload) => Promise<void>) | null): void;
}

function createControllableOutbox(): ControllableOutbox {
  const stored = new Map<string, PostBotRoomMessagePayload>();
  const storedStates = new Map<string, RoomOutboxDeliveryState>();
  let resumeListener: (() => void) | null = null;
  let readHook: (() => Promise<RoomOutboxReadResult>) | null = null;
  let saveHook: ((payload: PostBotRoomMessagePayload) => Promise<void>) | null = null;

  const unsubSpy = vi.fn(() => {
    resumeListener = null;
  });

  const readSpy = vi.fn(async (): Promise<RoomOutboxReadResult> => {
    if (readHook) return readHook();
    const first = Array.from(stored.values())[0] ?? null;
    if (!first) {
      return { payload: null, recoveryLost: false, clonedFromParent: false };
    }
    return {
      payload: first,
      deliveryState: storedStates.get(first.clientMessageId) ?? "retryable",
      recoveryLost: false,
      clonedFromParent: false,
    };
  });

  const saveSpy = vi.fn(
    async (
      payload: PostBotRoomMessagePayload,
      deliveryState: RoomOutboxDeliveryState = "retryable",
    ) => {
      if (saveHook) {
        await saveHook(payload);
      }
      stored.clear();
      storedStates.clear();
      stored.set(payload.clientMessageId, payload);
      storedStates.set(payload.clientMessageId, deliveryState);
    },
  );

  const clearSpy = vi.fn(async (clientMessageId: string) => {
    stored.delete(clientMessageId);
    storedStates.delete(clientMessageId);
  });

  const box: RoomOutbox = {
    clonedFromParent: false,
    read: readSpy,
    preSendCheck: vi.fn(async () => ({ ok: true, clonedFromParent: false, keyLost: false })),
    save: saveSpy,
    clear: clearSpy,
    onResume: (listener) => {
      resumeListener = listener;
      return unsubSpy;
    },
  };

  return {
    box,
    stored,
    unsubSpy,
    saveSpy,
    clearSpy,
    readSpy,
    triggerResume: () => {
      resumeListener?.();
    },
    setReadHook: (fn) => {
      readHook = fn;
    },
    setSaveHook: (fn) => {
      saveHook = fn;
    },
  };
}

describe("RoomOutboxCoordinator (Choice A single-owner serialized coordinator)", () => {
  it("prevents M1 resurrection when user cancels or 200 OK completes while bfcache restore read is in flight", async () => {
    const outbox = createControllableOutbox();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    await coordinator.ensureHydrated(SCOPE_A);

    const m1 = makePayload(SCOPE_A, "M1 취소 대상");
    const ticket = coordinator.beginSend(SCOPE_A, m1.clientMessageId);
    if (!ticket) throw new Error("expected ticket");
    await coordinator.persistBeforeSend(ticket, m1, false);
    await coordinator.failSend(ticket, m1, { ok: false, error: "offline" });
    expect(outbox.saveSpy).toHaveBeenCalledTimes(1);

    const readEntered = Promise.withResolvers<void>();
    const releaseRead = Promise.withResolvers<RoomOutboxReadResult>();
    outbox.setReadHook(async () => {
      readEntered.resolve();
      return releaseRead.promise;
    });

    const resumePromise = coordinator.syncAfterResume(SCOPE_A);
    await readEntered.promise;

    const cancelPromise = coordinator.cancelPending(SCOPE_A, m1.clientMessageId);
    expect(coordinator.getPending(SCOPE_A)).toBeNull();

    releaseRead.resolve({ payload: null, recoveryLost: true, clonedFromParent: false });
    await Promise.all([resumePromise, cancelPromise]);

    expect(outbox.saveSpy).toHaveBeenCalledTimes(1);
    expect(outbox.clearSpy).toHaveBeenCalledWith(m1.clientMessageId);
    expect(outbox.stored.size).toBe(0);
    expect(coordinator.getPending(SCOPE_A)).toBeNull();
  });

  it("clears M1 from storage if cancel or 200 OK arrives after resume save has already started", async () => {
    const outbox = createControllableOutbox();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    await coordinator.ensureHydrated(SCOPE_A);

    const m1 = makePayload(SCOPE_A, "M1 저장 중 완료");
    const t1 = coordinator.beginSend(SCOPE_A, m1.clientMessageId);
    if (!t1) throw new Error("expected t1");
    await coordinator.persistBeforeSend(t1, m1, false);
    await coordinator.failSend(t1, m1, { ok: false, error: "offline" });

    outbox.stored.clear();
    const saveEntered = Promise.withResolvers<void>();
    const releaseSave = Promise.withResolvers<void>();
    outbox.setSaveHook(async () => {
      saveEntered.resolve();
      await releaseSave.promise;
    });

    const resumePromise = coordinator.syncAfterResume(SCOPE_A);
    await saveEntered.promise;
    outbox.setSaveHook(null);

    const t2 = coordinator.beginSend(SCOPE_A, m1.clientMessageId);
    if (!t2) throw new Error("expected retry ticket");
    const completePromise = coordinator.completeSend(t2);

    releaseSave.resolve();
    await Promise.all([resumePromise, completePromise]);

    expect(outbox.stored.size).toBe(0);
    expect(coordinator.getPending(SCOPE_A)).toBeNull();
  });

  it("prevents phantom lock when pageshow restore arrives while new M2 send is in flight", async () => {
    const outbox = createControllableOutbox();
    const onRestored = vi.fn();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
      onRestored,
    });
    await coordinator.ensureHydrated(SCOPE_A);

    const readEntered = Promise.withResolvers<void>();
    const releaseRead = Promise.withResolvers<RoomOutboxReadResult>();
    outbox.setReadHook(async () => {
      readEntered.resolve();
      return releaseRead.promise;
    });

    const resumePromise = coordinator.syncAfterResume(SCOPE_A);
    await readEntered.promise;

    const m2 = makePayload(SCOPE_A, "새 M2 전송");
    const ticket = coordinator.beginSend(SCOPE_A, m2.clientMessageId);
    expect(ticket).not.toBeNull();
    expect(coordinator.isSending(SCOPE_A)).toBe(true);

    const staleM1 = makePayload(SCOPE_A, "유령 M1");
    releaseRead.resolve({ payload: staleM1, recoveryLost: false, clonedFromParent: false });
    await resumePromise;

    expect(onRestored).not.toHaveBeenCalled();
    expect(coordinator.getPending(SCOPE_A)).toBeNull();
    expect(coordinator.isSending(SCOPE_A)).toBe(true);
  });

  it("detaches onResume immediately on markUnavailable, detachOwner, dispose, and catches read() errors cleanly", async () => {
    const outbox = createControllableOutbox();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    coordinator.attachOwner(SCOPE_A);
    await coordinator.ensureHydrated(SCOPE_A);
    expect(outbox.unsubSpy).toHaveBeenCalledTimes(0);

    outbox.setReadHook(async () => {
      throw new OutboxUnavailableError("ownership_conflict");
    });
    await expect(coordinator.syncAfterResume(SCOPE_A)).resolves.toBeUndefined();

    expect(coordinator.isUnavailable(SCOPE_A)).toBe(true);
    expect(coordinator.getUnavailableReason(SCOPE_A)).toBe("ownership_conflict");
    expect(outbox.unsubSpy).toHaveBeenCalledTimes(1);

    const outboxB = createControllableOutbox();
    const coordinatorB = new RoomOutboxCoordinator({
      openOutbox: async () => outboxB.box,
    });
    coordinatorB.attachOwner(SCOPE_B);
    await coordinatorB.ensureHydrated(SCOPE_B);
    coordinatorB.detachOwner(SCOPE_B);
    expect(outboxB.unsubSpy).toHaveBeenCalledTimes(1);

    coordinatorB.attachOwner(SCOPE_B);
    coordinatorB.dispose();
    expect(outboxB.unsubSpy).toHaveBeenCalledTimes(2);
  });

  it("keeps rooms independent and never holds Room B local queue behind Room A network send", async () => {
    const outboxA = createControllableOutbox();
    const outboxB = createControllableOutbox();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async (scope) => (scope === SCOPE_A ? outboxA.box : outboxB.box),
    });
    await Promise.all([coordinator.ensureHydrated(SCOPE_A), coordinator.ensureHydrated(SCOPE_B)]);

    const msgA = makePayload(SCOPE_A, "방 A 네트워크 대기");
    const ticketA = coordinator.beginSend(SCOPE_A, msgA.clientMessageId);
    if (!ticketA) throw new Error("expected ticketA");
    await coordinator.persistBeforeSend(ticketA, msgA, false);

    const msgB = makePayload(SCOPE_B, "방 B 즉시 완료");
    const ticketB = coordinator.beginSend(SCOPE_B, msgB.clientMessageId);
    if (!ticketB) throw new Error("expected ticketB");
    await coordinator.persistBeforeSend(ticketB, msgB, false);
    await coordinator.completeSend(ticketB);

    expect(coordinator.isSending(SCOPE_A)).toBe(true);
    expect(coordinator.isSending(SCOPE_B)).toBe(false);
    expect(outboxB.stored.size).toBe(0);
    expect(outboxA.stored.size).toBe(1);
  });

  it("distinguishes §39 409 subtypes: unknown/reserved block re-POST while conflict/sender_changed clear pending", async () => {
    const outbox = createControllableOutbox();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    await coordinator.ensureHydrated(SCOPE_A);

    const msgUnknown = makePayload(SCOPE_A, "unknown 상태");
    const tUnknown = coordinator.beginSend(SCOPE_A, msgUnknown.clientMessageId);
    if (!tUnknown) throw new Error("expected tUnknown");
    await coordinator.persistBeforeSend(tUnknown, msgUnknown, false);
    await coordinator.failSend(tUnknown, msgUnknown, {
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown",
      error: "launch state unknown",
    });
    expect(coordinator.getPending(SCOPE_A)?.deliveryState).toBe("unknown");
    expect(coordinator.beginSend(SCOPE_A, msgUnknown.clientMessageId)).toBeNull();
    await coordinator.cancelPending(SCOPE_A, msgUnknown.clientMessageId);
    expect(outbox.stored.size).toBe(0);

    const msgReserved = makePayload(SCOPE_A, "reserved 상태");
    const tReserved = coordinator.beginSend(SCOPE_A, msgReserved.clientMessageId);
    if (!tReserved) throw new Error("expected tReserved");
    await coordinator.persistBeforeSend(tReserved, msgReserved, false);
    await coordinator.failSend(tReserved, msgReserved, {
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_reserved",
      launchState: "reserved",
      error: "launch reserved",
    });
    expect(coordinator.getPending(SCOPE_A)?.deliveryState).toBe("reserved");
    expect(coordinator.beginSend(SCOPE_A, msgReserved.clientMessageId)).toBeNull();
    await coordinator.cancelPending(SCOPE_A, msgReserved.clientMessageId);

    const msgConflict = makePayload(SCOPE_A, "본문 충돌");
    const tConflict = coordinator.beginSend(SCOPE_A, msgConflict.clientMessageId);
    if (!tConflict) throw new Error("expected tConflict");
    await coordinator.persistBeforeSend(tConflict, msgConflict, false);
    await coordinator.failSend(tConflict, msgConflict, {
      ok: false,
      statusCode: 409,
      code: "room_message_id_conflict",
      error: "conflict",
    });
    expect(coordinator.getPending(SCOPE_A)).toBeNull();
    expect(outbox.stored.size).toBe(0);

    const msgSenderChanged = makePayload(SCOPE_A, "발신자 변경");
    const tSender = coordinator.beginSend(SCOPE_A, msgSenderChanged.clientMessageId);
    if (!tSender) throw new Error("expected tSender");
    await coordinator.persistBeforeSend(tSender, msgSenderChanged, false);
    await coordinator.failSend(tSender, msgSenderChanged, {
      ok: false,
      statusCode: 409,
      code: "room_sender_changed",
      error: "sender changed",
    });
    expect(coordinator.getPending(SCOPE_A)).toBeNull();
    expect(outbox.stored.size).toBe(0);
  });

  it("resaves pending payload immediately on retry when IDB record was swept after 60s bfcache", async () => {
    const outbox = createControllableOutbox();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    await coordinator.ensureHydrated(SCOPE_A);

    const m1 = makePayload(SCOPE_A, "60초 bfcache 정리 뒤 즉시 재시도");
    const t1 = coordinator.beginSend(SCOPE_A, m1.clientMessageId);
    if (!t1) throw new Error("expected t1");
    await coordinator.persistBeforeSend(t1, m1, false);
    await coordinator.failSend(t1, m1, { ok: false, error: "offline" });
    expect(outbox.saveSpy).toHaveBeenCalledTimes(1);

    outbox.stored.clear();

    const tRetry = coordinator.beginSend(SCOPE_A, m1.clientMessageId);
    if (!tRetry) throw new Error("expected retry ticket");
    await coordinator.persistBeforeSend(tRetry, m1, true);

    expect(outbox.saveSpy).toHaveBeenCalledTimes(2);
    expect(outbox.saveSpy).toHaveBeenLastCalledWith(m1, "retryable");
    expect(outbox.stored.get(m1.clientMessageId)).toEqual(m1);
  });

  it("preserves §39.2 unknown and reserved deliveryState across reload hydration and blocks re-POST", async () => {
    const outbox = createControllableOutbox();
    const firstCoordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    await firstCoordinator.ensureHydrated(SCOPE_A);

    const msgUnknown = makePayload(SCOPE_A, "unknown 새로고침 유지");
    const tUnknown = firstCoordinator.beginSend(SCOPE_A, msgUnknown.clientMessageId);
    if (!tUnknown) throw new Error("expected tUnknown");
    await firstCoordinator.persistBeforeSend(tUnknown, msgUnknown, false);
    await firstCoordinator.failSend(tUnknown, msgUnknown, {
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown",
      error: "launch state unknown",
    });
    expect(outbox.saveSpy).toHaveBeenLastCalledWith(msgUnknown, "unknown");

    const reloadedCoordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    await reloadedCoordinator.ensureHydrated(SCOPE_A);
    expect(reloadedCoordinator.getPending(SCOPE_A)).toMatchObject({
      payload: msgUnknown,
      deliveryState: "unknown",
    });
    expect(reloadedCoordinator.beginSend(SCOPE_A, msgUnknown.clientMessageId)).toBeNull();
    await reloadedCoordinator.cancelPending(SCOPE_A, msgUnknown.clientMessageId);

    const msgReserved = makePayload(SCOPE_A, "reserved 새로고침 유지");
    const tReserved = reloadedCoordinator.beginSend(SCOPE_A, msgReserved.clientMessageId);
    if (!tReserved) throw new Error("expected tReserved");
    await reloadedCoordinator.persistBeforeSend(tReserved, msgReserved, false);
    await reloadedCoordinator.failSend(tReserved, msgReserved, {
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_reserved",
      launchState: "reserved",
      error: "launch reserved",
    });

    const thirdCoordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
    });
    await thirdCoordinator.ensureHydrated(SCOPE_A);
    expect(thirdCoordinator.getPending(SCOPE_A)).toMatchObject({
      payload: msgReserved,
      deliveryState: "reserved",
    });
    expect(thirdCoordinator.beginSend(SCOPE_A, msgReserved.clientMessageId)).toBeNull();
  });

  it("reconciles blocked delivery status via server lookup outcomes: accepted clears, not_executed, resumable, unknown, reserved and failure stay fail-closed", async () => {
    const outbox = createControllableOutbox();
    const onClearError = vi.fn();
    const coordinator = new RoomOutboxCoordinator({
      openOutbox: async () => outbox.box,
      onClearError,
    });
    await coordinator.ensureHydrated(SCOPE_A);

    const msg1 = makePayload(SCOPE_A, "accepted 수렴");
    const t1 = coordinator.beginSend(SCOPE_A, msg1.clientMessageId);
    if (!t1) throw new Error("expected t1");
    await coordinator.persistBeforeSend(t1, msg1, false);
    await coordinator.failSend(t1, msg1, {
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown",
      error: "launch state unknown",
    });
    expect(coordinator.beginSend(SCOPE_A, msg1.clientMessageId)).toBeNull();

    await coordinator.recheckBlockedDelivery(SCOPE_A, msg1.clientMessageId, async () => {
      throw new Error("network error");
    });
    expect(coordinator.getPending(SCOPE_A)?.deliveryState).toBe("unknown");
    expect(coordinator.beginSend(SCOPE_A, msg1.clientMessageId)).toBeNull();

    await coordinator.recheckBlockedDelivery(SCOPE_A, msg1.clientMessageId, async () => ({
      status: "reserved",
      statusMessage: "still reserved",
    }));
    expect(coordinator.getPending(SCOPE_A)).toMatchObject({
      deliveryState: "reserved",
      statusMessage: "still reserved",
    });
    expect(outbox.saveSpy).toHaveBeenLastCalledWith(msg1, "reserved");
    expect(coordinator.beginSend(SCOPE_A, msg1.clientMessageId)).toBeNull();

    await coordinator.recheckBlockedDelivery(SCOPE_A, msg1.clientMessageId, async () => ({
      status: "accepted",
    }));
    expect(coordinator.getPending(SCOPE_A)).toBeNull();
    expect(outbox.stored.size).toBe(0);
    expect(onClearError).toHaveBeenCalledWith(SCOPE_A);

    const msg2 = makePayload(SCOPE_A, "not_executed 전환");
    const t2 = coordinator.beginSend(SCOPE_A, msg2.clientMessageId);
    if (!t2) throw new Error("expected t2");
    await coordinator.persistBeforeSend(t2, msg2, false);
    await coordinator.failSend(t2, msg2, {
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown",
      error: "launch state unknown",
    });

    await coordinator.recheckBlockedDelivery(SCOPE_A, msg2.clientMessageId, async () => ({
      status: "not_executed",
    }));
    expect(coordinator.getPending(SCOPE_A)).toMatchObject({
      payload: msg2,
      deliveryState: "unknown",
    });
    expect(outbox.saveSpy).toHaveBeenLastCalledWith(msg2, "unknown");
    expect(coordinator.beginSend(SCOPE_A, msg2.clientMessageId)).toBeNull();
    const offer = await coordinator.recheckBlockedDelivery(
      SCOPE_A,
      msg2.clientMessageId,
      async () => ({
        status: "resumable",
        resumeToken: "once",
      }),
    );
    expect(offer?.status).toBe("resumable");
    expect(coordinator.getPending(SCOPE_A)).not.toHaveProperty("resumeToken");
    expect(coordinator.beginSend(SCOPE_A, msg2.clientMessageId)).toBeNull();
    expect(outbox.stored.get(msg2.clientMessageId)).toEqual(msg2);
    await coordinator.cancelPending(SCOPE_A, msg2.clientMessageId);

    const msg3 = makePayload(SCOPE_A, "조회 중 취소 무효화");
    const t3 = coordinator.beginSend(SCOPE_A, msg3.clientMessageId);
    if (!t3) throw new Error("expected t3");
    await coordinator.persistBeforeSend(t3, msg3, false);
    await coordinator.failSend(t3, msg3, {
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_reserved",
      launchState: "reserved",
      error: "launch reserved",
    });
    const lookupStarted = Promise.withResolvers<void>();
    const releaseLookup = Promise.withResolvers<{ readonly status: "not_executed" }>();
    const recheckPromise = coordinator.recheckBlockedDelivery(
      SCOPE_A,
      msg3.clientMessageId,
      async () => {
        lookupStarted.resolve();
        return releaseLookup.promise;
      },
    );
    await lookupStarted.promise;
    await coordinator.cancelPending(SCOPE_A, msg3.clientMessageId);
    releaseLookup.resolve({ status: "not_executed" });
    expect(await recheckPromise).toBeNull();
    expect(coordinator.getPending(SCOPE_A)).toBeNull();
    expect(outbox.stored.size).toBe(0);
  });
});
