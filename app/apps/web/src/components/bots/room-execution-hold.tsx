import type { RoomExecutionHold } from "@codeden/contracts";
import { useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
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
  outbox,
  onAccepted,
}: {
  hold: RoomExecutionHold;
  roomId: string;
  scope: string;
  locked: boolean;
  outbox: RoomOutboxController;
  onAccepted: (payload?: PostBotRoomMessagePayload) => void;
}) {
  const request = useRef<AbortController | null>(null);
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<RoomDeliveryLookupOutcome | null>(null);
  const { clientMessageId } = hold;
  const identity = JSON.stringify([roomId, scope, clientMessageId, locked]);
  useLayoutEffect(() => {
    void identity;
    setResult(null);
    setChecking(false);
    return () => {
      request.current?.abort();
      request.current = null;
    };
  }, [identity]);

  async function check() {
    const connection = useConnectionStore.getState();
    if (
      locked ||
      request.current ||
      outbox.isSendingSync(scope) ||
      isClientDisconnected() ||
      draftsLocked(connection) ||
      connection.hostMode !== "normal"
    )
      return;
    const controller = new AbortController();
    request.current = controller;
    setChecking(true);
    const token = result?.status === "resumable" ? result.resumeToken : undefined;
    setResult(null);
    const lookup = async () => {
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
        onAccepted(matched ? pending.payload : undefined);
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
          ? "실행 요청을 접수했어요."
          : "보낸 사람 정보를 확인된 계정으로 수정해 자동 실행을 보류했어요."}
        {result?.status === "reserved" && " 실행을 준비하고 있어요."}
        {result?.status === "unknown" && " 아직 실행 여부를 확인할 수 없어요."}
        {result?.status === "lookup_failed" && " 연결을 확인한 뒤 상태를 다시 확인해 주세요."}
      </div>
      {!accepted && (
        <Button
          type="button"
          variant={resume ? "action" : "outline"}
          size="lg"
          onClick={check}
          disabled={locked || checking}
          aria-busy={checking}
        >
          {checking ? "확인 중…" : resume ? "다시 실행" : "상태 확인"}
        </Button>
      )}
    </div>
  );
}
