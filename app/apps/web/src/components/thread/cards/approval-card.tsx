import type { ApprovalDecision, ItemOf, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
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
import {
  ApprovalFileEvidenceList,
  type ApprovalLifecyclePhase,
  approvalPhaseLabel,
  buildApprovalScopeKey,
  extractApprovalEvidence,
} from "@/components/inbox/approval-review-model";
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
import { useI18n } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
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

const revisionDraftsByScope = new Map<string, string>();

export function ApprovalCard({
  item,
  sessionId,
  compact = false,
  plan,
  scopeRevision,
  confirmedFileVersion,
  approvalId,
  actionHash,
  disconnected,
  requireConfirmDialog = false,
  onRevisionDraftReady,
  onDecide,
}: {
  item: ItemOf<"approval_request">;
  sessionId: string;
  compact?: boolean;
  plan?: string;
  scopeRevision?: string | number | null;
  confirmedFileVersion?: string | number | null;
  approvalId?: string;
  actionHash?: string | null;
  disconnected?: boolean;
  requireConfirmDialog?: boolean;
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
      disconnected={disconnected}
      requireConfirmDialog={requireConfirmDialog}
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
  disconnected: disconnectedProp,
  requireConfirmDialog,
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
  disconnected?: boolean;
  requireConfirmDialog: boolean;
  onRevisionDraftReady?: (sessionId: string) => void;
  onDecide?: (decision: ApprovalDecision) => Promise<unknown>;
}) {
  const client = useClient();
  const { t } = useI18n();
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
    disconnected,
  });
  const needsConfirmDialog =
    requireConfirmDialog || item.action === "file_change" || item.action === "outside_worktree";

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

  const submitDecision = (decision: ApprovalDecision) => {
    if (inFlightRef.current || decide.isPending || decide.isSuccess) return;
    if (writeBlockedReason) return;
    if (decision !== "deny" && evidence.approvalBlockedReason) return;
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
    const Icon = denied ? ShieldX : ShieldCheck;
    return (
      <div
        data-testid={`approval-card-settled-${item.requestId}`}
        data-approval-id={approvalId}
        className="flex items-center gap-[var(--s2u)] rounded-lg border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]/60 px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-ui)] text-[var(--fg3,var(--muted-foreground))]"
      >
        <Icon
          className={cn(
            "size-4 shrink-0",
            denied
              ? "text-[var(--failed,var(--status-failed))]"
              : "text-[var(--done,var(--status-done))]",
          )}
        />
        <span className="min-w-0 truncate">{item.title}</span>
        <span className="ml-auto shrink-0 text-2xs">
          {item.decision === "allow_once"
            ? t("approval.approvedOnce")
            : item.decision === "allow_session"
              ? t("approval.alwaysAllowedSession")
              : item.decision === "deny"
                ? t("approval.denied")
                : t("approval.cancelled")}
          {item.decidedBy && item.decidedBy !== "user"
            ? ` ${t("approval.decidedBy", { actor: item.decidedBy })}`
            : ""}
        </span>
      </div>
    );
  }

  const busy = decide.isPending || decide.isSuccess;
  const blockedReason = writeBlockedReason ?? evidence.approvalBlockedReason;
  const approveDisabled = busy || Boolean(blockedReason);
  const denyDisabled = busy || Boolean(writeBlockedReason);
  const args = toolArguments(item);

  return (
    <div
      data-testid={`approval-card-${item.requestId}`}
      data-approval-id={approvalId}
      className="ds-amber-rim ds-card-enter overflow-hidden rounded-[var(--r-xl,16px)] bg-[var(--s1,var(--card))]"
    >
      <div className="flex flex-wrap items-center gap-[var(--s2u)] border-b border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_22%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-[var(--s3_5u)] py-[var(--s2u)]">
        <ShieldAlert className="size-4 text-[var(--needs,var(--status-waiting))]" />
        <span className="text-2xs font-semibold tracking-wider text-[var(--needs,var(--status-waiting))] uppercase">
          {t("approval.needed")}
        </span>
        <span
          data-testid="approval-lifecycle-phase"
          className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--accent))] px-[var(--s2u)] py-[var(--s1u)] text-3xs font-medium text-[var(--fg2,var(--foreground))]"
        >
          {approvalPhaseLabel(lifecyclePhase)}
        </span>
        <span className="ml-auto rounded-full bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_15%,transparent)] px-[var(--s2u)] py-[var(--s1u)] text-3xs font-medium text-[var(--needs,var(--status-waiting))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--needs,var(--status-waiting))_30%,transparent)]">
          {actionLabel[item.action]}
        </span>
      </div>

      <div className="space-y-[var(--s2_5u)] px-[var(--s3_5u)] py-[var(--s3u)] wrap-break-word">
        <p className="text-[length:var(--t-body)] font-medium text-[var(--fg,var(--foreground))]">
          {item.title}
        </p>

        {evidence.originalRequest || evidence.executor || evidence.projectName ? (
          <dl
            data-testid="approval-provenance-meta"
            className="grid grid-cols-1 gap-[var(--s1u)] rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg2,var(--foreground))]"
          >
            {evidence.originalRequest ? (
              <div className="flex flex-wrap gap-[var(--s1_5u)]">
                <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">
                  원래 요청
                </dt>
                <dd className="min-w-0 break-words">{evidence.originalRequest}</dd>
              </div>
            ) : null}
            <div className="flex flex-wrap gap-[var(--s3u)]">
              {evidence.executor ? (
                <div className="flex gap-[var(--s1u)]">
                  <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">
                    실행 주체
                  </dt>
                  <dd className="font-mono">{evidence.executor}</dd>
                </div>
              ) : null}
              {evidence.projectName ? (
                <div className="flex gap-[var(--s1u)]">
                  <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">
                    프로젝트
                  </dt>
                  <dd>{evidence.projectName}</dd>
                </div>
              ) : null}
              <div className="flex gap-[var(--s1u)]">
                <dt className="font-semibold text-[var(--fg3,var(--muted-foreground))]">요청 ID</dt>
                <dd className="break-all font-mono">{item.requestId}</dd>
              </div>
            </div>
          </dl>
        ) : null}

        {item.reason && !compact ? (
          <p className="text-[length:var(--t-ui)] leading-relaxed text-[var(--fg3,var(--muted-foreground))]">
            {item.reason}
          </p>
        ) : null}

        {evidence.scopeMismatchNotice ? (
          <div
            data-testid="approval-scope-mismatch-notice"
            className="flex items-start gap-[var(--s2u)] rounded-lg border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg,var(--foreground))]"
          >
            <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--needs,var(--status-waiting))]" />
            <span>{evidence.scopeMismatchNotice}</span>
          </div>
        ) : null}

        {item.command ? (
          <pre className="overflow-x-auto rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] font-mono text-2xs text-[var(--fg,var(--foreground))]/90 scroll-thin">
            <span className="text-[var(--fg4,var(--muted-foreground))] select-none">$ </span>
            {item.command}
          </pre>
        ) : null}

        {evidence.files.length > 0 ? <ApprovalFileEvidenceList files={evidence.files} /> : null}

        {item.url ? (
          <a
            href={item.url}
            target="_blank"
            rel="noopener noreferrer"
            className="block truncate font-mono text-2xs text-[var(--human)] underline-offset-2 hover:underline"
          >
            {item.url}
          </a>
        ) : null}

        {!compact && args ? (
          <pre className="max-h-40 overflow-auto rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-[var(--s3u)] py-[var(--s2u)] font-mono text-2xs text-[var(--fg,var(--foreground))]/90 scroll-thin">
            {args}
          </pre>
        ) : null}

        {blockedReason ? (
          <div
            role="alert"
            data-testid="approval-blocked-reason"
            className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--failed,var(--status-failed))]"
          >
            {blockedReason}
          </div>
        ) : null}

        <div className="flex flex-wrap items-center gap-[var(--s2u)] pt-[var(--s1u)]">
          {item.options.includes("allow_once") ? (
            <Button
              ref={approveTriggerRef}
              size="sm"
              disabled={approveDisabled}
              data-testid="approval-allow-once-btn"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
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
          {item.options.includes("allow_session") ? (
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
          {!compact && item.cwd ? (
            <span className="ml-auto truncate font-mono text-3xs text-muted-foreground/70">
              {item.cwd}
            </span>
          ) : null}
        </div>

        {!compact ? (
          <div
            data-testid="approval-revision-box"
            className="flex flex-col gap-[var(--s2u)] border-t border-[var(--line,var(--border))] pt-[var(--s2_5u)]"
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
    </div>
  );
}

function toolArguments(item: ItemOf<"approval_request">): string | undefined {
  const input = item.toolInput;
  if (item.action !== "tool" || input === undefined || input === null) return undefined;
  if (typeof input === "object" && Object.keys(input).length === 0) return undefined;
  return JSON.stringify(input, null, 2);
}
