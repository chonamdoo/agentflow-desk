import { useCallback, useRef, useState } from "react";
import { toast } from "sonner";
import type { ComposerAttachment } from "@/stores/composer";
import type { PostBotRoomMessagePayload } from "./bots-api";
import {
  openRoomOutbox,
  type RoomOutbox,
  type RoomOutboxReadResult,
  restoredAttachments,
} from "./room-outbox";

type HydrateOutcome =
  | { readonly ok: true; readonly box: RoomOutbox; readonly result: RoomOutboxReadResult }
  | { readonly ok: false };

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
  readonly recoveryNotice: string | null;
  readonly getRetry: (draftKey: string) => PostBotRoomMessagePayload | undefined;
  readonly getRetrySync: (draftKey: string) => PostBotRoomMessagePayload | undefined;
  readonly hasRetry: (draftKey: string) => boolean;
  readonly isSendingSync: (draftKey: string) => boolean;
  readonly beginSend: (draftKey: string) => void;
  readonly endSend: (draftKey: string) => void;
  readonly persistBeforeSend: (
    draftKey: string,
    payload: PostBotRoomMessagePayload,
    isRetry: boolean,
  ) => Promise<void>;
  readonly markRetryPending: (draftKey: string, payload: PostBotRoomMessagePayload) => void;
  readonly clearRoomRetry: (draftKey: string, clientMessageId: string) => void;
  readonly dismissRecoveryNotice: (draftKey: string) => void;
}

