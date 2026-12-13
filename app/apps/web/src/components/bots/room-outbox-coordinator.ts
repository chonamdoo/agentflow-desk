import type { ComposerAttachment } from "@/stores/composer";
import type { PostBotRoomMessagePayload, PostBotRoomMessageResult } from "./bots-api";
import {
  OutboxUnavailableError,
  type OutboxUnavailableReason,
  openRoomOutbox,
  type RoomOutbox,
  type RoomOutboxDeliveryState,
  restoredAttachments,
} from "./room-outbox";

export type RoomRetryDeliveryState = RoomOutboxDeliveryState;

export type RoomDeliveryLookupOutcome =
  | { readonly status: "accepted" }
  | { readonly status: "not_executed" }
  | { readonly status: "unknown"; readonly statusMessage?: string }
  | { readonly status: "reserved"; readonly statusMessage?: string }
  | { readonly status: "lookup_failed"; readonly statusMessage?: string };

export interface PendingRoomRetry {
  readonly payload: PostBotRoomMessagePayload;
  readonly deliveryState: RoomRetryDeliveryState;
  readonly statusMessage?: string;
}

export interface RoomOutboxOwnerSnapshot {
  readonly ownerKey: string;
  readonly phase: "hydrating" | "ready" | "unavailable";
  readonly unavailableReason: OutboxUnavailableReason | null;
  readonly generation: number;
  readonly sendingRequestId: string | null;
  readonly pending: PendingRoomRetry | null;
  readonly recoveryNotice: string | null;
}

export interface RoomSendTicket {
  readonly ownerKey: string;
  readonly requestId: string;
  readonly generation: number;
}

export interface RoomOutboxCoordinatorHooks {
  readonly openOutbox?: (scope: string) => Promise<RoomOutbox>;
  readonly onStateChange?: () => void;
  readonly onRestored?: (
    ownerKey: string,
    payload: PostBotRoomMessagePayload,
    attachments: ComposerAttachment[],
  ) => void;
  readonly onClearError?: (ownerKey: string) => void;
  readonly onToastError?: (message: string) => void;
}

interface OwnerSlot {
  readonly ownerKey: string;
  phase: "hydrating" | "ready" | "unavailable";
  unavailableReason: OutboxUnavailableReason | null;
  generation: number;
  sendingRequestId: string | null;
  pending: PendingRoomRetry | null;
  recoveryNotice: string | null;
  box: RoomOutbox | null;
  unsubscribeResume: (() => void) | null;
  hydrated: boolean;
  hydrating: boolean;
  localQueue: Promise<void>;
}

const RECOVERY_LOST_NOTICE =
  "이전 전송 키가 유실되어 미확인 요청을 복원하지 못했어요. 중복 전송을 피하려면 대화 내역을 먼저 확인하세요.";

function toUnavailableReason(error: unknown): OutboxUnavailableReason {
  return error instanceof OutboxUnavailableError ? error.reason : "session_storage_unavailable";
}

function classifySendFailure(
  failure: Extract<PostBotRoomMessageResult, { readonly ok: false }>,
): "retryable" | "unknown" | "reserved" | "terminal" {
  if (
    failure.statusCode === 409 &&
    (failure.code === "room_queue_launch_uncertain" || failure.launchState === "unknown")
  ) {
    return "unknown";
  }
  if (
    failure.statusCode === 409 &&
    (failure.code === "room_queue_launch_reserved" || failure.launchState === "reserved")
  ) {
    return "reserved";
  }
  if (failure.statusCode === undefined || failure.statusCode >= 500 || failure.statusCode === 408) {
    return "retryable";
  }
  return "terminal";
}

export class RoomOutboxCoordinator {
  private readonly slots = new Map<string, OwnerSlot>();
  private readonly attachedOwners = new Set<string>();
  private attachmentTracked = false;
  private readonly openOutboxFn: (scope: string) => Promise<RoomOutbox>;
  private hooks: RoomOutboxCoordinatorHooks;
  private disposed = false;

