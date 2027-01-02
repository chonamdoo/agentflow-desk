import type {
  ApprovalDecision,
  ItemOf,
  SessionToolApprovalRecord,
  Snapshot,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useRouter } from "@tanstack/react-router";
import {
  AlertTriangle,
  Check,
  MessageSquarePlus,
  ShieldAlert,
  ShieldCheck,
  ShieldX,
} from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { useNow } from "@/components/factory-view/hooks";
import {
  ApprovalFileEvidenceList,
  type ApprovalLifecyclePhase,
  approvalPhaseLabel,
  buildApprovalScopeKey,
  extractApprovalEvidence,
} from "@/components/inbox/approval-review-model";
import { buildApprovalWarningReasons, NaraApprovalWarningSlot } from "@/components/nara";
import { AskCardActions, AskCardHeader, AskCardSurface } from "@/components/nara/nara-ask";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { snapshotKey } from "@/lib/queries";
import { isUnknownTool, normalizeSecurityWarning } from "@/lib/tool-approvals";
import { cn } from "@/lib/utils";
import { useWriteBlockedReason } from "@/lib/view-only";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { PlanApprovalCard } from "./plan-approval-card";

const actionLabel: Record<ItemOf<"approval_request">["action"], string> = {
  command: "Command",
  file_change: "File change",
  outside_worktree: "Outside the worktree",
  network: "Network access",
  git_destructive: "Destructive git",
  secrets: "Secrets access",
  tool: "Tool",
  plan: "Plan",
  other: "Action",
};

const CLOSED_LABELS: ReadonlyMap<string, MessageKey> = new Map([
  ["expired", "approval.expired"],
  ["target_changed", "approval.targetChanged"],
  ["provider_timeout", "approval.providerTimedOut"],
  ["tool_ended", "approval.toolEnded"],
]);

const revisionDraftsByScope = new Map<string, string>();

function ApprovalTimeLeft({ expiresAt }: { readonly expiresAt: string }) {
  const { t } = useI18n();
  const seconds = Math.ceil((Date.parse(expiresAt) - useNow(1_000)) / 1_000);
  if (!(seconds > 0)) return null;
  return (
    <span
      data-testid="approval-time-left"
      className="text-3xs font-medium text-[var(--fg3)] tabular-nums"
    >
      {seconds < 60
        ? t("approval.secondsLeft", { seconds })
        : t("approval.minutesLeft", { minutes: Math.floor(seconds / 60) })}
    </span>
  );
}

export function ApprovalCard({
  item,
  sessionId,
  compact = false,
  plan,
  showPlanBody = false,
  scopeRevision,
  confirmedFileVersion,
  approvalId,
  actionHash,
  toolApproval,
  disconnected,
  requireConfirmDialog = false,
  onOpenDetail,
  onRevisionDraftReady,
  onDecide,
}: {
  item: ItemOf<"approval_request">;
  sessionId: string;
  compact?: boolean;
  plan?: string;
  showPlanBody?: boolean;
  scopeRevision?: string | number | null;
  confirmedFileVersion?: string | number | null;
  approvalId?: string;
  actionHash?: string | null;
  toolApproval?: SessionToolApprovalRecord;
  disconnected?: boolean;
  requireConfirmDialog?: boolean;
  onOpenDetail?: () => void;
  onRevisionDraftReady?: (sessionId: string) => void;
  onDecide?: (decision: ApprovalDecision) => Promise<unknown>;
}) {
  if (item.action === "plan") {
    return (
      <PlanApprovalCard
        item={item}
        sessionId={sessionId}
        compact={compact}
        plan={plan}
        showPlanBody={showPlanBody}
        disconnected={disconnected}
      />
    );
  }
  return (
    <ActionApprovalCard
      item={item}
      sessionId={sessionId}
      compact={compact}
      scopeRevision={scopeRevision}
      confirmedFileVersion={confirmedFileVersion}
      approvalId={approvalId}
      actionHash={actionHash}
      toolApproval={toolApproval}
      disconnected={disconnected}
      requireConfirmDialog={requireConfirmDialog}
      onOpenDetail={onOpenDetail}
      onRevisionDraftReady={onRevisionDraftReady}
      onDecide={onDecide}
    />
  );
}