export function useRoomOutbox({
  activeRoomScope,
  hasCustomSend,
  hasRefreshRoom,
  onRestored,
  onClearError,
}: UseRoomOutboxOptions): RoomOutboxController {
  const sendingRoomsRef = useRef(new Set<string>());
  const roomRetriesRef = useRef(new Map<string, PostBotRoomMessagePayload>());
  const [roomRetries, setRoomRetries] = useState<ReadonlyMap<string, PostBotRoomMessagePayload>>(
    () => new Map(),
  );
  const outboxesRef = useRef(new Map<string, RoomOutbox | null>());
  const hydratingRef = useRef(new Map<string, Promise<HydrateOutcome>>());
  const [outboxes, setOutboxes] = useState<ReadonlyMap<string, RoomOutbox | null>>(() => new Map());
  const [recoveryNoticeByScope, setRecoveryNoticeByScope] = useState<ReadonlyMap<string, string>>(
    () => new Map(),
  );

  const onRestoredRef = useRef(onRestored);
  onRestoredRef.current = onRestored;
  const onClearErrorRef = useRef(onClearError);
  onClearErrorRef.current = onClearError;

  const restoring = activeRoomScope
    ? !outboxes.has(activeRoomScope)
    : hasRefreshRoom && !hasCustomSend;

  const markOutboxUnavailable = useCallback((draftKey: string) => {
    outboxesRef.current.set(draftKey, null);
    setOutboxes((prev) => new Map(prev).set(draftKey, null));
  }, []);

  const composerFormRef = useCallback(
    (form: HTMLFormElement | null) => {
      if (!form || !activeRoomScope) return;
      const scope = activeRoomScope;
      const existing = outboxesRef.current.get(scope);
      if (existing !== undefined) {
        if (!existing?.onResume) return;
        let disposed = false;
        const unsubscribe = existing.onResume(() => {
          const syncAfterResume = async () => {
            const currentRetry = roomRetriesRef.current.get(scope);
            if (currentRetry) {
              const status = await existing.preSendCheck(currentRetry.clientMessageId);
              if (disposed) return;
              if (!status.ok) {
                markOutboxUnavailable(scope);
                return;
              }
              let needsResave = status.keyLost;
              if (!needsResave) {
                const check = await existing.read();
                if (disposed) return;
                needsResave =
                  !check.payload || check.payload.clientMessageId !== currentRetry.clientMessageId;
              }
              if (needsResave) {
                try {
                  await existing.save(currentRetry);
                } catch {
                  if (!disposed) markOutboxUnavailable(scope);
                }
              }
              return;
            }
            try {
              const refreshed = await existing.read();
              if (disposed) return;
              if (refreshed.payload) {
                const restoredPayload = refreshed.payload;
                const attachments = restoredAttachments(restoredPayload);
                roomRetriesRef.current.set(scope, restoredPayload);
                setRoomRetries((prev) => new Map(prev).set(scope, restoredPayload));
                onRestoredRef.current(scope, restoredPayload, attachments);
              } else if (refreshed.recoveryLost) {
                setRecoveryNoticeByScope((prev) =>
                  new Map(prev).set(
                    scope,
                    "이전 전송 키가 유실되어 미확인 요청을 복원하지 못했어요. 중복 전송을 피하려면 대화 내역을 먼저 확인하세요.",
                  ),
                );
              }
            } catch {
              if (!disposed) markOutboxUnavailable(scope);
            }
          };
          void syncAfterResume();
        });
        return () => {
          disposed = true;
          unsubscribe();
        };
      }
      if (!restoring) return;
      let cancelled = false;
      let pending = hydratingRef.current.get(scope);
      if (!pending) {
        pending = (async (): Promise<HydrateOutcome> => {
          try {
            const box = await openRoomOutbox(scope);
            const result = await box.read();
            return { ok: true, box, result };
          } catch {
            return { ok: false };
          }
        })();
        hydratingRef.current.set(scope, pending);
      }
      const apply = async () => {
        const outcome = await pending;
        if (cancelled) return;
        if (hydratingRef.current.get(scope) === pending) {
          hydratingRef.current.delete(scope);
        }
        if (!outcome.ok) {
          outboxesRef.current.set(scope, null);
          setOutboxes((prev) => new Map(prev).set(scope, null));
          return;
        }
        const { box, result } = outcome;
        if (result.payload) {
          const restoredPayload = result.payload;
          const attachments = restoredAttachments(restoredPayload);
          roomRetriesRef.current.set(scope, restoredPayload);
          setRoomRetries((prev) => new Map(prev).set(scope, restoredPayload));
          onRestoredRef.current(scope, restoredPayload, attachments);
        } else if (result.recoveryLost) {
          setRecoveryNoticeByScope((prev) =>
            new Map(prev).set(
              scope,
              "이전 전송 키가 유실되어 미확인 요청을 복원하지 못했어요. 중복 전송을 피하려면 대화 내역을 먼저 확인하세요.",
            ),
          );
        }
        outboxesRef.current.set(scope, box);
        setOutboxes((prev) => new Map(prev).set(scope, box));
      };
      void apply();
      return () => {
        cancelled = true;
      };
    },
    [activeRoomScope, restoring, markOutboxUnavailable],
  );

  const dismissRecoveryNotice = useCallback((draftKey: string) => {
    setRecoveryNoticeByScope((prev) => {
      if (!prev.has(draftKey)) return prev;
      const next = new Map(prev);
      next.delete(draftKey);
      return next;
    });
  }, []);

  const persistBeforeSend = useCallback(
    async (draftKey: string, payload: PostBotRoomMessagePayload, isRetry: boolean) => {
      dismissRecoveryNotice(draftKey);
      const box = outboxesRef.current.get(draftKey);
      if (!box) return;
      if (!isRetry) {
        try {
          await box.save(payload);
        } catch {
          markOutboxUnavailable(draftKey);
          toast.error("요청을 저장하지 못했어요. 결과를 확인할 때까지 이 화면을 유지하세요.");
        }
        return;
      }
      const status = await box.preSendCheck(payload.clientMessageId);
      if (!status.ok) {
        markOutboxUnavailable(draftKey);
        toast.error("저장소를 사용할 수 없어요. 결과를 확인할 때까지 이 화면을 유지하세요.");
        return;
      }
      if (status.keyLost) {
        try {
          await box.save(payload);
        } catch {
          markOutboxUnavailable(draftKey);
          toast.error("요청을 저장하지 못했어요. 결과를 확인할 때까지 이 화면을 유지하세요.");
        }
      }
    },
    [dismissRecoveryNotice, markOutboxUnavailable],
  );

  const markRetryPending = useCallback((draftKey: string, payload: PostBotRoomMessagePayload) => {
    roomRetriesRef.current.set(draftKey, payload);
    setRoomRetries((prev) => new Map(prev).set(draftKey, payload));
  }, []);

  const clearRoomRetry = useCallback((draftKey: string, clientMessageId: string) => {
    const box = outboxesRef.current.get(draftKey);
    if (box) {
      void box.clear(clientMessageId).catch(() => {
        toast.error("전송 기록을 지우지 못했어요. 새로고침하면 이전 요청이 다시 표시될 수 있어요.");
      });
    }
    if (roomRetriesRef.current.get(draftKey)?.clientMessageId === clientMessageId) {
      roomRetriesRef.current.delete(draftKey);
    }
    setRoomRetries((prev) => {
      if (prev.get(draftKey)?.clientMessageId !== clientMessageId) return prev;
      const next = new Map(prev);
      next.delete(draftKey);
      return next;
    });
    onClearErrorRef.current(draftKey);
  }, []);

  const outboxUnavailable = Boolean(activeRoomScope && outboxes.get(activeRoomScope) === null);
  const recoveryNotice = activeRoomScope
    ? (recoveryNoticeByScope.get(activeRoomScope) ?? null)
    : null;

  return {
    composerFormRef,
    restoring,
    outboxUnavailable,
    recoveryNotice,
    getRetry: (draftKey: string) => roomRetries.get(draftKey),
    getRetrySync: (draftKey: string) => roomRetriesRef.current.get(draftKey),
    hasRetry: (draftKey: string) =>
      roomRetriesRef.current.has(draftKey) || roomRetries.has(draftKey),
    isSendingSync: (draftKey: string) => sendingRoomsRef.current.has(draftKey),
    beginSend: (draftKey: string) => {
      sendingRoomsRef.current.add(draftKey);
    },
    endSend: (draftKey: string) => {
      sendingRoomsRef.current.delete(draftKey);
    },
    persistBeforeSend,
    markRetryPending,
    clearRoomRetry,
    dismissRecoveryNotice,
  };
}