  constructor(hooks: RoomOutboxCoordinatorHooks = {}) {
    this.hooks = hooks;
    this.openOutboxFn = hooks.openOutbox ?? openRoomOutbox;
  }

  updateHooks(hooks: RoomOutboxCoordinatorHooks): void {
    this.hooks = hooks;
  }

  private getOrCreateSlot(ownerKey: string): OwnerSlot {
    const existing = this.slots.get(ownerKey);
    if (existing) return existing;
    const slot: OwnerSlot = {
      ownerKey,
      phase: "hydrating",
      unavailableReason: null,
      generation: 0,
      sendingRequestId: null,
      pending: null,
      recoveryNotice: null,
      box: null,
      unsubscribeResume: null,
      hydrated: false,
      hydrating: false,
      localQueue: Promise.resolve(),
    };
    this.slots.set(ownerKey, slot);
    return slot;
  }

  private notify(): void {
    if (!this.disposed) {
      this.hooks.onStateChange?.();
    }
  }

  private detachResume(slot: OwnerSlot): void {
    if (slot.unsubscribeResume) {
      try {
        slot.unsubscribeResume();
      } catch (detachError) {
        console.debug("room-outbox resume unsubscribe skipped", detachError);
      }
      slot.unsubscribeResume = null;
    }
  }

  private enqueueLocal(slot: OwnerSlot, task: () => Promise<void>): Promise<void> {
    const next = slot.localQueue.then(task, task);
    slot.localQueue = next.catch((queueError) => {
      console.debug("room-outbox local queue isolated error", queueError);
    });
    return next;
  }

  private markSlotUnavailable(
    slot: OwnerSlot,
    reason: OutboxUnavailableReason,
    toastMessage?: string,
  ): void {
    this.detachResume(slot);
    slot.box = null;
    slot.phase = "unavailable";
    slot.unavailableReason = reason;
    slot.hydrated = true;
    slot.hydrating = false;
    slot.generation += 1;
    if (toastMessage && !this.disposed) {
      this.hooks.onToastError?.(toastMessage);
    }
    this.notify();
  }

  getSnapshot(ownerKey: string): RoomOutboxOwnerSnapshot | null {
    const slot = this.slots.get(ownerKey);
    if (!slot) return null;
    return {
      ownerKey: slot.ownerKey,
      phase: slot.phase,
      unavailableReason: slot.unavailableReason,
      generation: slot.generation,
      sendingRequestId: slot.sendingRequestId,
      pending: slot.pending,
      recoveryNotice: slot.recoveryNotice,
    };
  }

  isRestoring(
    ownerKey: string | undefined,
    hasRefreshRoom: boolean,
    hasCustomSend: boolean,
  ): boolean {
    if (!ownerKey) return hasRefreshRoom && !hasCustomSend;
    const slot = this.slots.get(ownerKey);
    return !slot?.hydrated;
  }

  isUnavailable(ownerKey: string | undefined): boolean {
    if (!ownerKey) return false;
    const slot = this.slots.get(ownerKey);
    return slot?.phase === "unavailable";
  }

  getUnavailableReason(ownerKey: string | undefined): OutboxUnavailableReason | null {
    if (!ownerKey) return null;
    return this.slots.get(ownerKey)?.unavailableReason ?? null;
  }

  getPending(ownerKey: string): PendingRoomRetry | null {
    return this.slots.get(ownerKey)?.pending ?? null;
  }

  attachOwner(ownerKey: string): void {
    if (this.disposed) return;
    this.attachmentTracked = true;
    this.attachedOwners.add(ownerKey);
    const slot = this.slots.get(ownerKey);
    if (slot && slot.phase === "ready" && slot.box?.onResume && !slot.unsubscribeResume) {
      slot.unsubscribeResume = slot.box.onResume(() => {
        void this.syncAfterResume(ownerKey);
      });
    }
  }

  detachOwner(ownerKey: string): void {
    this.attachedOwners.delete(ownerKey);
    const slot = this.slots.get(ownerKey);
    if (slot) {
      this.detachResume(slot);
    }
  }