function ActionApprovalCard({
  item,
  sessionId,
  compact,
  scopeRevision,
  confirmedFileVersion,
  approvalId,
  actionHash,
  toolApproval,
  disconnected: disconnectedProp,
  requireConfirmDialog,
  onOpenDetail,
  onRevisionDraftReady,
  onDecide,
}: {
  item: ItemOf<"approval_request">;
  sessionId: string;
  compact: boolean;
  scopeRevision?: string | number | null;
  confirmedFileVersion?: string | number | null;
  approvalId?: string;
  actionHash?: string | null;
  toolApproval?: SessionToolApprovalRecord;
  disconnected?: boolean;
  requireConfirmDialog: boolean;
  onOpenDetail?: () => void;
  onRevisionDraftReady?: (sessionId: string) => void;
  onDecide?: (decision: ApprovalDecision) => Promise<unknown>;
}) {
  const client = useClient();
  const router = useRouter({ warn: false });
  const { lang, t } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const queryClient = useQueryClient();
  const cachedSnapshot = queryClient.getQueryData<Snapshot>(snapshotKey);
  const session = cachedSnapshot?.sessions.find((s) => s.id === sessionId);
  const project = session?.projectId
    ? cachedSnapshot?.projects.find((p) => p.id === session.projectId)
    : undefined;
  const connDisconnected = useConnectionStore((s) => s.disconnected);
  const writeBlockedReason = useWriteBlockedReason(disconnectedProp);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const disconnected = disconnectedProp ?? connDisconnected;

  const scopeKey = buildApprovalScopeKey({
    hostInstanceId,
    accountId: session?.accountId ?? null,
    projectId: session?.projectId ?? null,
    sessionId,
    requestId: item.requestId,
    revision: scopeRevision,
  });

  const [syncedScopeKey, setSyncedScopeKey] = useState(scopeKey);
  const [revisionNote, setRevisionNote] = useState(() => revisionDraftsByScope.get(scopeKey) ?? "");
  const [draftHandoffNotice, setDraftHandoffNotice] = useState<string | null>(null);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [lifecyclePhase, setLifecyclePhase] = useState<ApprovalLifecyclePhase>("received");
  const inFlightRef = useRef(false);
  const approveTriggerRef = useRef<HTMLButtonElement | null>(null);

  if (syncedScopeKey !== scopeKey) {
    setSyncedScopeKey(scopeKey);
    setRevisionNote(revisionDraftsByScope.get(scopeKey) ?? "");
    setDraftHandoffNotice(null);
    setConfirmOpen(false);
    setLifecyclePhase("received");
  }

  const pending = item.status === "in_progress";
  const evidence = extractApprovalEvidence(item, {
    session,
    projectName: project?.name ?? null,
    confirmedFileVersion,
    actionHash,
    toolApproval,
    disconnected,
  });
  const securityWarning = normalizeSecurityWarning(
    toolApproval?.securityWarning ?? item.securityWarning,
  );
  const needsConfirmDialog =
    requireConfirmDialog ||
    item.action === "file_change" ||
    item.action === "outside_worktree" ||
    Boolean(securityWarning) ||
    (toolApproval !== undefined && isUnknownTool(toolApproval));

  const decide = useMutation({
    mutationFn: (vars: {
      readonly decision: ApprovalDecision;
      readonly targetSessionId: string;
      readonly targetRequestId: string;
    }) =>
      onDecide
        ? onDecide(vars.decision)
        : client.respond(vars.targetSessionId, vars.targetRequestId, {
            kind: "approval",
            decision: vars.decision,
          }),
    onSuccess: (_data, vars) => {
      const nextStatus = vars.decision === "deny" ? "dismissed" : "resolved";
      setLifecyclePhase(vars.decision === "deny" ? "denied" : "approved");
      setConfirmOpen(false);
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s
          ? {
              ...s,
              inbox: s.inbox.map((entry) =>
                entry.sessionId === vars.targetSessionId &&
                entry.requestId === vars.targetRequestId &&
                entry.status === "open"
                  ? { ...entry, status: nextStatus }
                  : entry,
              ),
            }
          : s,
      );
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", vars.targetSessionId] });
    },
    onError: (e, vars) => {
      setLifecyclePhase("stale_resync");
      setConfirmOpen(false);
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", vars.targetSessionId] });
      toast.error(t("approval.sendFailed"), { description: e.message });
    },
    onSettled: () => {
      inFlightRef.current = false;
    },
  });

  const toolArgs = inspectToolArguments(item);
  const argsBlockedReason =
    toolArgs.kind === "unreadable" ? t("approval.argsUnavailableBlock") : null;
  const effectiveBlockedReason = evidence.approvalBlockedReason ?? argsBlockedReason;

  const submitDecision = (decision: ApprovalDecision) => {
    if (inFlightRef.current || decide.isPending || decide.isSuccess) return;
    if (writeBlockedReason) return;
    if (decision === "allow_session" && securityWarning) return;
    if (decision !== "deny" && effectiveBlockedReason) return;
    inFlightRef.current = true;
    decide.mutate({
      decision,
      targetSessionId: sessionId,
      targetRequestId: item.requestId,
    });
  };

  const handleRevisionNoteChange = (next: string) => {
    revisionDraftsByScope.set(scopeKey, next);
    setRevisionNote(next);
    setDraftHandoffNotice(null);
  };

  const handleApplyRevisionDraft = () => {
    const trimmed = revisionNote.trim();
    if (!trimmed) return;
    const composer = useComposerStore.getState();
    const existing = composer.drafts[sessionId]?.text ?? "";
    const draftLine = `[수정 요청 · ${item.requestId}] ${trimmed}`;
    const separator = existing && !existing.endsWith("\n") ? "\n" : "";
    composer.setText(sessionId, existing + separator + draftLine);
    composer.requestPendingFocus(sessionId, "approval_revision");
    setDraftHandoffNotice(
      "수정 제안을 원래 대화 입력창 초안에 채웠습니다. 자동 거절·즉시 전송되지 않으니 직접 확인 후 전송하세요.",
    );
    onRevisionDraftReady?.(sessionId);
  };

  if (!pending) {
    const denied = item.decision === "deny" || item.status === "declined";
    const allowed = item.decision === "allow_once" || item.decision === "allow_session";
    const closedLabel =
      item.status === "declined" ? undefined : CLOSED_LABELS.get(item.reason ?? "");
    const Icon = allowed ? ShieldCheck : ShieldX;
    return (
      <div
        data-testid={`approval-card-settled-${item.requestId}`}
        data-approval-id={approvalId}
        className="flex flex-col gap-[var(--s2u)] rounded-lg bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-ui)] text-[var(--fg3,var(--muted-foreground))]"
      >
        <div className="flex w-full min-w-0 items-center gap-[var(--s2u)]">
          <Icon
            className={cn(
              "size-4 shrink-0",
              denied
                ? "text-[var(--failed,var(--status-failed))]"
                : allowed
                  ? "text-[var(--done,var(--status-done))]"
                  : "text-[var(--fg3,var(--muted-foreground))]",
            )}
          />
          <span className="min-w-0 truncate">{formatVisibleApprovalText(item.title)}</span>
          <span className="ml-auto shrink-0 text-2xs">
            {item.decision === "allow_once"
              ? t("approval.approvedOnce")
              : item.decision === "allow_session"
                ? t("approval.alwaysAllowedSession")
                : closedLabel
                  ? t(closedLabel, { provider: session?.provider ?? "CLI" })
                  : item.decision === "deny"
                    ? t("approval.denied")
                    : t("approval.cancelled")}
            {item.decidedBy && item.decidedBy !== "user"
              ? ` ${t("approval.decidedBy", { actor: item.decidedBy })}`
              : ""}
          </span>
        </div>
        <NaraApprovalWarningSlot
          requestId={item.requestId}
          reasons={buildApprovalWarningReasons({
            securityWarning,
            securityLabel: t("approval.securityWarningLabel"),
            lang: lang === "ko" ? "ko" : "en",
            compact: true,
            securityTestId: "approval-settled-security-warning",
          })}
          compact
          testId="approval-settled-security-warning-slot"
        />
      </div>
    );
  }

  const busy = decide.isPending || decide.isSuccess;
  const blockedReason = writeBlockedReason ?? effectiveBlockedReason;
  const approveDisabled = busy || Boolean(blockedReason);
  const denyDisabled = busy || Boolean(writeBlockedReason);
  const visibleTitle = formatVisibleApprovalText(item.title);
  const visibleOriginalRequest = evidence.originalRequest
    ? formatVisibleApprovalText(evidence.originalRequest)
    : null;
  const visibleReason = item.reason ? formatVisibleApprovalText(item.reason) : null;
  const visibleCommand = item.command ? formatVisibleApprovalText(item.command) : null;
  const visibleUrl = item.url ? formatVisibleApprovalText(item.url) : null;
  const visibleCwd = item.cwd ? formatVisibleApprovalText(item.cwd) : null;
  const visibleToolName = formatVisibleApprovalText(item.toolName ?? item.title);
  const fileEvidenceStrings = evidence.files.flatMap((file) => [
    file.path,
    ...file.changes.flatMap((c) => [
      c.before,
      c.after,
      c.diff,
      ...(c.given ?? []).flatMap((g) => [g.name, g.text]),
    ]),
  ]);
  const mainAlreadyCounted = new Set(
    [item.command, item.url, item.cwd, ...fileEvidenceStrings].filter(
      (value): value is string => typeof value === "string" && value.length > 0,
    ),
  );
  const mainToolInputStrings =
    toolArgs.kind === "present"
      ? extractUniqueToolInputStrings(item.toolInput, mainAlreadyCounted)
      : [];
  const invisibleCharCount = countInvisibleControlChars([
    item.title,
    securityWarning,
    evidence.originalRequest,
    !compact ? item.reason : null,
    item.command,
    item.url,
    item.cwd,
    ...fileEvidenceStrings,
    ...mainToolInputStrings,
  ]);
  const confirmCommand = toolArgs.kind === "not_applicable" ? item.command : null;
  const confirmAlreadyCounted = new Set(
    [confirmCommand, item.cwd, ...fileEvidenceStrings].filter(
      (value): value is string => typeof value === "string" && value.length > 0,
    ),
  );
  const confirmToolInputStrings =
    toolArgs.kind === "present"
      ? extractUniqueToolInputStrings(item.toolInput, confirmAlreadyCounted)
      : [];
  const confirmInvisibleCharCount = countInvisibleControlChars([
    item.toolName ?? item.title,
    securityWarning,
    confirmCommand,
    item.cwd,
    ...fileEvidenceStrings,
    ...confirmToolInputStrings,
  ]);

  const mainWarningReasons = buildApprovalWarningReasons({
    securityWarning,
    invisibleCount: invisibleCharCount,
    securityLabel: t("approval.securityWarningLabel"),
    lang: locale,
    compact,
    securityTestId: "approval-security-warning",
    invisibleTestId: "approval-invisible-chars-warning",
  });
  const confirmWarningReasons = buildApprovalWarningReasons({
    securityWarning,
    invisibleCount: confirmInvisibleCharCount,
    securityLabel: t("approval.securityWarningLabel"),
    lang: locale,
    securityTestId: "approval-confirm-security-warning",
    invisibleTestId: "approval-confirm-invisible-chars-warning",
  });

  return (
    <AskCardSurface
      state="waiting"
      data-testid={`approval-card-${item.requestId}`}
      data-approval-id={approvalId}
      className="ds-card-enter min-w-0 max-w-full"
    >
      <AskCardHeader>
        <ShieldAlert className="size-4 text-[var(--needs)]" />
        <span className="text-2xs font-semibold tracking-wider text-[var(--needs)] uppercase">
          {t("approval.needed")}
        </span>
        <span
          data-testid="approval-lifecycle-phase"
          className="rounded-[var(--r-pill)] bg-[var(--hov)] px-[var(--s2u)] py-[var(--s1u)] text-3xs font-medium text-[var(--fg2)]"
        >
          {approvalPhaseLabel(lifecyclePhase)}
        </span>
        <span className="ml-auto rounded-[var(--r-pill)] bg-[var(--hov)] px-[var(--s2u)] py-[var(--s1u)] text-3xs font-medium text-[var(--needs)]">
          {actionLabel[item.action]}
        </span>
        {toolApproval ? <ApprovalTimeLeft expiresAt={toolApproval.expiresAt} /> : null}
      </AskCardHeader>

      <div className="flex min-w-0 flex-col gap-[var(--s3u)] px-[var(--s3_5u)] py-[var(--s3_5u)] wrap-break-word">
        <p className="text-[length:var(--t-body)] font-medium text-[var(--fg,var(--foreground))]">
          {visibleTitle}
        </p>

        <NaraApprovalWarningSlot
          requestId={item.requestId}
          reasons={mainWarningReasons}
          compact={compact}
          testId="approval-unified-warning"
        />

        {visibleOriginalRequest || evidence.executor || evidence.projectName ? (
          <dl
            data-testid="approval-provenance-meta"
            className="grid min-w-0 grid-cols-1 gap-[var(--s1_5u)] rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg2,var(--foreground))]"
          >
            {visibleOriginalRequest ? (
              <div className="flex flex-wrap gap-[var(--s1_5u)]">
                <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">
                  원래 요청
                </dt>
                <dd
                  data-testid="approval-original-request"
                  className="scroll-thin max-h-24 min-w-0 overflow-auto whitespace-pre-wrap break-words"
                >
                  {visibleOriginalRequest}
                </dd>
              </div>
            ) : null}
            <div className="flex min-w-0 flex-wrap gap-x-[var(--s3u)] gap-y-[var(--s1_5u)]">
              {evidence.executor ? (
                <div className="flex min-w-0 flex-wrap gap-x-[var(--s1_5u)]">
                  <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">
                    실행 주체
                  </dt>
                  <dd className="min-w-0 break-all font-mono">{evidence.executor}</dd>
                </div>
              ) : null}
              {evidence.projectName ? (
                <div className="flex min-w-0 flex-wrap gap-x-[var(--s1_5u)]">
                  <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">
                    프로젝트
                  </dt>
                  <dd className="min-w-0 break-words">{evidence.projectName}</dd>
                </div>
              ) : null}
              <div className="flex min-w-0 flex-wrap gap-x-[var(--s1_5u)]">
                <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">요청 ID</dt>
                <dd className="min-w-0 break-all font-mono">{item.requestId}</dd>
              </div>
            </div>
          </dl>
        ) : null}

        {visibleReason && !compact ? (
          <p className="text-[length:var(--t-ui)] leading-relaxed text-[var(--fg3,var(--muted-foreground))]">
            {visibleReason}
          </p>
        ) : null}

        {evidence.scopeMismatchNotice ? (
          <div
            data-testid="approval-scope-mismatch-notice"
            className="flex items-start gap-[var(--s2u)] rounded-lg bg-[color-mix(in_oklch,var(--needs)_10%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg,var(--foreground))]"
          >
            <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--needs,var(--status-waiting))]" />
            <span>{evidence.scopeMismatchNotice}</span>
          </div>
        ) : null}

        {visibleCommand ? (
          <pre
            data-testid="approval-command"
            className="max-w-full shrink-0 overflow-x-auto rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] font-mono text-2xs text-[var(--fg,var(--foreground))]/90 scroll-thin"
          >
            <span className="text-[var(--fg4,var(--muted-foreground))] select-none">$ </span>
            {visibleCommand}
          </pre>
        ) : null}

        {evidence.files.length > 0 ? <ApprovalFileEvidenceList files={evidence.files} /> : null}

        {item.url && visibleUrl ? (
          <a
            href={item.url}
            target="_blank"
            rel="noopener noreferrer"
            className="block truncate font-mono text-2xs text-[var(--human)] underline-offset-2 hover:underline"
          >
            {visibleUrl}
          </a>
        ) : null}

        <ToolApprovalArguments
          args={toolArgs}
          expanded={evidence.hasUnusedArguments}
          hasUnused={evidence.hasUnusedArguments}
          sessionId={sessionId}
          hasRouter={Boolean(router)}
          onOpenDetail={onOpenDetail}
          t={t}
        />

        {visibleCwd ? (
          <div
            data-testid="approval-cwd"
            className="min-w-0 max-w-full break-all font-mono text-3xs text-muted-foreground/80"
          >
            <span className="font-sans font-semibold">{t("approval.cwdLabel")}: </span>
            {visibleCwd}
          </div>
        ) : null}

        {blockedReason ? (
          <div
            role="status"
            data-testid="approval-blocked-reason"
            className="rounded-lg bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--failed,var(--status-failed))]"
          >
            {blockedReason}
          </div>
        ) : null}

        <AskCardActions className="mt-[var(--s1u)]">
          {item.options.includes("allow_once") ? (
            <Button
              ref={approveTriggerRef}
              size="sm"
              disabled={approveDisabled}
              data-testid="approval-allow-once-btn"
              className="nara-focus-inset bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => {
                if (needsConfirmDialog) {
                  setConfirmOpen(true);
                } else {
                  submitDecision("allow_once");
                }
              }}
            >
              <Check />{" "}
              {needsConfirmDialog ? t("approval.approveOnceConfirm") : t("approval.approve")}
            </Button>
          ) : null}
          {!securityWarning && item.options.includes("allow_session") ? (
            <Button
              size="sm"
              variant="outline"
              disabled={approveDisabled}
              onClick={() => submitDecision("allow_session")}
            >
              {t("approval.alwaysAllowSession")}
            </Button>
          ) : null}
          {item.options.includes("deny") ? (
            <Button
              size="sm"
              variant="ghost"
              disabled={denyDisabled}
              data-testid="approval-deny-btn"
              className="text-muted-foreground hover:text-status-failed"
              onClick={() => submitDecision("deny")}
            >
              {t("approval.deny")}
            </Button>
          ) : null}
        </AskCardActions>

        {!compact ? (
          <div
            data-testid="approval-revision-box"
            className="flex flex-col gap-[var(--s2u)] rounded-lg bg-[var(--sunk)] p-[var(--s3u)]"
          >
            <div className="flex flex-col gap-[var(--s2u)] sm:flex-row sm:items-center">
              <Input
                value={revisionNote}
                onChange={(e) => handleRevisionNoteChange(e.target.value)}
                placeholder="수정 제안을 입력하면 원래 대화 입력창 초안에만 채워집니다"
                aria-label="수정 제안 입력"
                data-testid="approval-revision-input"
                className="min-w-0 flex-1"
              />
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={!revisionNote.trim()}
                data-testid="approval-revision-fill-btn"
                onClick={handleApplyRevisionDraft}
                className="shrink-0"
              >
                <MessageSquarePlus className="size-3.5" />
                초안으로 채우기
              </Button>
            </div>
            {draftHandoffNotice ? (
              <p
                data-testid="approval-revision-handoff-notice"
                className="text-2xs text-[var(--fg2,var(--foreground))]"
              >
                {draftHandoffNotice}
              </p>
            ) : null}
            <p className="text-3xs text-[var(--fg3,var(--muted-foreground))]">
              접수 · 승인 · 적용과 완료는 분리되며, 코딩 작업 완료 판정은 run.done 기준입니다.
            </p>
          </div>
        ) : null}
      </div>

      <Dialog
        open={confirmOpen}
        onOpenChange={(nextOpen) => {
          setConfirmOpen(nextOpen);
          if (!nextOpen) {
            requestAnimationFrame(() => approveTriggerRef.current?.focus());
          }
        }}
      >
        <DialogContent data-testid="approval-confirm-dialog">
          <DialogHeader>
            <DialogTitle>이번 한 번 승인 확인</DialogTitle>
            <DialogDescription>
              요청 <code>{item.requestId}</code>에 대해 이번 한 번만 실행을 허용합니다. 승인 후 실제
              완료는 run.done으로 확인됩니다.
            </DialogDescription>
          </DialogHeader>
          <div className="min-w-0 max-w-full space-y-[var(--s2u)] overflow-hidden">
            <NaraApprovalWarningSlot
              requestId={item.requestId}
              reasons={confirmWarningReasons}
              testId="approval-confirm-unified-warning"
            />
            <div className="min-w-0 break-all text-2xs">
              <span className="font-semibold text-[var(--fg3,var(--muted-foreground))]">
                {t("approval.toolLabel")}:{" "}
              </span>
              <code data-testid="approval-confirm-tool-name" className="font-mono">
                {visibleToolName}
              </code>
            </div>
            {toolArgs.kind === "not_applicable" && visibleCommand ? (
              <pre className="max-h-40 min-w-0 max-w-full overflow-auto whitespace-pre-wrap break-all rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] font-mono text-2xs text-[var(--fg,var(--foreground))]/90 scroll-thin">
                <span className="text-[var(--fg4,var(--muted-foreground))] select-none">$ </span>
                {visibleCommand}
              </pre>
            ) : null}
            {evidence.files.length > 0 ? (
              <div
                data-testid="approval-confirm-file-evidence"
                className="scroll-thin max-h-48 min-w-0 max-w-full overflow-auto sm:max-h-80"
              >
                <ApprovalFileEvidenceList files={evidence.files} initiallyExpanded />
              </div>
            ) : null}
            <ToolApprovalArguments
              args={toolArgs}
              expanded={evidence.hasUnusedArguments || evidence.needsAllArguments}
              hasUnused={evidence.hasUnusedArguments}
              sessionId={sessionId}
              hasRouter={Boolean(router)}
              onOpenDetail={onOpenDetail}
              t={t}
            />
            {visibleCwd ? (
              <div className="min-w-0 max-w-full break-all font-mono text-3xs text-muted-foreground/80">
                <span className="font-sans font-semibold">{t("approval.cwdLabel")}: </span>
                {visibleCwd}
              </div>
            ) : null}
          </div>
          <DialogFooter className="flex flex-col gap-[var(--s3u)] sm:flex-col sm:space-x-0">
            <Button
              type="button"
              disabled={approveDisabled}
              data-testid="approval-confirm-once-btn"
              onClick={() => submitDecision("allow_once")}
              className="min-h-13 w-full rounded-none bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
            >
              이번 한 번 승인
            </Button>
            <Button
              type="button"
              variant="outline"
              data-testid="approval-confirm-cancel-btn"
              onClick={() => {
                setConfirmOpen(false);
                requestAnimationFrame(() => approveTriggerRef.current?.focus());
              }}
              className="min-h-13 w-full rounded-none"
            >
              취소
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </AskCardSurface>
  );
}

