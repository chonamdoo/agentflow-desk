import { RotateCw, Square } from "lucide-react";
import { useState } from "react";
import { cn } from "@/lib/utils";
import { NaraAlert } from "./nara-sheet";

export type NaraStopScope = "answer" | "task" | "schedule" | "all";
export type NaraStopState = "idle" | "stopping" | "failed" | "offline" | "stopped";

export interface NaraStopSummary {
  doneCount: number;
  skippedCount: number;
  alreadySentCount: number;
  unknownCount?: number;
}

export function NaraStop({
  scope,
  targetLabel,
  state = "idle",
  riskNote,
  summary,
  failedName,
  resumeOptions = ["확인 끝난 뒤", "내가 누를 때"],
  onStop,
  onStopSafely,
  onResume,
  className,
}: {
  scope: NaraStopScope;
  targetLabel: string;
  state?: NaraStopState;
  riskNote?: string;
  summary?: NaraStopSummary;
  failedName?: string;
  resumeOptions?: readonly string[];
  onStop: () => void;
  onStopSafely?: () => void;
  onResume?: (option: string) => void;
  className?: string;
}) {
  const [confirmOpen, setConfirmOpen] = useState(false);

  const handleTrigger = () => {
    if (scope === "all") {
      setConfirmOpen(true);
      return;
    }
    onStop();
  };

  return (
    <div
      data-part="stop"
      data-scope={scope}
      data-state={state}
      className={cn("space-y-2", className)}
    >
      <div className="flex flex-wrap items-center gap-2">
        {state === "stopped" && onResume ? (
          resumeOptions.map((option) => (
            <button
              key={option}
              type="button"
              onClick={() => onResume(option)}
              className="nara-focus-inset inline-flex min-h-9 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s3)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg)]"
            >
              <RotateCw className="size-3.5" aria-hidden="true" />
              <span>{option} 다시 켜기</span>
            </button>
          ))
        ) : (
          <button
            type="button"
            disabled={state === "stopping" || state === "offline"}
            onClick={handleTrigger}
            data-testid={`nara-stop-btn-${scope}`}
            className={cn(
              "nara-focus-inset inline-flex min-h-9 items-center gap-1.5 rounded-[var(--r-md)] px-3 text-[length:var(--t-ui)] font-medium disabled:opacity-40",
              scope === "all"
                ? "bg-[var(--failed)] text-[var(--action-ink)]"
                : "bg-[var(--s3)] text-[var(--fg)]",
            )}
          >
            <Square className="size-3 fill-current" aria-hidden="true" />
            <span>{state === "stopping" ? "멈추는 중..." : `${targetLabel} 멈추기`}</span>
          </button>
        )}
        {onStopSafely && state === "idle" && (
          <button
            type="button"
            onClick={onStopSafely}
            className="nara-focus-inset inline-flex min-h-9 items-center rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] text-[var(--fg)]"
          >
            안전한 곳까지 마치고 멈추기
          </button>
        )}
      </div>
      {riskNote && <p className="text-[length:var(--t-2xs)] text-[var(--failed)]">{riskNote}</p>}
      {state === "failed" && failedName && (
        <p className="text-[length:var(--t-2xs)] text-[var(--failed)]">멈추지 못함: {failedName}</p>
      )}
      {state === "offline" && (
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          연결이 끊겨 다른 기기에서 멈춰 주세요.
        </p>
      )}
      {state === "stopped" && summary && (
        <p
          data-testid="nara-stop-summary"
          className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums"
        >
          끝남 {summary.doneCount} · 안 함 {summary.skippedCount} · 이미 나감{" "}
          {summary.alreadySentCount}
          {typeof summary.unknownCount === "number" && summary.unknownCount > 0
            ? ` · 결과 모름 ${summary.unknownCount}`
            : ""}
        </p>
      )}
      <NaraAlert
        open={confirmOpen}
        allowOverSheet
        title={`${targetLabel} 멈출까요?`}
        description={riskNote ?? "진행 중인 모든 작업을 멈춰요."}
        onClose={() => setConfirmOpen(false)}
        actions={[
          { label: "취소", onSelect: () => setConfirmOpen(false) },
          {
            label: "전부 멈추기",
            primary: true,
            onSelect: () => {
              setConfirmOpen(false);
              onStop();
            },
          },
        ]}
      />
    </div>
  );
}