  isSending(ownerKey: string): boolean {
    const slot = this.slots.get(ownerKey);
    return Boolean(slot && slot.sendingRequestId !== null);
  }

  getRecoveryNotice(ownerKey: string | undefined): string | null {
    if (!ownerKey) return null;
    return this.slots.get(ownerKey)?.recoveryNotice ?? null;
  }

  dismissRecoveryNotice(ownerKey: string): void {
    const slot = this.slots.get(ownerKey);
    if (!slot || slot.recoveryNotice === null) return;
    slot.recoveryNotice = null;
    this.notify();
  }

  ensureHydrated(ownerKey: string): Promise<void> {
    if (this.disposed) return Promise.resolve();
    const slot = this.getOrCreateSlot(ownerKey);
    if (slot.hydrated || slot.hydrating) return slot.localQueue;
    slot.hydrating = true;
    const capturedGeneration = slot.generation;
    return this.enqueueLocal(slot, async () => {
      if (this.disposed) {
        slot.hydrating = false;
        return;
      }
      if (slot.hydrated) {
        slot.hydrating = false;
        return;
      }
      try {
        const box = await this.openOutboxFn(ownerKey);
        if (this.disposed) {
          slot.hydrating = false;
          return;
        }
        const result = await box.read();
        if (this.disposed) {
          slot.hydrating = false;
          return;
        }
        this.detachResume(slot);
        slot.box = box;
        slot.phase = "ready";
        slot.unavailableReason = null;
        slot.hydrated = true;
        slot.hydrating = false;
        if (box.onResume && (!this.attachmentTracked || this.attachedOwners.has(ownerKey))) {
          slot.unsubscribeResume = box.onResume(() => {
            void this.syncAfterResume(ownerKey);
          });
        }
        if (
          slot.generation === capturedGeneration &&
          slot.sendingRequestId === null &&
          slot.pending === null
        ) {
          if (result.payload) {
            const attachments = restoredAttachments(result.payload);
            slot.pending = {
              payload: result.payload,
              deliveryState: result.deliveryState ?? "retryable",
            };
            this.hooks.onRestored?.(ownerKey, result.payload, attachments);
          } else if (result.recoveryLost) {
            slot.recoveryNotice = RECOVERY_LOST_NOTICE;
          }
        }
        this.notify();
      } catch (error) {
        if (this.disposed) {
          slot.hydrating = false;
          return;
        }
        this.markSlotUnavailable(slot, toUnavailableReason(error));
      }
    });
  }