type ToolArgumentsInspection =
  | { readonly kind: "not_applicable" }
  | { readonly kind: "empty" }
  | { readonly kind: "unreadable" }
  | {
      readonly kind: "present";
      readonly summary: ReadonlyArray<{ readonly key: string; readonly value: string }>;
      readonly formattedJson: string;
      readonly previewText: string;
      readonly hidden: string | null;
      readonly collapsible: boolean;
    };

const CORE_ARG_KEYS = new Set([
  "url",
  "uri",
  "href",
  "endpoint",
  "repo",
  "repository",
  "owner",
  "project",
  "number",
  "pr",
  "pr_number",
  "pull_number",
  "issue",
  "issue_number",
  "id",
  "command",
  "cmd",
  "script",
  "shell_command",
  "file_path",
  "filepath",
  "path",
  "target_file",
  "target_path",
  "notebook_path",
  "cell_id",
  "cell_type",
  "edit_mode",
  "replace_all",
  "cwd",
]);

function extractUniqueToolInputStrings(
  value: unknown,
  alreadyCounted: ReadonlySet<string>,
): string[] {
  const out: string[] = [];
  const visit = (node: unknown) => {
    if (typeof node === "string") {
      if (node.length > 0 && !alreadyCounted.has(node)) {
        out.push(node);
      }
      return;
    }
    if (Array.isArray(node)) {
      for (const entry of node) visit(entry);
      return;
    }
    if (typeof node === "object" && node !== null) {
      for (const [key, entry] of Object.entries(node as Record<string, unknown>)) {
        if (key.length > 0 && !alreadyCounted.has(key)) {
          out.push(key);
        }
        visit(entry);
      }
    }
  };
  visit(value);
  return out;
}

