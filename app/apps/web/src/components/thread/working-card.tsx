import type { ItemOf } from "@codeden/contracts";
import { useEffect, useState } from "react";
import { BotCharacter, type BotCharacterState } from "@/components/bots/bot-character";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { useSecondClock } from "@/lib/second-clock";
import type { TranscriptState, TurnState } from "@/lib/transcript/reducer";
import { threadItems } from "@/lib/transcript/reducer";
import { cn } from "@/lib/utils";

export type WorkingStage = "thinking" | "reading" | "running_command" | "writing" | "done";

export type WorkingStatus = "running" | "late" | "stopped" | "failed" | "done" | "waiting";

export type WorkingStepIcon = "think" | "file" | "command" | "tool";

export type WorkingStepStatus = "running" | "done" | "skipped" | "failed";

export interface WorkingStep {
  readonly id: string;
  readonly label: string;
  readonly detail?: string;
  readonly status: WorkingStepStatus;
  readonly icon?: WorkingStepIcon;
}

export interface WorkingNote {
  readonly kind: "warn" | "bad" | "info";
  readonly emphasis?: string;
  readonly text: string;
}

export interface WorkingFileEntry {
  readonly path: string;
  readonly meta?: string;
}

export interface WorkingTimeSplit {
  readonly thinkingSec: number;
  readonly commandSec: number;
  readonly writingSec: number;
}

export interface WorkingDetails {
  readonly commands?: readonly string[];
  readonly files?: readonly WorkingFileEntry[];
  readonly timeSplit?: WorkingTimeSplit;
}

export interface WorkingBotIdentity {
  readonly id?: string;
  readonly name: string;
  readonly avatarSeed?: string | null;
  readonly state?: BotCharacterState;
}

export interface WorkingCardProps {
  readonly bot?: WorkingBotIdentity | null;
  readonly stage?: WorkingStage;
  readonly status?: WorkingStatus;
  readonly startedAt?: string | number | null;
  readonly elapsedMs?: number | null;
  readonly lastActivityAt?: string | number | null;
  readonly lateThresholdMs?: number;
  readonly statusText?: string;
  readonly liveText?: string;
  readonly progressLabel?: string | null;
  readonly steps?: readonly WorkingStep[];
  readonly streamingText?: string | null;
  readonly note?: WorkingNote | null;
  readonly details?: WorkingDetails | null;
  readonly defaultExpanded?: boolean;
  readonly subtaskCount?: number;
  readonly onOpenSubtasks?: () => void;
  readonly onStop?: () => void;
  readonly onRetry?: () => void;
  readonly stopDisabled?: boolean;
  readonly className?: string;
  readonly testId?: string;
}

export interface WorkingRoomItem {
  readonly id: string;
  readonly bot: WorkingBotIdentity;
  readonly stage?: WorkingStage;
  readonly status: WorkingStatus;
  readonly startedAt?: string | number | null;
  readonly elapsedMs?: number | null;
  readonly lastActivityAt?: string | number | null;
  readonly statusText?: string;
  readonly liveText?: string;
  readonly progressLabel?: string | null;
  readonly steps?: readonly WorkingStep[];
  readonly streamingText?: string | null;
  readonly note?: WorkingNote | null;
  readonly details?: WorkingDetails | null;
  readonly onStop?: () => void;
  readonly onRetry?: () => void;
}

export interface WorkingRoomProps {
  readonly roomName: string;
  readonly items: readonly WorkingRoomItem[];
  readonly onStopAll?: () => void;
  readonly stopAllDisabled?: boolean;
  readonly className?: string;
  readonly testId?: string;
}

const DEFAULT_LATE_THRESHOLD_MS = 20_000;

function toEpochMs(value: string | number | null | undefined): number | null {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (typeof value === "string" && value.length > 0) {
    const parsed = Date.parse(value);
    return Number.isNaN(parsed) ? null : parsed;
  }
  return null;
}

