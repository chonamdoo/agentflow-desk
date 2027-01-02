import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Hourglass,
  Pencil,
  Play,
  ShieldAlert,
  X,
} from "lucide-react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { formatVisibleApprovalText } from "@/lib/invisible-chars";
import { cn } from "@/lib/utils";

export interface ApprovalWarningReason {
  readonly kind: "security" | "invisible_chars";
  readonly label: string;
  readonly summary: string;
  readonly rawText?: string;
  readonly invisibleCount?: number;
  readonly testId?: string;
}

export function buildApprovalWarningReasons(input: {
  readonly securityWarning?: string | null;
  readonly invisibleCount?: number;
  readonly securityLabel: string;
  readonly lang: "ko" | "en";
  readonly compact?: boolean;
  readonly securityTestId?: string;
  readonly invisibleTestId?: string;
}): ApprovalWarningReason[] {
  const reasons: ApprovalWarningReason[] = [];
  const trimmedSecurity = input.securityWarning?.trim() ?? "";
  if (trimmedSecurity.length > 0) {
    reasons.push({
      kind: "security",
      label: input.securityLabel,
      summary: trimmedSecurity,
      rawText: trimmedSecurity,
      testId: input.securityTestId,
    });
  }
  const count = input.invisibleCount ?? 0;
  if (count > 0) {
    const label = input.lang === "ko" ? "숨은 문자 감지" : "Hidden characters detected";
    const summary =
      input.lang === "ko"
        ? input.compact
          ? `숨은 방향·제어 문자 ${count}개를 <U+XXXX>로 표시했어요.`
          : `숨은 방향·제어 문자 ${count}개를 <U+XXXX>로 표시했어요. 실행되는 원문과 보이는 순서를 꼭 확인하세요.`
        : input.compact
          ? `${count} hidden bidi or control characters are shown as <U+XXXX>.`
          : `${count} hidden bidi or control characters are shown as <U+XXXX>. Check the exact text and order before continuing.`;
    reasons.push({
      kind: "invisible_chars",
      label,
      summary,
      invisibleCount: count,
      testId: input.invisibleTestId,
    });
  }
  return reasons;
}

export interface NaraApprovalWarningSlotProps {
  readonly requestId: string;
  readonly reasons: readonly ApprovalWarningReason[];
  readonly compact?: boolean;
  readonly reviewLabel?: string;
  readonly expandLabel?: string;
  readonly onReview?: () => void;
  readonly testId?: string;
}

const LONG_WARNING_PREVIEW_CHARS = 180;

function isLongWarningText(text: string): boolean {
  return text.length > LONG_WARNING_PREVIEW_CHARS || text.includes("\n");
}

function summarizeWarningLine(text: string): string {
  const firstLine = text.split(/\r?\n/, 1)[0]?.trim() ?? "";
  if (firstLine.length <= LONG_WARNING_PREVIEW_CHARS) return firstLine;
  return `${firstLine.slice(0, LONG_WARNING_PREVIEW_CHARS - 1)}…`;
}