function formatArgValue(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    const serialized = JSON.stringify(value);
    return serialized ?? String(value);
  } catch {
    return String(value);
  }
}

function inspectToolArguments(item: ItemOf<"approval_request">): ToolArgumentsInspection {
  const input = item.toolInput;
  const hasToolContext = item.action === "tool" || Boolean(item.toolName);
  if (input === undefined || input === null) {
    if (hasToolContext && !item.command && !item.url && !(item.paths && item.paths.length > 0)) {
      return { kind: "unreadable" };
    }
    return { kind: "not_applicable" };
  }
  let formattedJson: string;
  try {
    const serialized = JSON.stringify(input, null, 2);
    if (serialized === undefined) return { kind: "unreadable" };
    formattedJson = serialized;
  } catch {
    return { kind: "unreadable" };
  }
  if (typeof input === "object" && !Array.isArray(input)) {
    const entries = Object.entries(input as Record<string, unknown>);
    if (entries.length === 0) return { kind: "empty" };
    const core = entries.filter(([key]) => CORE_ARG_KEYS.has(key.toLowerCase()));
    const picked = core.length > 0 ? core : entries.slice(0, 4);
    const summary = picked.map(([key, value]) => ({
      key,
      value: formatArgValue(value),
    }));
    const collapsible = formattedJson.length > 240 || formattedJson.split("\n").length > 8;
    return {
      kind: "present",
      summary,
      formattedJson,
      previewText: formattedJson.slice(0, 240),
      hidden: entries
        .filter((entry) => !picked.includes(entry))
        .map(([key]) => key)
        .join(", "),
      collapsible,
    };
  }
  const collapsible = formattedJson.length > 240 || formattedJson.split("\n").length > 8;
  return {
    kind: "present",
    summary: [],
    formattedJson,
    previewText: formattedJson.slice(0, 240),
    hidden: null,
    collapsible,
  };
}