  syncAfterResume(ownerKey: string): Promise<void> {
    if (this.disposed) return Promise.resolve();
    const slot = this.slots.get(ownerKey);
    if (slot?.phase !== "ready" || !slot.box || slot.sendingRequestId !== null) {
      return Promise.resolve();
    }
    const capturedBox = slot.box;
    const capturedGeneration = slot.generation;
    const capturedPending = slot.pending;
    const capturedRequestId = capturedPending?.payload.clientMessageId ?? null;

    return this.enqueueLocal(slot, async () => {
      if (
        this.disposed ||
        slot.phase !== "ready" ||
        slot.box !== capturedBox ||
        slot.generation !== capturedGeneration ||
        slot.sendingRequestId !== null
      ) {
        return;
      }

      if (capturedPending && capturedRequestId) {
        try {
          const status = await capturedBox.preSendCheck(capturedRequestId);
          if (
            this.disposed ||
            slot.box !== capturedBox ||
            slot.generation !== capturedGeneration ||
            slot.sendingRequestId !== null ||
            slot.pending?.payload.clientMessageId !== capturedRequestId
          ) {
            return;
          }
          if (!status.ok) {
            this.markSlotUnavailable(slot, status.reason ?? "ownership_conflict");
            return;
          }
          let needsResave = status.keyLost;
          if (!needsResave) {
            const readCheck = await capturedBox.read();
            if (
              this.disposed ||
              slot.box !== capturedBox ||
              slot.generation !== capturedGeneration ||
              slot.sendingRequestId !== null ||
              slot.pending?.payload.clientMessageId !== capturedRequestId
            ) {
              return;
            }
            needsResave =
              !readCheck.payload || readCheck.payload.clientMessageId !== capturedRequestId;
          }
          if (needsResave) {
            if (
              this.disposed ||
              slot.box !== capturedBox ||
              slot.generation !== capturedGeneration ||
              slot.sendingRequestId !== null ||
              slot.pending?.payload.clientMessageId !== capturedRequestId
            ) {
              return;
            }
            await capturedBox.save(capturedPending.payload, capturedPending.deliveryState);
            if (
              this.disposed ||
              slot.box !== capturedBox ||
              slot.generation !== capturedGeneration ||
              slot.pending?.payload.clientMessageId !== capturedRequestId
            ) {
              await capturedBox.clear(capturedRequestId).catch((cleanupError) => {
                console.debug("room-outbox stale resume save cleanup failed", cleanupError);
              });
            }
          }
        } catch (error) {
          if (this.disposed || slot.box !== capturedBox) return;
          this.markSlotUnavailable(slot, toUnavailableReason(error));
        }
        return;
      }

      try {
        const refreshed = await capturedBox.read();
        if (
          this.disposed ||
          slot.box !== capturedBox ||
          slot.generation !== capturedGeneration ||
          slot.sendingRequestId !== null ||
          slot.pending !== null
        ) {
          return;
        }
        if (refreshed.payload) {
          const attachments = restoredAttachments(refreshed.payload);
          slot.pending = {
            payload: refreshed.payload,
            deliveryState: refreshed.deliveryState ?? "retryable",
          };
          this.hooks.onRestored?.(ownerKey, refreshed.payload, attachments);
          this.notify();
        } else if (refreshed.recoveryLost) {
          slot.recoveryNotice = RECOVERY_LOST_NOTICE;
          this.notify();
        }
      } catch (error) {
        if (this.disposed || slot.box !== capturedBox) return;
        this.markSlotUnavailable(slot, toUnavailableReason(error));
      }
    });
  }

  beginSend(ownerKey: string, requestId: string): RoomSendTicket | null {
    if (this.disposed) return null;
    const slot = this.getOrCreateSlot(ownerKey);
    if (slot.sendingRequestId !== null) return null;
    if (slot.pending && slot.pending.deliveryState !== "retryable") return null;
    slot.generation += 1;
    slot.sendingRequestId = requestId;
    slot.recoveryNotice = null;
    const ticket: RoomSendTicket = {
      ownerKey,
      requestId,
      generation: slot.generation,
    };
    this.notify();
    return ticket;
  }