export function NaraApprovalWarningSlot({
  requestId,
  reasons,
  compact = false,
  reviewLabel,
  expandLabel = "원문 전체 보기",
  onReview,
  testId = "nara-approval-warning",
}: NaraApprovalWarningSlotProps) {
  if (reasons.length === 0) return null;
  const hasSecurity = reasons.some((reason) => reason.kind === "security");
  const totalInvisible = reasons.reduce((sum, reason) => sum + (reason.invisibleCount ?? 0), 0);

  return (
    <div
      role="alert"
      data-slot="nara-approval-warning"
      data-request-id={requestId}
      data-reason-count={reasons.length}
      data-security-warning={hasSecurity ? "true" : undefined}
      data-invisible-count={totalInvisible > 0 ? totalInvisible : undefined}
      data-testid={testId}
      className={cn(
        "flex min-w-0 max-w-full flex-col gap-[var(--s1_5u)] rounded-[var(--r-lg)] border border-[color-mix(in_srgb,var(--failed)_34%,var(--line))] bg-[color-mix(in_srgb,var(--ambs)_60%,var(--bg))] text-2xs text-[var(--fg)]",
        compact ? "px-[var(--s2_5u)] py-[var(--s1_5u)]" : "px-[var(--s2_5u)] py-[var(--s2u)]",
      )}
    >
      <div className="flex min-w-0 items-start gap-[var(--s2u)]">
        {hasSecurity ? (
          <ShieldAlert className="mt-0.5 size-4 shrink-0 text-[var(--failed)]" aria-hidden="true" />
        ) : (
          <AlertTriangle
            className="mt-0.5 size-4 shrink-0 text-[var(--failed)]"
            aria-hidden="true"
          />
        )}
        <div className="flex min-w-0 flex-1 flex-col gap-[var(--s1_5u)]">
          {reasons.map((reason, index) => {
            const visibleRaw = reason.rawText ? formatVisibleApprovalText(reason.rawText) : null;
            const visibleSummary = formatVisibleApprovalText(reason.summary);
            const expandable = Boolean(visibleRaw && !compact && isLongWarningText(visibleRaw));
            const reasonTestId = reason.testId;
            const inlineInvisible = reason.kind === "invisible_chars" && !expandable;
            return (
              <div
                key={`${reason.kind}:${reason.testId ?? reason.label}`}
                data-warning-kind={reason.kind}
                data-testid={reasonTestId}
                data-invisible-count={
                  reason.kind === "invisible_chars" ? (reason.invisibleCount ?? 0) : undefined
                }
                className={cn(
                  "min-w-0 space-y-[var(--s0_5u)]",
                  index > 0 && "border-t border-[var(--line)] pt-[var(--s1_5u)]",
                )}
              >
                {inlineInvisible ? (
                  <p
                    data-testid={reasonTestId ? `${reasonTestId}-text` : undefined}
                    className="min-w-0 leading-snug text-[var(--fg)]"
                  >
                    <span className="font-semibold text-[var(--failed)]">{reason.label}</span>
                    {" · "}
                    {visibleSummary}
                  </p>
                ) : (
                  <>
                    <div className="font-semibold text-[var(--failed)]">{reason.label}</div>
                    {compact ? (
                      <p
                        data-testid={reasonTestId ? `${reasonTestId}-text` : undefined}
                        className="min-w-0 truncate text-[var(--fg)]"
                      >
                        {summarizeWarningLine(visibleRaw ?? visibleSummary)}
                      </p>
                    ) : expandable && visibleRaw ? (
                      <div className="space-y-[var(--s1u)]">
                        <p className="min-w-0 break-words leading-relaxed text-[var(--fg)]">
                          {summarizeWarningLine(visibleRaw)}
                        </p>
                        <details data-testid={reasonTestId ? `${reasonTestId}-details` : undefined}>
                          <summary className="cursor-pointer font-medium text-[var(--needs)] select-none">
                            {expandLabel}
                          </summary>
                          <p
                            data-testid={reasonTestId ? `${reasonTestId}-text` : undefined}
                            className="mt-[var(--s1u)] min-w-0 whitespace-pre-wrap wrap-anywhere leading-relaxed text-[var(--fg)]"
                          >
                            {visibleRaw}
                          </p>
                        </details>
                      </div>
                    ) : (
                      <p
                        data-testid={reasonTestId ? `${reasonTestId}-text` : undefined}
                        className="min-w-0 whitespace-pre-wrap wrap-anywhere leading-relaxed text-[var(--fg)]"
                      >
                        {visibleRaw ?? visibleSummary}
                      </p>
                    )}
                  </>
                )}
              </div>
            );
          })}
        </div>
        {onReview && reviewLabel ? (
          <Button
            type="button"
            size="xs"
            variant="outline"
            data-testid={`${testId}-review-btn`}
            onClick={onReview}
            className="shrink-0"
          >
            {reviewLabel}
          </Button>
        ) : null}
      </div>
    </div>
  );
}

export type PmTaskRowStatusTone = "running" | "needs" | "done" | "failed" | "idle";