function ToolApprovalArguments({
  args,
  expanded,
  hasUnused,
  sessionId,
  hasRouter,
  onOpenDetail,
  t,
}: {
  readonly args: ToolArgumentsInspection;
  readonly expanded: boolean;
  readonly hasUnused: boolean;
  readonly sessionId: string;
  readonly hasRouter: boolean;
  readonly onOpenDetail?: () => void;
  readonly t: ReturnType<typeof useI18n>["t"];
}) {
  if (args.kind === "not_applicable") return null;
  if (args.kind === "empty") {
    return (
      <div
        data-testid="approval-args-empty"
        className="rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg3,var(--muted-foreground))]"
      >
        {t("approval.argsEmpty")}
      </div>
    );
  }
  if (args.kind === "unreadable") {
    return (
      <div
        data-testid="approval-args-unavailable"
        className="min-w-0 max-w-full space-y-[var(--s2u)] rounded-lg bg-[color-mix(in_oklch,var(--needs)_10%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg,var(--foreground))]"
      >
        <p className="font-medium">{t("approval.argsUnavailable")}</p>
        <div className="flex flex-wrap items-center gap-[var(--s2u)]">
          {onOpenDetail ? (
            <Button
              type="button"
              size="xs"
              variant="outline"
              data-testid="approval-open-detail-btn"
              onClick={onOpenDetail}
            >
              {t("approval.openDetail")}
            </Button>
          ) : null}
          {hasRouter ? (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId }}
              data-testid="approval-open-conversation-link"
              className="text-2xs font-medium text-[var(--human)] underline-offset-2 hover:underline"
            >
              {t("approval.openConversation")}
            </Link>
          ) : (
            <a
              href={`/sessions/${encodeURIComponent(sessionId)}`}
              data-testid="approval-open-conversation-link"
              className="text-2xs font-medium text-[var(--human)] underline-offset-2 hover:underline"
            >
              {t("approval.openConversation")}
            </a>
          )}
        </div>
      </div>
    );
  }
  return (
    <div
      data-testid="approval-tool-args"
      className="min-w-0 max-w-full space-y-[var(--s1_5u)] overflow-hidden"
    >
      <div className="text-3xs font-semibold text-[var(--fg3,var(--muted-foreground))]">
        {t("approval.argsLabel")}
      </div>
      {hasUnused ? (
        <p data-testid="approval-args-unused-notice" className="text-2xs text-[var(--needs)]">
          {t("approval.argsUnusedNotice")}
        </p>
      ) : null}
      {args.collapsible && args.summary.length > 0 ? (
        <dl
          data-testid="approval-args-summary"
          className="scroll-thin max-h-40 min-w-0 max-w-full space-y-[var(--s1u)] overflow-auto rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] text-2xs"
        >
          {args.summary.map((entry) => (
            <div key={entry.key} className="flex min-w-0 flex-wrap gap-x-[var(--s1_5u)]">
              <dt className="shrink-0 font-mono font-semibold text-[var(--fg3,var(--muted-foreground))]">
                {formatVisibleApprovalText(entry.key)}:
              </dt>
              <dd className="min-w-0 break-all font-mono text-[var(--fg,var(--foreground))]/90">
                {formatVisibleApprovalText(entry.value)}
              </dd>
            </div>
          ))}
        </dl>
      ) : args.collapsible ? (
        <pre className="min-w-0 max-w-full overflow-x-auto whitespace-pre-wrap break-all rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] font-mono text-2xs text-[var(--fg,var(--foreground))]/90 scroll-thin">
          {formatVisibleApprovalText(args.previewText)}…
        </pre>
      ) : null}
      {args.collapsible && !expanded && args.hidden !== "" ? (
        <p data-testid="approval-args-hidden-notice" className="text-2xs text-[var(--needs)]">
          {args.hidden === null
            ? t("approval.argsCut")
            : t("approval.argsHidden", { names: formatVisibleApprovalText(args.hidden) })}
        </p>
      ) : null}
      {args.collapsible ? (
        <details open={expanded} className="min-w-0 max-w-full">
          <summary className="cursor-pointer text-2xs font-medium text-[var(--fg3,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]">
            {t("approval.argsShowAll")}
          </summary>
          <pre className="mt-[var(--s1u)] max-h-40 min-w-0 max-w-full overflow-auto whitespace-pre-wrap break-all rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] font-mono text-2xs text-[var(--fg,var(--foreground))]/90 scroll-thin">
            {formatVisibleApprovalText(args.formattedJson)}
          </pre>
        </details>
      ) : (
        <pre className="max-h-40 min-w-0 max-w-full overflow-auto whitespace-pre-wrap break-all rounded-lg bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] font-mono text-2xs text-[var(--fg,var(--foreground))]/90 scroll-thin">
          {formatVisibleApprovalText(args.formattedJson)}
        </pre>
      )}
    </div>
  );
}