  persistBeforeSend(
    ticket: RoomSendTicket,
    payload: PostBotRoomMessagePayload,
    isRetry: boolean,
  ): Promise<void> {
    const slot = this.slots.get(ticket.ownerKey);
    if (slot?.phase !== "ready" || !slot.box) return Promise.resolve();
    const capturedBox = slot.box;

    return this.enqueueLocal(slot, async () => {
      if (
        this.disposed ||
        slot.phase !== "ready" ||
        slot.box !== capturedBox ||
        slot.generation !== ticket.generation ||
        slot.sendingRequestId !== ticket.requestId
      ) {
        return;
      }
      if (!isRetry) {
        try {
          await capturedBox.save(payload);
          if (
            this.disposed ||
            slot.box !== capturedBox ||
            slot.generation !== ticket.generation ||
            slot.sendingRequestId !== ticket.requestId
          ) {
            await capturedBox.clear(payload.clientMessageId).catch((cleanupError) => {
              console.debug("room-outbox invalidated send save cleanup failed", cleanupError);
            });
          }
        } catch (error) {
          if (this.disposed || slot.box !== capturedBox) return;
          this.markSlotUnavailable(
            slot,
            toUnavailableReason(error),
            "요청을 저장하지 못했어요. 결과를 확인할 때까지 이 화면을 유지하세요.",
          );
        }
        return;
      }

      try {
        const status = await capturedBox.preSendCheck(payload.clientMessageId);
        if (
          this.disposed ||
          slot.box !== capturedBox ||
          slot.generation !== ticket.generation ||
          slot.sendingRequestId !== ticket.requestId
        ) {
          return;
        }
        if (!status.ok) {
          this.markSlotUnavailable(
            slot,
            status.reason ?? "ownership_conflict",
            "저장소를 사용할 수 없어요. 결과를 확인할 때까지 이 화면을 유지하세요.",
          );
          return;
        }
        let needsResave = status.keyLost;
        if (!needsResave) {
          const readCheck = await capturedBox.read();
          if (
            this.disposed ||
            slot.box !== capturedBox ||
            slot.generation !== ticket.generation ||
            slot.sendingRequestId !== ticket.requestId
          ) {
            return;
          }
          needsResave =
            !readCheck.payload || readCheck.payload.clientMessageId !== payload.clientMessageId;
        }
        if (needsResave) {
          await capturedBox.save(payload, "retryable");
          if (
            this.disposed ||
            slot.box !== capturedBox ||
            slot.generation !== ticket.generation ||
            slot.sendingRequestId !== ticket.requestId
          ) {
            await capturedBox.clear(payload.clientMessageId).catch((cleanupError) => {
              console.debug("room-outbox invalidated retry save cleanup failed", cleanupError);
            });
          }
        }
      } catch (error) {
        if (this.disposed || slot.box !== capturedBox) return;
        this.markSlotUnavailable(
          slot,
          toUnavailableReason(error),
          "요청을 저장하지 못했어요. 결과를 확인할 때까지 이 화면을 유지하세요.",
        );
      }
    });
  }

  completeSend(ticket: RoomSendTicket): Promise<void> {
    const slot = this.slots.get(ticket.ownerKey);
    if (!slot) return Promise.resolve();
    const box = slot.box;
    slot.generation += 1;
    if (slot.sendingRequestId === ticket.requestId) {
      slot.sendingRequestId = null;
    }
    if (slot.pending?.payload.clientMessageId === ticket.requestId) {
      slot.pending = null;
    }
    this.hooks.onClearError?.(ticket.ownerKey);
    this.notify();
    if (!box) return Promise.resolve();
    return this.enqueueLocal(slot, async () => {
      try {
        await box.clear(ticket.requestId);
      } catch {
        if (!this.disposed) {
          this.hooks.onToastError?.(
            "전송 기록을 지우지 못했어요. 새로고침하면 이전 요청이 다시 표시될 수 있어요.",
          );
        }
      }
    });
  }

  failSend(
    ticket: RoomSendTicket,
    payload: PostBotRoomMessagePayload,
    failure: Extract<PostBotRoomMessageResult, { readonly ok: false }>,
  ): Promise<void> {
    const slot = this.slots.get(ticket.ownerKey);
    if (!slot) return Promise.resolve();
    if (slot.sendingRequestId === ticket.requestId) {
      slot.sendingRequestId = null;
    }
    slot.generation += 1;
    const outcome = classifySendFailure(failure);
    if (outcome === "retryable") {
      slot.pending = { payload, deliveryState: "retryable" };
      this.notify();
      return Promise.resolve();
    }
    if (outcome === "unknown" || outcome === "reserved") {
      slot.pending = {
        payload,
        deliveryState: outcome,
        statusMessage: failure.error,
      };
      const capturedBox = slot.box;
      const failGeneration = slot.generation;
      this.notify();
      if (!capturedBox || slot.phase !== "ready") return Promise.resolve();
      return this.enqueueLocal(slot, async () => {
        if (
          this.disposed ||
          slot.box !== capturedBox ||
          slot.phase !== "ready" ||
          slot.generation !== failGeneration ||
          slot.pending?.payload.clientMessageId !== payload.clientMessageId
        ) {
          return;
        }
        try {
          await capturedBox.save(payload, outcome);
          if (
            this.disposed ||
            slot.box !== capturedBox ||
            slot.generation !== failGeneration ||
            slot.pending?.payload.clientMessageId !== payload.clientMessageId
          ) {
            await capturedBox.clear(payload.clientMessageId).catch((cleanupError) => {
              console.debug(
                "room-outbox invalidated launch-state save cleanup failed",
                cleanupError,
              );
            });
          }
        } catch (error) {
          if (this.disposed || slot.box !== capturedBox) return;
          this.markSlotUnavailable(slot, toUnavailableReason(error));
        }
      });
    }
    if (slot.pending?.payload.clientMessageId === payload.clientMessageId) {
      slot.pending = null;
    }
    const box = slot.box;
    this.notify();
    if (!box) return Promise.resolve();
    return this.enqueueLocal(slot, async () => {
      try {
        await box.clear(payload.clientMessageId);
      } catch {
        if (!this.disposed) {
          this.hooks.onToastError?.(
            "전송 기록을 지우지 못했어요. 새로고침하면 이전 요청이 다시 표시될 수 있어요.",
          );
        }
      }
    });
  }