export interface NaraPmTaskRowSlotProps {
  readonly taskId: string;
  readonly title: string;
  readonly statusLabel: string;
  readonly statusTone: PmTaskRowStatusTone;
  readonly summary?: string | null;
  readonly metaLine?: string | null;
  readonly active?: boolean;
  readonly expanded?: boolean;
  readonly sessionId?: string | null;
  readonly detailLabel: string;
  readonly onOpenSession?: () => void;
  readonly onOpenDetail: () => void;
  readonly testId?: string;
}

function pmStatusToneClass(tone: PmTaskRowStatusTone): string {
  switch (tone) {
    case "running":
      return "border-[color-mix(in_srgb,var(--running)_35%,transparent)] bg-[color-mix(in_srgb,var(--running)_10%,transparent)] text-[var(--fg)]";
    case "needs":
      return "border-[color-mix(in_srgb,var(--needs)_40%,transparent)] bg-[color-mix(in_srgb,var(--needs)_12%,transparent)] text-[var(--needs)]";
    case "done":
      return "border-[color-mix(in_srgb,var(--done)_35%,transparent)] bg-[color-mix(in_srgb,var(--done)_10%,transparent)] text-[var(--fg2)]";
    case "failed":
      return "border-[color-mix(in_srgb,var(--failed)_40%,transparent)] bg-[color-mix(in_srgb,var(--failed)_12%,transparent)] text-[var(--failed)]";
    default:
      return "border-[var(--line)] bg-[var(--s2)] text-[var(--fg3)]";
  }
}

export function NaraPmTaskRowSlot({
  taskId,
  title,
  statusLabel,
  statusTone,
  summary,
  metaLine,
  active = false,
  expanded = false,
  sessionId,
  detailLabel,
  onOpenSession,
  onOpenDetail,
  testId,
}: NaraPmTaskRowSlotProps) {
  return (
    <div
      data-slot="nara-pm-task-row"
      data-task-id={taskId}
      data-active={active ? "true" : "false"}
      data-testid={testId}
      className={cn(
        "flex min-w-0 items-start gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s2_5u)] transition-colors hover:bg-[var(--hov)]",
        active && "bg-[var(--sel)]",
      )}
    >
      <div className="min-w-0 flex-1 space-y-1">
        <div className="flex min-w-0 items-center gap-[var(--s2u)]">
          {sessionId ? (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId }}
              data-testid={`pm-work-task-open-${taskId}`}
              aria-current={active ? "page" : undefined}
              onClick={onOpenSession}
              className="nara-focus-inset min-w-0 flex-1 truncate rounded-[var(--r-sm)] text-[length:var(--t-ui)] font-semibold text-[var(--fg)] hover:underline"
            >
              {title}
            </Link>
          ) : (
            <span className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
              {title}
            </span>
          )}
          <span
            data-slot="nara-pm-task-status"
            data-testid={`pm-work-task-status-${taskId}`}
            className={cn(
              "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-2 py-0.5 text-[length:var(--t-3xs)] font-medium",
              pmStatusToneClass(statusTone),
            )}
          >
            {statusLabel}
          </span>
        </div>
        {summary ? (
          <p className="line-clamp-1 break-words text-[length:var(--t-2xs)] text-[var(--fg2)]">
            {summary}
          </p>
        ) : null}
        {metaLine ? (
          <p className="truncate text-[length:var(--t-3xs)] text-[var(--fg3)]">{metaLine}</p>
        ) : null}
      </div>
      <button
        type="button"
        data-testid={`pm-work-task-detail-toggle-${taskId}`}
        aria-expanded={expanded}
        aria-label={detailLabel}
        onClick={onOpenDetail}
        className="nara-focus-inset inline-flex min-h-8 shrink-0 items-center gap-1 rounded-[var(--r-sm)] px-2 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] transition-colors hover:bg-[var(--s2)] hover:text-[var(--fg)] pointer-coarse:min-h-11"
      >
        <span>{detailLabel}</span>
        {expanded ? (
          <ChevronDown className="size-3.5 shrink-0" aria-hidden="true" />
        ) : (
          <ChevronRight className="size-3.5 shrink-0" aria-hidden="true" />
        )}
      </button>
    </div>
  );
}