export function formatWorkingElapsed(
  elapsedMs: number,
  options?: { readonly precise?: boolean },
): string {
  const clamped = Math.max(0, Number.isFinite(elapsedMs) ? elapsedMs : 0);
  const totalSeconds = Math.floor(clamped / 1000);
  const totalMinutes = Math.floor(totalSeconds / 60);
  if (totalMinutes >= 60) {
    return `${Math.floor(totalMinutes / 60)}시간 ${totalMinutes % 60}분`;
  }
  if (totalMinutes >= 1) return `${totalMinutes}분 ${totalSeconds % 60}초`;
  if (options?.precise && clamped > 0 && clamped % 1000 >= 100) {
    return `${(clamped / 1000).toFixed(1)}초`;
  }
  return `${totalSeconds}초`;
}

function formatSec(sec: number): string {
  const safe = Math.max(0, Number.isFinite(sec) ? sec : 0);
  return Number.isInteger(safe) ? `${safe}초` : `${safe.toFixed(1)}초`;
}

function resolveWorkingProgressLabel(label: string | null | undefined, fallback: string): string {
  const trimmed = label?.trim();
  return trimmed && trimmed.length > 0 ? trimmed : fallback;
}

function defaultStageLiveText(stage: WorkingStage): string {
  switch (stage) {
    case "thinking":
      return "생각 중…";
    case "reading":
      return "파일 읽는 중…";
    case "running_command":
      return "작업 중…";
    case "writing":
      return "쓰는 중…";
    case "done":
      return "";
  }
}

function defaultStageSteps(stage: WorkingStage, status: WorkingStatus): readonly WorkingStep[] {
  if (status === "waiting") {
    return [
      {
        id: "waiting",
        label: "앞선 답변 끝날 차례 기다리는 중",
        status: "skipped",
        icon: "think",
      },
    ];
  }
  switch (stage) {
    case "thinking":
      return [
        {
          id: "thinking",
          label: "무엇을 할지 고르는 중",
          status: status === "stopped" ? "skipped" : status === "done" ? "done" : "running",
          icon: "think",
        },
      ];
    case "reading":
      return [
        {
          id: "reading",
          label: "파일 읽는 중",
          status: status === "stopped" ? "skipped" : status === "done" ? "done" : "running",
          icon: "file",
        },
      ];
    case "running_command":
      return [
        {
          id: "command",
          label: "명령 실행 중",
          status:
            status === "stopped"
              ? "skipped"
              : status === "failed"
                ? "failed"
                : status === "done"
                  ? "done"
                  : "running",
          icon: "command",
        },
      ];
    case "writing":
      return [];
    case "done":
      return [];
  }
}

function defaultStatusText(
  status: WorkingStatus,
  steps: readonly WorkingStep[],
  details?: WorkingDetails | null,
): string {
  switch (status) {
    case "running":
      return "작업 중";
    case "waiting":
      return "대기 중";
    case "late":
      return "응답이 늦습니다";
    case "stopped":
      return "사람이 멈췄습니다";
    case "failed":
      return "멈춤 — 명령이 실패했습니다";
    case "done": {
      const commandCount =
        details?.commands?.length ?? steps.filter((s) => s.icon === "command").length;
      const fileCount = details?.files?.length ?? steps.filter((s) => s.icon === "file").length;
      const parts = ["완료"];
      if (commandCount > 0) parts.push(`명령 ${commandCount}개`);
      if (fileCount > 0) parts.push(`파일 ${fileCount}개`);
      return parts.join(" · ");
    }
  }
}

function resolveBotEyeState(
  status: WorkingStatus,
  override?: BotCharacterState,
): BotCharacterState {
  if (override) return override;
  switch (status) {
    case "done":
      return "IDLE";
    case "failed":
      return "BLOCKED";
    default:
      return "WORKING";
  }
}

function StopIcon() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M5.4 7a1.6 1.6 0 0 1 1.6-1.6h10a1.6 1.6 0 0 1 1.6 1.6v10a1.6 1.6 0 0 1-1.6 1.6H7A1.6 1.6 0 0 1 5.4 17Z"
        fill="currentColor"
        fillRule="evenodd"
      />
    </svg>
  );
}

