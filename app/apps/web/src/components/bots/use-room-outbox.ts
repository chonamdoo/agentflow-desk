import { useCallback, useRef, useState } from "react";
import { toast } from "sonner";
import type { ComposerAttachment } from "@/stores/composer";
import type { PostBotRoomMessagePayload, PostBotRoomMessageResult } from "./bots-api";
import type { OutboxUnavailableReason } from "./room-outbox";
import {
  type PendingRoomRetry,
  type RoomDeliveryLookupOutcome,
  RoomOutboxCoordinator,
  type RoomSendTicket,
} from "./room-outbox-coordinator";

export interface UseRoomOutboxOptions {
  readonly activeRoomScope: string | undefined;
  readonly hasCustomSend: boolean;
  readonly hasRefreshRoom: boolean;
  readonly onRestored: (
    scope: string,
    payload: PostBotRoomMessagePayload,
    attachments: ComposerAttachment[],
  ) => void;
  readonly onClearError: (draftKey: string) => void;
}

export interface RoomOutboxController {
  readonly composerFormRef: (form: HTMLFormElement | null) => (() => void) | undefined;
  readonly restoring: boolean;
  readonly outboxUnavailable: boolean;
  readonly unavailableReason: OutboxUnavailableReason | null;
  readonly recoveryNotice: string | null;
  readonly getPending: (draftKey: string) => PendingRoomRetry | null;
  readonly hasPending: (draftKey: string) => boolean;
  readonly isSendingSync: (draftKey: string) => boolean;
  readonly beginSend: (draftKey: string, requestId: string) => RoomSendTicket | null;
  readonly persistBeforeSend: (
    ticket: RoomSendTicket,
    payload: PostBotRoomMessagePayload,
    isRetry: boolean,
  ) => Promise<void>;
  readonly completeSend: (ticket: RoomSendTicket) => void;
  readonly failSend: (
    ticket: RoomSendTicket,
    payload: PostBotRoomMessagePayload,
    failure: Extract<PostBotRoomMessageResult, { readonly ok: false }>,
  ) => void;
  readonly abortSendAttempt: (ticket: RoomSendTicket) => void;
  readonly cancelPending: (draftKey: string, clientMessageId: string) => void;
  readonly reconcileDeliveryStatus: (
    draftKey: string,
    clientMessageId: string,
    outcome: RoomDeliveryLookupOutcome,
  ) => Promise<void>;
  readonly recheckBlockedDelivery: (
    draftKey: string,
    clientMessageId: string,
    lookup: (requestId: string) => Promise<RoomDeliveryLookupOutcome | null>,
  ) => Promise<RoomDeliveryLookupOutcome | null>;
  readonly dismissRecoveryNotice: (draftKey: string) => void;
}

export function useRoomOutbox({
  activeRoomScope,
  hasCustomSend,
  hasRefreshRoom,
  onRestored,
  onClearError,
}: UseRoomOutboxOptions): RoomOutboxController {
  const [, setRevision] = useState(0);
  const bumpRevision = useCallback(() => {
    setRevision((prev) => prev + 1);
  }, []);

  const coordinatorRef = useRef<RoomOutboxCoordinator | null>(null);
  if (!coordinatorRef.current) {
    coordinatorRef.current = new RoomOutboxCoordinator({
      onStateChange: bumpRevision,
      onRestored,
      onClearError,
      onToastError: (message) => {
        toast.error(message);
      },
    });
  }
  const coordinator = coordinatorRef.current;
  coordinator.updateHooks({
    onStateChange: bumpRevision,
    onRestored,
    onClearError,
    onToastError: (message) => {
      toast.error(message);
    },
  });

  const composerFormRef = useCallback(
    (form: HTMLFormElement | null) => {
      if (!form || !activeRoomScope) return;
      const scope = activeRoomScope;
      coordinator.attachOwner(scope);
      void coordinator.ensureHydrated(scope);
      return () => {
        coordinator.detachOwner(scope);
      };
    },
    [activeRoomScope, coordinator],
  );

  return {
    composerFormRef,
    restoring: coordinator.isRestoring(activeRoomScope, hasRefreshRoom, hasCustomSend),
    outboxUnavailable: coordinator.isUnavailable(activeRoomScope),
    unavailableReason: coordinator.getUnavailableReason(activeRoomScope),
    recoveryNotice: coordinator.getRecoveryNotice(activeRoomScope),
    getPending: (draftKey: string) => coordinator.getPending(draftKey),
    hasPending: (draftKey: string) => coordinator.getPending(draftKey) !== null,
    isSendingSync: (draftKey: string) => coordinator.isSending(draftKey),
    beginSend: (draftKey: string, requestId: string) => coordinator.beginSend(draftKey, requestId),
    persistBeforeSend: (
      ticket: RoomSendTicket,
      payload: PostBotRoomMessagePayload,
      isRetry: boolean,
    ) => coordinator.persistBeforeSend(ticket, payload, isRetry),
    completeSend: (ticket: RoomSendTicket) => {
      void coordinator.completeSend(ticket);
    },
    failSend: (
      ticket: RoomSendTicket,
      payload: PostBotRoomMessagePayload,
      failure: Extract<PostBotRoomMessageResult, { readonly ok: false }>,
    ) => {
      void coordinator.failSend(ticket, payload, failure);
    },
    abortSendAttempt: (ticket: RoomSendTicket) => {
      coordinator.abortSendAttempt(ticket);
    },
    cancelPending: (draftKey: string, clientMessageId: string) => {
      void coordinator.cancelPending(draftKey, clientMessageId);
    },
    reconcileDeliveryStatus: (
      draftKey: string,
      clientMessageId: string,
      outcome: RoomDeliveryLookupOutcome,
    ) => coordinator.reconcileDeliveryStatus(draftKey, clientMessageId, outcome),
    recheckBlockedDelivery: (
      draftKey: string,
      clientMessageId: string,
      lookup: (requestId: string) => Promise<RoomDeliveryLookupOutcome | null>,
    ) => coordinator.recheckBlockedDelivery(draftKey, clientMessageId, lookup),
    dismissRecoveryNotice: (draftKey: string) => {
      coordinator.dismissRecoveryNotice(draftKey);
    },
  };
}