  abortSendAttempt(ticket: RoomSendTicket): void {
    const slot = this.slots.get(ticket.ownerKey);
    if (!slot) return;
    if (slot.sendingRequestId === ticket.requestId) {
      slot.sendingRequestId = null;
      slot.generation += 1;
      this.notify();
    }
  }

  cancelPending(ownerKey: string, requestId: string): Promise<void> {
    const slot = this.slots.get(ownerKey);
    if (!slot) return Promise.resolve();
    if (slot.sendingRequestId !== null) return Promise.resolve();
    const box = slot.box;
    slot.generation += 1;
    if (slot.pending?.payload.clientMessageId === requestId) {
      slot.pending = null;
    }
    this.hooks.onClearError?.(ownerKey);
    this.notify();
    if (!box) return Promise.resolve();
    return this.enqueueLocal(slot, async () => {
      try {
        await box.clear(requestId);
      } catch {
        if (!this.disposed) {
          this.hooks.onToastError?.(
            "전송 기록을 지우지 못했어요. 새로고침하면 이전 요청이 다시 표시될 수 있어요.",
          );
        }
      }
    });
  }

  reconcileDeliveryStatus(
    ownerKey: string,
    requestId: string,
    outcome: RoomDeliveryLookupOutcome,
  ): Promise<void> {
    const slot = this.slots.get(ownerKey);
    if (!slot || slot.sendingRequestId !== null) return Promise.resolve();
    const pending = slot.pending;
    if (!pending || pending.payload.clientMessageId !== requestId) return Promise.resolve();
    if (pending.deliveryState !== "unknown" && pending.deliveryState !== "reserved") {
      return Promise.resolve();
    }

    if (outcome.status === "accepted") {
      const box = slot.box;
      slot.generation += 1;
      slot.pending = null;
      this.hooks.onClearError?.(ownerKey);
      this.notify();
      if (!box) return Promise.resolve();
      return this.enqueueLocal(slot, async () => {
        try {
          await box.clear(requestId);
        } catch {
          if (!this.disposed) {
            this.hooks.onToastError?.(
              "전송 기록을 지우지 못했어요. 새로고침하면 이전 요청이 다시 표시될 수 있어요.",
            );
          }
        }
      });
    }

    if (outcome.status === "not_executed") {
      slot.generation += 1;
      slot.pending = { payload: pending.payload, deliveryState: "retryable" };
      this.hooks.onClearError?.(ownerKey);
      const capturedBox = slot.box;
      const reconcileGeneration = slot.generation;
      this.notify();
      if (!capturedBox || slot.phase !== "ready") return Promise.resolve();
      return this.enqueueLocal(slot, async () => {
        if (
          this.disposed ||
          slot.box !== capturedBox ||
          slot.phase !== "ready" ||
          slot.generation !== reconcileGeneration ||
          slot.pending?.payload.clientMessageId !== requestId
        ) {
          return;
        }
        try {
          await capturedBox.save(pending.payload, "retryable");
          if (
            this.disposed ||
            slot.box !== capturedBox ||
            slot.generation !== reconcileGeneration ||
            slot.pending?.payload.clientMessageId !== requestId
          ) {
            await capturedBox.clear(requestId).catch((cleanupError) => {
              console.debug("room-outbox invalidated reconcile save cleanup failed", cleanupError);
            });
          }
        } catch (error) {
          if (this.disposed || slot.box !== capturedBox) return;
          this.markSlotUnavailable(slot, toUnavailableReason(error));
        }
      });
    }

    if (outcome.status === "unknown" || outcome.status === "reserved") {
      const nextState = outcome.status;
      const stateChanged = pending.deliveryState !== nextState;
      slot.pending = {
        payload: pending.payload,
        deliveryState: nextState,
        statusMessage: outcome.statusMessage ?? pending.statusMessage,
      };
      if (!stateChanged) {
        this.notify();
        return Promise.resolve();
      }
      slot.generation += 1;
      const capturedBox = slot.box;
      const reconcileGeneration = slot.generation;
      this.notify();
      if (!capturedBox || slot.phase !== "ready") return Promise.resolve();
      return this.enqueueLocal(slot, async () => {
        if (
          this.disposed ||
          slot.box !== capturedBox ||
          slot.phase !== "ready" ||
          slot.generation !== reconcileGeneration ||
          slot.pending?.payload.clientMessageId !== requestId
        ) {
          return;
        }
        try {
          await capturedBox.save(pending.payload, nextState);
          if (
            this.disposed ||
            slot.box !== capturedBox ||
            slot.generation !== reconcileGeneration ||
            slot.pending?.payload.clientMessageId !== requestId
          ) {
            await capturedBox.clear(requestId).catch((cleanupError) => {
              console.debug(
                "room-outbox invalidated blocked-state save cleanup failed",
                cleanupError,
              );
            });
          }
        } catch (error) {
          if (this.disposed || slot.box !== capturedBox) return;
          this.markSlotUnavailable(slot, toUnavailableReason(error));
        }
      });
    }

    slot.pending = {
      payload: pending.payload,
      deliveryState: pending.deliveryState,
      statusMessage: outcome.statusMessage ?? pending.statusMessage,
    };
    this.notify();
    return Promise.resolve();
  }