export interface ConfirmModalItem {
  readonly id: string;
  readonly label: string;
  readonly stateLabel?: string;
}

export interface NaraConfirmModalSlotProps {
  readonly open: boolean;
  readonly title: string;
  readonly subject?: string | null;
  readonly description: string;
  readonly noticeTone?: "warning" | "failed" | "info";
  readonly noticeHeading?: string | null;
  readonly noticeItems?: readonly ConfirmModalItem[];
  readonly retainedNote?: string | null;
  readonly errorMessage?: string | null;
  readonly statusMessage?: string | null;
  readonly cancelLabel: string;
  readonly confirmLabel: string;
  readonly cancelDisabled?: boolean;
  readonly confirmDisabled?: boolean;
  readonly onCancel: () => void;
  readonly onConfirm: () => void;
  readonly onOpenChange?: (open: boolean) => void;
  readonly testId?: string;
  readonly noticeTestId?: string;
  readonly confirmTestId?: string;
}

export function NaraConfirmModalSlot({
  open,
  title,
  subject,
  description,
  noticeTone = "warning",
  noticeHeading,
  noticeItems,
  retainedNote,
  errorMessage,
  statusMessage,
  cancelLabel,
  confirmLabel,
  cancelDisabled = false,
  confirmDisabled = false,
  onCancel,
  onConfirm,
  onOpenChange,
  testId,
  noticeTestId,
  confirmTestId,
}: NaraConfirmModalSlotProps) {
  return (
    <AlertDialog
      open={open}
      onOpenChange={(next) => {
        if (!next && cancelDisabled) return;
        onOpenChange?.(next);
        if (!next) onCancel();
      }}
    >
      <AlertDialogContent
        data-slot="nara-confirm-modal"
        data-testid={testId}
        className="border border-[var(--line)] bg-[var(--popover)] text-[var(--popover-foreground)]"
      >
        <AlertDialogHeader>
          <AlertDialogTitle className="text-[var(--fg)]">{title}</AlertDialogTitle>
          <AlertDialogDescription className="text-[var(--fg2)]">
            {subject ? (
              <strong className="mb-1 block line-clamp-2 wrap-anywhere font-semibold text-[var(--fg)]">
                {subject}
              </strong>
            ) : null}
            <span>{description}</span>
          </AlertDialogDescription>
        </AlertDialogHeader>
        {noticeHeading || (noticeItems && noticeItems.length > 0) ? (
          <div
            role="status"
            data-testid={noticeTestId}
            className="space-y-1.5 border-t border-[var(--line)] pt-3 text-[length:var(--t-2xs)]"
          >
            {noticeHeading ? (
              <p
                className={cn(
                  "font-medium",
                  noticeTone === "failed"
                    ? "text-[var(--failed)]"
                    : noticeTone === "warning"
                      ? "text-[var(--amb)]"
                      : "text-[var(--fg)]",
                )}
              >
                {noticeHeading}
              </p>
            ) : null}
            {noticeItems && noticeItems.length > 0 ? (
              <ul className="space-y-1 pl-4 list-disc text-[var(--fg)]">
                {noticeItems.map((entry) => (
                  <li key={entry.id} className="break-words">
                    <span className="font-medium text-[var(--fg)]">{entry.label}</span>
                    {entry.stateLabel ? (
                      <span className="ml-1.5 text-[var(--fg2)]">({entry.stateLabel})</span>
                    ) : null}
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : null}
        {retainedNote ? (
          <p className="border-t border-[var(--line)] pt-2.5 text-[length:var(--t-2xs)] text-[var(--fg2)]">
            {retainedNote}
          </p>
        ) : null}
        {errorMessage ? (
          <p role="alert" className="text-[length:var(--t-2xs)] font-medium text-[var(--failed)]">
            {errorMessage}
          </p>
        ) : statusMessage ? (
          <p role="status" className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
            {statusMessage}
          </p>
        ) : null}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={cancelDisabled} onClick={onCancel}>
            {cancelLabel}
          </AlertDialogCancel>
          <AlertDialogAction
            data-testid={
              confirmTestId === "confirm-permanent-delete-btn"
                ? "confirm-permanent-delete-btn"
                : confirmTestId
            }
            disabled={confirmDisabled}
            onClick={(event) => {
              event.preventDefault();
              onConfirm();
            }}
          >
            {confirmLabel}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

export interface NaraThreadScheduleRowSlotProps {
  readonly scheduleId: string;
  readonly name: string;
  readonly summary: string;
  readonly stateLabel: string;
  readonly enabled: boolean;
  readonly expanded?: boolean;
  readonly canEdit?: boolean;
  readonly canRun?: boolean;
  readonly canToggle?: boolean;
  readonly locked?: boolean;
  readonly busy?: boolean;
  readonly editLabel: string;
  readonly runLabel: string;
  readonly toggleLabel: string;
  readonly statusMessage?: string | null;
  readonly statusTone?: "info" | "warning" | "failed";
  readonly onToggleExpand: () => void;
  readonly onEdit: () => void;
  readonly onRunNow: () => void;
  readonly onToggleEnabled: () => void;
  readonly testId?: string;
  readonly stateTestId?: string;
}

export function NaraThreadScheduleRowSlot({
  scheduleId,
  name,
  summary,
  stateLabel,
  enabled,
  expanded = false,
  canEdit = true,
  canRun = true,
  canToggle = true,
  locked = false,
  busy = false,
  editLabel,
  runLabel,
  toggleLabel,
  statusMessage,
  statusTone = "info",
  onToggleExpand,
  onEdit,
  onRunNow,
  onToggleEnabled,
  testId,
  stateTestId,
}: NaraThreadScheduleRowSlotProps) {
  const disabled = locked || busy;
  return (
    <div
      data-slot="nara-thread-schedule-row"
      data-schedule-id={scheduleId}
      data-testid={testId ?? `session-schedule-item-${scheduleId}`}
      className="flex flex-col gap-1 py-2.5"
    >
      <div className="flex min-w-0 items-center gap-2">
        <button
          type="button"
          aria-expanded={expanded}
          title={name}
          data-testid={`session-schedule-expand-${scheduleId}`}
          onClick={onToggleExpand}
          className="nara-focus-inset flex min-w-0 flex-1 flex-col rounded-[var(--r-sm)] px-1 py-0.5 text-left transition-colors hover:bg-[var(--hov)]"
        >
          <span className="truncate text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
            {name}
          </span>
          <span className="flex min-w-0 items-center gap-1.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
            <span className="truncate tabular-nums">{summary}</span>
            <span aria-hidden="true">·</span>
            <span
              data-testid={stateTestId ?? `session-schedule-state-${scheduleId}`}
              className="shrink-0 text-[var(--fg2)]"
            >
              {stateLabel}
            </span>
          </span>
        </button>
        <div className="flex shrink-0 items-center gap-1">
          {canEdit ? (
            <button
              type="button"
              disabled={disabled}
              aria-label={`${name} · ${editLabel}`}
              title={editLabel}
              data-testid={`session-schedule-edit-${scheduleId}`}
              onClick={onEdit}
              className="nara-focus-inset grid size-8 place-items-center rounded-[var(--r-sm)] text-[var(--fg3)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-40 pointer-coarse:size-11"
            >
              <Pencil className="size-3.5" aria-hidden="true" />
            </button>
          ) : null}
          {canRun ? (
            <button
              type="button"
              disabled={disabled}
              aria-label={`${name} · ${runLabel}`}
              title={runLabel}
              data-testid={`session-schedule-run-${scheduleId}`}
              onClick={onRunNow}
              className="nara-focus-inset grid size-8 place-items-center rounded-[var(--r-sm)] text-[var(--fg3)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-40 pointer-coarse:size-11"
            >
              <Play className="size-3.5" aria-hidden="true" />
            </button>
          ) : null}
          {canToggle ? (
            <Switch
              size="list"
              checked={enabled}
              disabled={disabled}
              aria-label={`${name} · ${toggleLabel}`}
              data-testid={`session-schedule-toggle-${scheduleId}`}
              onCheckedChange={() => onToggleEnabled()}
            />
          ) : null}
        </div>
      </div>
      {statusMessage ? (
        <p
          role="status"
          className={cn(
            "px-1 text-[length:var(--t-2xs)]",
            statusTone === "failed"
              ? "text-[var(--failed)]"
              : statusTone === "warning"
                ? "text-[var(--amb)]"
                : "text-[var(--fg2)]",
          )}
        >
          {statusMessage}
        </p>
      ) : null}
    </div>
  );
}

export interface AttentionToastNotifyOffer {
  readonly prompt: string;
  readonly acceptLabel: string;
  readonly declineLabel: string;
  readonly onAccept: () => void;
  readonly onDecline: () => void;
}

export interface NaraAttentionToastSlotProps {
  readonly targetId: string;
  readonly heading: string;
  readonly title: string;
  readonly warningSummary?: string | null;
  readonly openLabel: string;
  readonly dismissLabel: string;
  readonly onOpen: () => void;
  readonly onDismiss: () => void;
  readonly notifyOffer?: AttentionToastNotifyOffer | null;
  readonly notifyStatusText?: string | null;
  readonly testId?: string;
}

export function NaraAttentionToastSlot({
  targetId,
  heading,
  title,
  warningSummary,
  openLabel,
  dismissLabel,
  onOpen,
  onDismiss,
  notifyOffer,
  notifyStatusText,
  testId = "attention-toast",
}: NaraAttentionToastSlotProps) {
  return (
    <div
      data-slot="nara-attention-toast"
      data-testid={testId}
      data-item-id={targetId}
      className="flex w-(--width) max-w-[calc(100vw-var(--s7u))] flex-col gap-2 rounded-[var(--r-lg,12px)] border border-[color-mix(in_srgb,var(--needs)_36%,var(--line))] bg-[var(--popover)] p-3 text-[var(--popover-foreground)] shadow-[var(--lift-3)]"
    >
      <div className="flex items-center gap-[var(--s2u)]">
        <span className="flex size-7 shrink-0 items-center justify-center rounded-full bg-[color-mix(in_srgb,var(--needs)_14%,transparent)] text-[var(--needs)]">
          <Hourglass className="size-3.5" aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
            {heading}
          </div>
          <div className="truncate text-2xs text-[var(--fg2)]">
            {formatVisibleApprovalText(title)}
          </div>
          {warningSummary ? (
            <div
              data-testid="attention-toast-warning-summary"
              className="mt-0.5 truncate text-2xs font-medium text-[var(--failed)]"
            >
              {formatVisibleApprovalText(warningSummary)}
            </div>
          ) : null}
        </div>
        <Button
          size="sm"
          data-testid="attention-toast-open-btn"
          className="min-h-9 shrink-0 pointer-coarse:min-h-11"
          onClick={onOpen}
        >
          {openLabel}
        </Button>
        <Button
          size="icon-xs"
          variant="ghost"
          data-testid="attention-toast-dismiss-btn"
          aria-label={dismissLabel}
          className="size-8 shrink-0 text-[var(--fg3)] pointer-coarse:size-11"
          onClick={onDismiss}
        >
          <X className="size-3.5" aria-hidden="true" />
        </Button>
      </div>
      {notifyOffer ? (
        <div className="flex items-center gap-2 border-t border-[var(--line)] pt-2">
          <span className="min-w-0 flex-1 truncate text-2xs text-[var(--fg2)]">
            {notifyOffer.prompt}
          </span>
          <Button size="xs" variant="outline" onClick={notifyOffer.onAccept}>
            {notifyOffer.acceptLabel}
          </Button>
          <Button size="xs" variant="ghost" onClick={notifyOffer.onDecline}>
            {notifyOffer.declineLabel}
          </Button>
        </div>
      ) : null}
      {notifyStatusText ? (
        <div className="border-t border-[var(--line)] pt-2 text-2xs text-[var(--fg2)]">
          {notifyStatusText}
        </div>
      ) : null}
    </div>
  );
}