function RetryIcon() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M20.4 12a8.4 8.4 0 1 1-2.6-6.1"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M20.8 4.2v5.4h-5.4"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function CheckIcon() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M4.8 12.6 10 17.8 19.2 6.8"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function ChevronDownIcon({ rotated }: { readonly rotated: boolean }) {
  return (
    <svg
      className="od-icon"
      viewBox="0 0 24 24"
      aria-hidden="true"
      style={rotated ? { transform: "rotate(180deg)" } : undefined}
    >
      <path
        d="M4.8 9 12 16.2 19.2 9"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function CopyIcon() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M8.6 8.6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M15.4 6.6V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v8.4a2 2 0 0 0 2 2h1.6"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function SpinnerGlyph() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M12 2.8a9.2 9.2 0 1 0 9.2 9.2 1.4 1.4 0 0 0-2.8 0A6.4 6.4 0 1 1 12 5.6Z"
        fill="currentColor"
        fillRule="evenodd"
      />
    </svg>
  );
}

function FolderGlyph() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M3.6 5.2a1.8 1.8 0 0 1 1.8-1.8h3.9l2.1 3h7.2a1.8 1.8 0 0 1 1.8 1.8v10.6a1.8 1.8 0 0 1-1.8 1.8H5.4a1.8 1.8 0 0 1-1.8-1.8z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function TerminalGlyph() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M2.8 5.4a2 2 0 0 1 2-2h14.4a2 2 0 0 1 2 2v13.2a2 2 0 0 1-2 2H4.8a2 2 0 0 1-2-2z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M6.8 9.4 9.6 12l-2.8 2.6M12.6 15.2h4.6"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function ThinkGlyph() {
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M3.6 6.4a2.4 2.4 0 0 1 2.4-2.4h12a2.4 2.4 0 0 1 2.4 2.4v7.6a2.4 2.4 0 0 1-2.4 2.4h-7.3L6.6 20.4V16.4H6a2.4 2.4 0 0 1-2.4-2.4z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M7.6 8.6h8.8"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M7.6 12.1h5.6"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function NoteGlyph({ kind }: { readonly kind: WorkingNote["kind"] }) {
  if (kind === "warn") {
    return (
      <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
        <path
          d="M12 3.2 21.4 19.8H2.6z"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.75"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path
          d="M12 9.4v4.4"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.75"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <path
          d="M12 15.9a1.4 1.4 0 1 1 0 2.8 1.4 1.4 0 0 1 0-2.8Z"
          fill="currentColor"
          fillRule="evenodd"
        />
      </svg>
    );
  }
  if (kind === "bad") {
    return (
      <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
        <path
          d="M5.6 5.6 18.4 18.4M18.4 5.6 5.6 18.4"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.75"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    );
  }
  return (
    <svg className="od-icon" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M12 2.8a9.2 9.2 0 1 1 0 18.4 9.2 9.2 0 0 1 0-18.4Z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M12 11v6"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M12 6.4a1.35 1.35 0 1 1 0 2.7 1.35 1.35 0 0 1 0-2.7Z"
        fill="currentColor"
        fillRule="evenodd"
      />
    </svg>
  );
}

function StepIcon({ step }: { readonly step: WorkingStep }) {
  if (step.status === "running") return <SpinnerGlyph />;
  switch (step.icon) {
    case "file":
      return <FolderGlyph />;
    case "command":
      return <TerminalGlyph />;
    default:
      return <ThinkGlyph />;
  }
}

export function WorkingCard({
  bot = null,
  stage = "thinking",
  status: explicitStatus,
  startedAt,
  elapsedMs,
  lastActivityAt,
  lateThresholdMs = DEFAULT_LATE_THRESHOLD_MS,
  statusText,
  liveText,
  progressLabel,
  steps,
  streamingText,
  note,
  details,
  defaultExpanded,
  subtaskCount = 0,
  onOpenSubtasks,
  onStop,
  onRetry,
  stopDisabled = false,
  className,
  testId,
}: WorkingCardProps) {
  const { t } = useI18n();
  const connectionLost = useLiveConnectionLost();
  const baseStatus: WorkingStatus = explicitStatus ?? (stage === "done" ? "done" : "running");
  const isTicking =
    !connectionLost &&
    (baseStatus === "running" || baseStatus === "late" || baseStatus === "waiting") &&
    elapsedMs === undefined &&
    startedAt !== undefined &&
    startedAt !== null;

  const now = useSecondClock(isTicking);

  const startEpoch = toEpochMs(startedAt);
  const activityEpoch = toEpochMs(lastActivityAt) ?? startEpoch;
  const computedElapsedMs =
    typeof elapsedMs === "number"
      ? elapsedMs
      : startEpoch !== null
        ? Math.max(0, now - startEpoch)
        : 0;

  const silenceMs = activityEpoch !== null ? Math.max(0, now - activityEpoch) : computedElapsedMs;
  const effectiveStatus: WorkingStatus =
    !connectionLost &&
    explicitStatus === undefined &&
    baseStatus === "running" &&
    lateThresholdMs > 0 &&
    silenceMs >= lateThresholdMs
      ? "late"
      : baseStatus;

  const [expanded, setExpanded] = useState(() =>
    defaultExpanded !== undefined ? defaultExpanded : effectiveStatus !== "done",
  );

  useEffect(() => {
    if (defaultExpanded !== undefined) return;
    setExpanded(effectiveStatus !== "done");
  }, [effectiveStatus, defaultExpanded]);

  const effectiveSteps = steps ?? defaultStageSteps(stage, effectiveStatus);
  const elapsedLabel = formatWorkingElapsed(computedElapsedMs, {
    precise: effectiveStatus === "done",
  });
  const normalizedStatusText = statusText?.trim() || null;
  const normalizedLiveText = liveText?.trim() || null;
  const normalizedProgressLabel = progressLabel?.trim() || null;
  const resolvedStatusText =
    normalizedStatusText ??
    (effectiveStatus === "waiting" && normalizedProgressLabel
      ? normalizedProgressLabel
      : defaultStatusText(effectiveStatus, effectiveSteps, details));
  const resolvedLiveText = resolveWorkingProgressLabel(
    progressLabel,
    normalizedLiveText ?? defaultStageLiveText(stage),
  );
  const isActive = effectiveStatus === "running" || effectiveStatus === "late";
  const showLiveBar =
    (effectiveStatus === "running" && resolvedLiveText.length > 0) ||
    (effectiveStatus === "waiting" &&
      Boolean(normalizedProgressLabel) &&
      normalizedProgressLabel !== resolvedStatusText);
  const showDetailsBlock =
    effectiveStatus === "done"
      ? expanded
      : expanded &&
        Boolean(
          details && (details.commands?.length || details.files?.length || details.timeSplit),
        );
  const showSteps =
    effectiveStatus === "done" ? expanded && effectiveSteps.length > 0 : effectiveSteps.length > 0;
  const showStreamingProse =
    effectiveStatus === "running" &&
    stage === "writing" &&
    typeof streamingText === "string" &&
    streamingText.length > 0;

  const effectiveNote: WorkingNote | null =
    note !== undefined
      ? note
      : effectiveStatus === "late"
        ? {
            kind: "warn",
            emphasis: "20초째 아무 소식이 없습니다.",
            text: "명령이 뭔가를 기다리고 있을 수 있습니다. 멈추면 여기까지 한 것은 그대로 남습니다.",
          }
        : null;

  const hasExpandableDetails =
    effectiveSteps.length > 0 ||
    Boolean(details?.commands?.length || details?.files?.length || details?.timeSplit);

  return (
    <div
      className={cn("wk", className)}
      data-testid={testId ?? "working-card"}
      data-stage={stage}
      data-status={effectiveStatus}
      data-late={effectiveStatus === "late" ? "" : undefined}
      data-stop={effectiveStatus === "stopped" ? "" : undefined}
      data-fail={effectiveStatus === "failed" ? "" : undefined}
      data-done={effectiveStatus === "done" ? "" : undefined}
      data-wait={effectiveStatus === "waiting" ? "" : undefined}
      data-paused={connectionLost ? "" : undefined}
    >
      <div className="wk-hd" data-plain={bot ? undefined : ""}>
        {bot ? (
          <>
            <BotCharacter
              seed={bot.avatarSeed}
              fallbackKey={bot.id ?? bot.name}
              state={resolveBotEyeState(effectiveStatus, bot.state)}
              size={26}
              ground="s1"
              showPip
              decorative
            />
            <span className="who">{bot.name}</span>
          </>
        ) : null}

        {effectiveStatus === "done" ? (
          <span
            style={{
              color: "var(--done)",
              display: "inline-flex",
              alignItems: "center",
              ["--od-icon-size" as string]: "15px",
            }}
          >
            <CheckIcon />
          </span>
        ) : null}

        <span className="el">{elapsedLabel}</span>
        {subtaskCount > 0 && onOpenSubtasks ? (
          <button
            type="button"
            data-testid="working-subtasks"
            aria-haspopup="dialog"
            onClick={onOpenSubtasks}
            className="sub nara-focus-inset min-h-[var(--sz-control-sm)] max-md:min-h-[var(--sz-control-lg)] pointer-coarse:min-h-[var(--sz-control-lg)]"
          >
            {t("thread.subtasks", { count: subtaskCount })}
          </button>
        ) : null}
        <span className="st">{resolvedStatusText}</span>

        <span className="sp">
          {isActive && onStop ? (
            <button
              type="button"
              className={cn("btn sm", effectiveStatus === "late" && "danger")}
              disabled={stopDisabled}
              onClick={onStop}
            >
              <StopIcon />
              <span>멈추기</span>
            </button>
          ) : (effectiveStatus === "stopped" || effectiveStatus === "failed") && onRetry ? (
            <button type="button" className="btn sm" onClick={onRetry}>
              <RetryIcon />
              <span>다시 하기</span>
            </button>
          ) : effectiveStatus === "done" && hasExpandableDetails ? (
            <button
              type="button"
              className="btn sm"
              aria-expanded={expanded}
              onClick={() => setExpanded((prev) => !prev)}
            >
              <ChevronDownIcon rotated={expanded} />
              <span>{expanded ? "접기" : "세부 보기"}</span>
            </button>
          ) : null}
        </span>
      </div>

      {showSteps ? (
        <div className="wk-steps">
          {effectiveSteps.map((step) => (
            <div
              key={step.id}
              className="wk-step"
              data-run={step.status === "running" ? "" : undefined}
              data-skip={step.status === "skipped" ? "" : undefined}
              data-fail={step.status === "failed" ? "" : undefined}
            >
              <span className="g">
                <StepIcon step={step} />
              </span>
              <span className="lb">{step.label}</span>
              <span className="dt">{step.detail ?? ""}</span>
              {step.status === "done" ? (
                <span className="ok">
                  <CheckIcon />
                </span>
              ) : step.status === "failed" ? (
                <span
                  className="fail"
                  style={{
                    color: "var(--failed)",
                    display: "inline-flex",
                    alignItems: "center",
                    ["--od-icon-size" as string]: "14px",
                  }}
                >
                  <NoteGlyph kind="bad" />
                </span>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}

      {showStreamingProse ? (
        <p className="wk-say">
          {streamingText}
          <span className="wk-car" aria-hidden="true" />
        </p>
      ) : null}

      {showLiveBar ? (
        <div className="wk-live" data-testid="working-card-live-label">
          <span className="spin" aria-hidden="true" />
          <span>{resolvedLiveText}</span>
        </div>
      ) : null}

      {effectiveNote && (effectiveStatus !== "done" || expanded) ? (
        <div className="wk-note" data-k={effectiveNote.kind}>
          <span className="g">
            <NoteGlyph kind={effectiveNote.kind} />
          </span>
          <span>
            {effectiveNote.emphasis ? <strong>{effectiveNote.emphasis} </strong> : null}
            {effectiveNote.text}
          </span>
        </div>
      ) : null}

      {showDetailsBlock && details ? (
        <div className="wk-det" data-testid="working-card-details">
          {details.commands && details.commands.length > 0 ? (
            <div>
              <p className="dl">실행한 명령 — 전체</p>
              <div className="grid gap-2">
                {(() => {
                  const counts = new Map<string, number>();
                  return details.commands.map((cmd) => {
                    const count = (counts.get(cmd) ?? 0) + 1;
                    counts.set(cmd, count);
                    return (
                      <div key={`${cmd}#${count}`} className="wk-cmd">
                        <span className="c">{cmd}</span>
                        <button
                          type="button"
                          className="btn sm"
                          onClick={() => void copyWithFeedback(cmd, "명령을 복사했습니다")}
                        >
                          <CopyIcon />
                          <span>복사</span>
                        </button>
                      </div>
                    );
                  });
                })()}
              </div>
            </div>
          ) : null}

          {details.files && details.files.length > 0 ? (
            <div>
              <p className="dl">읽은 파일 {details.files.length}개</p>
              <div className="wk-files">
                {details.files.map((file) => (
                  <p key={file.path}>
                    <span className="g">
                      <FolderGlyph />
                    </span>
                    <span className="fill mono t-3xs">{file.path}</span>
                    {file.meta ? <span className="d">{file.meta}</span> : null}
                  </p>
                ))}
              </div>
            </div>
          ) : null}

          {details.timeSplit ? (
            <div>
              <p className="dl">걸린 시간 {elapsedLabel}</p>
              <div className="wk-split">
                {details.timeSplit.thinkingSec > 0 ? (
                  <i
                    style={{
                      flex: details.timeSplit.thinkingSec,
                      background: "var(--agent-2)",
                    }}
                  />
                ) : null}
                {details.timeSplit.commandSec > 0 ? (
                  <i
                    style={{
                      flex: details.timeSplit.commandSec,
                      background: "var(--agent-5)",
                    }}
                  />
                ) : null}
                {details.timeSplit.writingSec > 0 ? (
                  <i
                    style={{
                      flex: details.timeSplit.writingSec,
                      background: "var(--ember)",
                    }}
                  />
                ) : null}
              </div>
              <p className="wk-leg">
                <span>
                  <i style={{ background: "var(--agent-2)" }} />
                  생각 {formatSec(details.timeSplit.thinkingSec)}
                </span>
                <span>
                  <i style={{ background: "var(--agent-5)" }} />
                  명령 {formatSec(details.timeSplit.commandSec)}
                </span>
                <span>
                  <i style={{ background: "var(--ember)" }} />
                  쓰기 {formatSec(details.timeSplit.writingSec)}
                </span>
              </p>
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

export function WorkingRoom({
  roomName,
  items,
  onStopAll,
  stopAllDisabled = false,
  className,
  testId,
}: WorkingRoomProps) {
  const connectionLost = useLiveConnectionLost();
  const activeCount = items.filter(
    (item) => item.status === "running" || item.status === "late",
  ).length;
  const stopAllLabel =
    activeCount === 2 ? "둘 다 멈추기" : activeCount > 2 ? "모두 멈추기" : "멈추기";

  return (
    <div
      className={cn("wk-room", className)}
      data-testid={testId ?? "working-room"}
      data-paused={connectionLost ? "" : undefined}
    >
      <div className="rh">
        <span className="nm">{roomName}</span>
        {activeCount > 0 ? (
          <span className="ct">
            <span className="spin" aria-hidden="true" />
            <span>{activeCount}명이 답하는 중</span>
          </span>
        ) : null}
        <span className="fill" />
        {activeCount > 0 && onStopAll ? (
          <button type="button" className="btn sm" disabled={stopAllDisabled} onClick={onStopAll}>
            <StopIcon />
            <span>{stopAllLabel}</span>
          </button>
        ) : null}
      </div>
      <div className="rb">
        {items.map((item) => (
          <WorkingCard
            key={item.id}
            bot={item.bot}
            stage={item.stage}
            status={item.status}
            startedAt={item.startedAt}
            elapsedMs={item.elapsedMs}
            lastActivityAt={item.lastActivityAt}
            statusText={item.statusText}
            liveText={item.liveText}
            progressLabel={item.progressLabel}
            steps={item.steps}
            streamingText={item.streamingText}
            note={item.note}
            details={item.details}
            onStop={item.onStop}
            onRetry={item.onRetry}
            testId={`working-room-item-${item.id}`}
          />
        ))}
      </div>
    </div>
  );
}

const INTERNAL_ORCHESTRATION_TOOLS = new Set([
  "message_pm",
  "get_all_status",
  "dispatch_bot",
  "list_bots",
  "get_project_status",
]);

export function isInternalOrchestrationTool(entry: {
  readonly kind: string;
  readonly toolKind?: string;
  readonly toolName?: string;
  readonly server?: string;
  readonly tool?: string;
}): boolean {
  if (entry.kind !== "tool_call") return false;
  const toolName = entry.toolName ?? "";
  if (toolName.startsWith("mcp__agentflow__")) return true;
  if (entry.toolKind === "mcp") {
    if (entry.server === "agentflow") return true;
    if (entry.tool && INTERNAL_ORCHESTRATION_TOOLS.has(entry.tool)) return true;
  }
  return INTERNAL_ORCHESTRATION_TOOLS.has(toolName);
}

function internalOrchestrationLabel(
  toolName: string,
  tool: string | undefined,
  running: boolean,
  failed: boolean,
): string {
  const name = tool ?? toolName.replace(/^mcp__[^_]+__/, "");
  if (name === "message_pm" || name === "dispatch_bot") {
    return running
      ? "프로젝트 담당자에게 전달 중"
      : failed
        ? "전달 실패"
        : "프로젝트 담당자에게 전달함";
  }
  if (name === "get_all_status" || name === "get_project_status" || name === "list_bots") {
    return running ? "프로젝트 상태 확인 중" : failed ? "상태 확인 실패" : "프로젝트 상태 확인함";
  }
  return running ? "작업 확인 중" : failed ? "작업 확인 실패" : "작업 확인함";
}

export interface DerivedWorkingTurn {
  readonly stage: WorkingStage;
  readonly steps: readonly WorkingStep[];
  readonly details: WorkingDetails | null;
  readonly lastActivityAt: string;
  readonly subtasks: readonly ItemOf<"subagent">[];
  readonly subtaskStartedAt?: Readonly<Record<string, string>>;
}

export function deriveWorkingTurn(
  transcript: TranscriptState | undefined,
  threadId: string | undefined,
  turn: TurnState,
): DerivedWorkingTurn {
  if (!transcript || !threadId) {
    return {
      stage: "thinking",
      steps: [
        {
          id: `${turn.id}:think`,
          label: "무엇을 할지 고르는 중",
          status: "running",
          icon: "think",
        },
      ],
      details: null,
      lastActivityAt: turn.startedAt,
      subtasks: [],
    };
  }

  const entries = threadItems(transcript, threadId).filter((entry) => entry.turnId === turn.id);
  const steps: WorkingStep[] = [];
  const commands: string[] = [];
  const files: WorkingFileEntry[] = [];
  const subtasks: ItemOf<"subagent">[] = [];
  const subtaskStartedAt: Record<string, string> = {};
  let lastActivityAt = turn.startedAt;
  let stage: WorkingStage = "thinking";

  for (const entry of entries) {
    if (entry.createdAt && entry.createdAt > lastActivityAt) {
      lastActivityAt = entry.createdAt;
    }
    const { item } = entry;
    if (item.kind === "reasoning") {
      const running = item.status === "in_progress";
      steps.push({
        id: item.id,
        label: running ? "무엇을 할지 고르는 중" : "무엇을 할지 고름",
        status: running ? "running" : "done",
        icon: "think",
      });
      if (running) stage = "thinking";
    } else if (item.kind === "tool_call") {
      const running = item.status === "in_progress";
      const failed = item.status === "failed";
      const stepStatus: WorkingStepStatus = running ? "running" : failed ? "failed" : "done";
      if (isInternalOrchestrationTool(item)) {
        steps.push({
          id: item.id,
          label: internalOrchestrationLabel(
            item.toolName,
            item.toolKind === "mcp" ? item.tool : undefined,
            running,
            failed,
          ),
          status: stepStatus,
          icon: "tool",
        });
        if (running) stage = "running_command";
      } else if (item.toolKind === "command") {
        if (item.command) commands.push(item.command);
        steps.push({
          id: item.id,
          label: running ? "명령 실행 중" : failed ? "명령 실패" : "명령 실행함",
          status: stepStatus,
          icon: "command",
        });
        if (running) stage = "running_command";
      } else if (item.toolKind === "file_read") {
        files.push({ path: item.path });
        steps.push({
          id: item.id,
          label: running ? "파일 읽는 중" : failed ? "파일 읽기 실패" : "파일 읽음",
          detail: item.path,
          status: stepStatus,
          icon: "file",
        });
        if (running) stage = "reading";
      } else if (item.toolKind === "file_edit") {
        const firstPath = item.changes[0]?.path;
        for (const change of item.changes) {
          files.push({ path: change.path });
        }
        steps.push({
          id: item.id,
          label: running
            ? "파일 고치는 중"
            : failed
              ? "파일 수정 실패"
              : `파일 ${item.changes.length || 1}개 고침`,
          detail: firstPath,
          status: stepStatus,
          icon: "file",
        });
        if (running) stage = "reading";
      } else {
        const label =
          item.toolKind === "search"
            ? running
              ? "코드 찾는 중"
              : "코드 찾음"
            : item.toolKind === "web"
              ? running
                ? "웹 문서 확인 중"
                : "웹 문서 확인함"
              : running
                ? "도구 실행 중"
                : "도구 실행함";
        const detail =
          item.toolKind === "search"
            ? item.query
            : item.toolKind === "web"
              ? (item.url ?? item.query)
              : undefined;
        steps.push({
          id: item.id,
          label,
          detail,
          status: stepStatus,
          icon: "tool",
        });
        if (running) stage = "running_command";
      }
    } else if (item.kind === "subagent") {
      subtasks.push(item);
      if (entry.createdAt) {
        subtaskStartedAt[item.id] = entry.createdAt;
      }
    } else if (item.kind === "assistant_message" && item.status === "in_progress") {
      stage = "writing";
    }
  }

  if (steps.length === 0) {
    steps.push({
      id: `${turn.id}:think`,
      label: "무엇을 할지 고르는 중",
      status: stage === "writing" ? "done" : "running",
      icon: "think",
    });
  }

  const compactSteps: WorkingStep[] = [];
  for (const step of steps) {
    const prev = compactSteps.at(-1);
    if (
      prev &&
      prev.label === step.label &&
      prev.status === step.status &&
      prev.icon === step.icon
    ) {
      compactSteps[compactSteps.length - 1] = step;
    } else {
      compactSteps.push(step);
    }
  }

  const details: WorkingDetails | null =
    commands.length > 0 || files.length > 0
      ? {
          ...(commands.length > 0 ? { commands } : {}),
          ...(files.length > 0 ? { files } : {}),
        }
      : null;

  return {
    stage,
    steps: compactSteps.slice(-3),
    details,
    lastActivityAt,
    subtasks,
    subtaskStartedAt,
  };
}