  async recheckBlockedDelivery(
    ownerKey: string,
    requestId: string,
    lookup: (requestId: string) => Promise<RoomDeliveryLookupOutcome>,
  ): Promise<RoomDeliveryLookupOutcome | null> {
    const slot = this.slots.get(ownerKey);
    if (!slot || slot.sendingRequestId !== null) return null;
    const pending = slot.pending;
    if (
      !pending ||
      pending.payload.clientMessageId !== requestId ||
      (pending.deliveryState !== "unknown" && pending.deliveryState !== "reserved")
    ) {
      return null;
    }
    const startGeneration = slot.generation;
    let outcome: RoomDeliveryLookupOutcome;
    try {
      outcome = await lookup(requestId);
    } catch (lookupError) {
      console.debug("room-outbox delivery status lookup failed closed", lookupError);
      outcome = { status: "lookup_failed" };
    }
    if (
      this.disposed ||
      slot.generation !== startGeneration ||
      slot.pending?.payload.clientMessageId !== requestId
    ) {
      return null;
    }
    await this.reconcileDeliveryStatus(ownerKey, requestId, outcome);
    return outcome;
  }

  markUnavailable(ownerKey: string, reason: OutboxUnavailableReason = "ownership_conflict"): void {
    const slot = this.getOrCreateSlot(ownerKey);
    this.markSlotUnavailable(slot, reason);
  }

  dispose(): void {
    this.disposed = true;
    for (const slot of this.slots.values()) {
      slot.generation += 1;
      this.detachResume(slot);
      slot.box = null;
    }
  }
}
