import { type ReactNode, useCallback, useRef, useState } from "react";
import { OriginalMessageContext } from "@/components/ui/decision-card";

export type FindBotMessageResult = "found" | "missing" | "unfinished" | "failed";

export type FindBotMessage = (
  messageId: string,
  signal: AbortSignal,
) => Promise<FindBotMessageResult>;

const NOTICES: Record<Exclude<FindBotMessageResult, "found">, string> = {
  missing: "원래 메시지가 이 대화에 없습니다. 삭제됐거나 다른 대화의 메시지일 수 있습니다.",
  unfinished: "아직 찾지 못했습니다. 인용을 다시 누르면 더 이전 대화에서 찾습니다.",
  failed: "이전 대화를 불러오지 못했습니다. 인용을 다시 눌러 주세요.",
};

const HIGHLIGHT_MS = 2400;

function showMessage(marker: HTMLElement | null): void {
  const messageId = marker?.dataset.messageId;
  if (!messageId) return;
  const row = document.querySelector<HTMLElement>(
    `[data-testid="${CSS.escape(`bot-chat-msg-${messageId}`)}"]`,
  );
  if (!row) return;
  row.tabIndex = -1;
  row.focus({ preventScroll: true });
  row.scrollIntoView({ block: "center" });
  row.animate(
    [
      { outline: "2px solid var(--human)", outlineOffset: "4px" },
      { outline: "2px solid transparent", outlineOffset: "4px" },
    ],
    { duration: HIGHLIGHT_MS, easing: "ease-in" },
  );
}

export function BotDecisionCards({
  onFind,
  children,
}: {
  readonly onFind: FindBotMessage | undefined;
  readonly children: ReactNode;
}) {
  const search = useRef<AbortController | null>(null);
  const cancelOnUnmount = useCallback(() => () => search.current?.abort(), []);
  const [pending, setPending] = useState(false);
  const [outcome, setOutcome] = useState<{
    readonly id: number;
    readonly messageId: string;
    readonly result: FindBotMessageResult;
  } | null>(null);

  const open = async (messageId: string) => {
    if (!onFind || search.current) return;
    const current = new AbortController();
    search.current = current;
    setPending(true);
    let result: FindBotMessageResult;
    try {
      result = await onFind(messageId, current.signal);
    } catch {
      result = "failed";
    }
    if (current.signal.aborted) return;
    search.current = null;
    setPending(false);
    setOutcome((prev) => ({ id: (prev?.id ?? 0) + 1, messageId, result }));
  };

  return (
    <OriginalMessageContext value={onFind ? { open, pending } : null}>
      <div
        ref={cancelOnUnmount}
        data-testid="bot-genui-mount"
        className="flex flex-col gap-2.5 pt-1"
      >
        {children}
        {outcome?.result === "found" ? (
          <span key={outcome.id} hidden data-message-id={outcome.messageId} ref={showMessage} />
        ) : null}
        <p role="status" data-testid="bot-original-message-notice" className="t-2xs text-fg3">
          {pending
            ? "원래 메시지를 찾는 중입니다."
            : outcome && outcome.result !== "found"
              ? NOTICES[outcome.result]
              : null}
        </p>
      </div>
    </OriginalMessageContext>
  );
}
