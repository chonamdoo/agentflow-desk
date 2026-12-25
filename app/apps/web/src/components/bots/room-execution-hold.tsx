import type { RoomExecutionHold } from "@codeden/contracts";
import { type RefObject, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { isClientDisconnected } from "@/lib/offline-guard";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import { checkRoomDelivery, type PostBotRoomMessagePayload } from "./bots-api";
import type { RoomDeliveryLookupOutcome } from "./room-outbox-coordinator";
import type { RoomOutboxController } from "./use-room-outbox";

export function RoomExecutionHoldNotice({
  hold,
  roomId,
  scope,
  locked,
  busy,
  promptRevision,
  outbox,
  onAccepted,
}: {
  hold: RoomExecutionHold;
  roomId: string;
  scope: string;
  locked: boolean;
  busy: boolean;
  promptRevision: RefObject<number>;
  outbox: RoomOutboxController;
  onAccepted: (payload?: PostBotRoomMessagePayload) => void;
}) {
  const request = useRef<AbortController | null>(null);
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<RoomDeliveryLookupOutcome | null>(null);
  const { clientMessageId } = hold;
  const { lang } = useI18n();
  const ko = lang === "ko";
  const identity = useMemo(
    () => JSON.stringify([roomId, scope, clientMessageId]),
    [roomId, scope, clientMessageId],
  );
  useLayoutEffect(() => {
    void identity;
    setResult(null);
    setChecking(false);
    return () => {
      request.current?.abort();
      request.current = null;
    };
  }, [identity]);

  useLayoutEffect(() => {
    if (!locked) return;
    request.current?.abort();
    request.current = null;
    setChecking(false);
    setResult((previous) => (previous?.status === "accepted" ? previous : null));
  }, [locked]);

  async function check() {
    const connection = useConnectionStore.getState();
    if (
      locked ||
      busy ||
      request.current ||
      outbox.isSendingSync(scope) ||
      isClientDisconnected() ||
      draftsLocked(connection) ||
      connection.hostMode !== "normal"
    )
      return;
    const revision = promptRevision.current;
    const controller = new AbortController();
    request.current = controller;
    setChecking(true);
    const token = result?.status === "resumable" ? result.resumeToken : undefined;
    setResult(null);
    const lookup = async () => {
      try {
        const response = await checkRoomDelivery(
          roomId,
          scope,
          clientMessageId,
          controller.signal,
          token,
        );
        if (controller.signal.aborted) return null;
        if (token && response.status !== "accepted") return { status: "lookup_failed" as const };
        return response;
      } catch (error) {
        if (controller.signal.aborted) return null;
        throw error;
      }
    };
    try {
      const pending = outbox.getPending(scope);
      const matched = pending?.payload.clientMessageId === clientMessageId;
      const outcome =
        matched && pending.deliveryState !== "retryable"
          ? await outbox.recheckBlockedDelivery(scope, clientMessageId, lookup)
          : await lookup();
      if (!outcome || controller.signal.aborted) return;
      setResult(outcome);
      if (outcome.status === "accepted") {
        if (matched && pending.deliveryState === "retryable")
          outbox.cancelPending(scope, clientMessageId);
        onAccepted(matched && promptRevision.current === revision ? pending.payload : undefined);
      }
    } catch {
      if (!controller.signal.aborted) setResult({ status: "lookup_failed" });
    } finally {
      if (request.current === controller) {
        request.current = null;
        setChecking(false);
      }
    }
  }

  const accepted = result?.status === "accepted";
  const resume = result?.status === "resumable";
  return (
    <div className="mt-[var(--s2u)] flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-md)] bg-[var(--s1)] p-[var(--s2u)] text-[length:var(--t-ui)]">
      <div role="status" className="min-w-0 flex-1 text-[var(--fg2)]">
        {accepted
          ? ko
            ? "실행 요청을 접수했어요."
            : "Run request accepted."
          : ko
            ? "보낸 사람 정보를 확인된 계정으로 수정해 자동 실행을 보류했어요."
            : "We corrected the sender to the verified account and paused the automatic run."}
        {result?.status === "reserved" && (ko ? " 실행을 준비하고 있어요." : " Preparing to run.")}
        {result?.status === "unknown" &&
          (ko ? " 아직 실행 여부를 확인할 수 없어요." : " The run status is not available yet.")}
        {result?.status === "lookup_failed" &&
          (ko
            ? " 연결을 확인한 뒤 상태를 다시 확인해 주세요."
            : " Check the connection and try again.")}
      </div>
      {!accepted && (
        <Button
          type="button"
          variant={resume ? "action" : "outline"}
          size="lg"
          onClick={check}
          disabled={locked || busy || checking}
          aria-busy={checking}
        >
          {checking
            ? ko
              ? "확인 중…"
              : "Checking…"
            : resume
              ? ko
                ? "다시 실행"
                : "Run again"
              : ko
                ? "상태 확인"
                : "Check status"}
        </Button>
      )}
    </div>
  );
}
