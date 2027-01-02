import type {
  ConflictDecision,
  InboxItem,
  Snapshot,
  TriageDecisionResponse,
  WorkSummary,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  Check,
  CircleDot,
  Clock,
  ExternalLink,
  Filter,
  GitMerge,
  SkipForward,
  X,
  Zap,
} from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { InvisibleCharsWarning } from "@/components/common/invisible-chars-warning";
import { StatusDot } from "@/components/common/status-dot";
import { NaraRow } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { countInvisibleControlChars, formatVisibleApprovalText } from "@/lib/invisible-chars";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";

function questionOf(item: InboxItem): string {
  return item.title.replace(/^Should I take this on\?\s*/, "") || item.title;
}

function resolutionConflictWork(item: InboxItem): WorkSummary[] | null {
  const resolution = item.resolution;
  if (typeof resolution !== "object" || resolution === null || Array.isArray(resolution)) {
    return null;
  }
  const record = resolution as Record<string, unknown>;
  if (record.decision !== "already_running") return null;
  const sessionId =
    typeof record.existingSessionId === "string" && record.existingSessionId.trim().length > 0
      ? record.existingSessionId.trim()
      : null;
  const id = sessionId ?? item.id;
  const rawWorkKey = typeof record.workKey === "string" ? record.workKey.trim() : "";
  const workKey = /^[a-z][a-z0-9_-]*:\S.*$/.test(rawWorkKey) ? rawWorkKey : `session:${id}`;
  const purpose = (typeof record.summary === "string" && record.summary.trim()) || questionOf(item);
  return [
    {
      kind: "session",
      id,
      sessionId,
      projectId: item.projectId,
      startedBy: { kind: "user" },
      purpose,
      workKey,
      scope: { projectId: item.projectId },
      progress: null,
      status: "running",
      startedAt: item.updatedAt,
    },
  ];
}

function outcomeMessage(status: string | undefined): string {
  switch (status) {
    case "queued":
      return "Queued behind running work";
    case "joined":
      return "Sent to the running session";
    case "skipped":
      return "Skipped";
    default:
      return "Taking it on";
  }
}

export function TriageCard({ item }: { item: InboxItem }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [declining, setDeclining] = useState(false);
  const [reason, setReason] = useState("");
  const [conflict, setConflict] = useState<WorkSummary[] | null>(null);
  const [conflictResolved, setConflictResolved] = useState(false);
  const [forcing, setForcing] = useState(false);
  const [forceReason, setForceReason] = useState("");
  const open = item.status === "open";
  const persistedConflict =
    !conflictResolved && item.status === "resolved" ? resolutionConflictWork(item) : null;
  const activeConflict = conflict ?? persistedConflict;
  const fail = (e: Error) =>
    toast.error("Couldn't record the decision", { description: e.message });

  const openSession = (sessionId: string) => {
    void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
  };

  const replaceItem = (nextItem: InboxItem) => {
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s
        ? {
            ...s,
            inbox: s.inbox.map((entry) => (entry.id === item.id ? nextItem : entry)),
          }
        : s,
    );
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
  };

  const settleItem = (status: "resolved" | "dismissed") => {
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s
        ? {
            ...s,
            inbox: s.inbox.map((entry) => (entry.id === item.id ? { ...entry, status } : entry)),
          }
        : s,
    );
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
  };

  const onAccepted = (res: TriageDecisionResponse) => {
    const start = res.start;
    if (start?.status === "conflict") {
      setConflictResolved(false);
      setConflict(start.existing);
      setForcing(false);
      setForceReason("");
      replaceItem(res.item);
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      const primary = start.existing[0];
      const existingSessionId = primary?.sessionId ?? null;
      toast.warning("Matching work is already running", {
        description: primary?.purpose ? formatVisibleApprovalText(primary.purpose) : undefined,
        action: existingSessionId
          ? {
              label: "Open session",
              onClick: () => openSession(existingSessionId),
            }
          : undefined,
      });
      return;
    }
    setConflictResolved(true);
    setConflict(null);
    setForcing(false);
    setForceReason("");
    replaceItem(res.item);
    const sessionId = start && "sessionId" in start ? start.sessionId : null;
    toast.success(outcomeMessage(start?.status), {
      action: sessionId
        ? {
            label: "Open session",
            onClick: () => openSession(sessionId),
          }
        : undefined,
    });
  };
  const accept = useMutation({
    mutationFn: (decision?: ConflictDecision) =>
      client.automations.acceptTriage(item.id, decision ? { conflict: decision } : {}),
    onSuccess: onAccepted,
    onError: fail,
  });
  const decline = useMutation({
    mutationFn: () =>
      client.automations.declineTriage(item.id, reason.trim() ? { reason: reason.trim() } : {}),
    onSuccess: () => {
      settleItem("dismissed");
      toast.success("Declined; the issue keeps its triage labels");
    },
    onError: fail,
  });
  const busy = accept.isPending || decline.isPending;
  const primaryExisting = activeConflict?.[0];
  const questionText = questionOf(item);
  const invisibleCount = countInvisibleControlChars([
    questionText,
    item.body,
    ...(activeConflict ?? []).flatMap((work) => [work.purpose, work.workKey]),
  ]);

  return (
    <div
      data-part="ask"
      data-state={open ? "waiting" : "done"}
      className="ds-card-enter overflow-hidden rounded-[var(--r-xl)] bg-[var(--card)] shadow-[var(--lift-2)]"
      data-testid="triage-card"
    >
      <div className="flex items-center gap-2 border-b border-[var(--line)] bg-[var(--s2)] px-4 py-2 text-2xs">
        <Filter className="size-3.5 text-[var(--needs)]" />
        <span className="font-semibold tracking-[0.085em] text-[var(--needs)] uppercase">
          Should I take this on?
        </span>
        <span
          className="ml-auto rounded-full bg-[color-mix(in_oklch,var(--done,var(--status-done))_15%,transparent)] px-2 py-px font-medium text-[var(--done,var(--status-done))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--done,var(--status-done))_30%,transparent)]"
          data-testid="triage-classification"
          title="The PM's triage classification"
        >
          PM: Ready
        </span>
      </div>
      <div className="space-y-3 px-4 py-3.5">
        <div className="flex items-start gap-2">
          <CircleDot className="mt-0.5 size-4 shrink-0 text-[var(--done,var(--status-done))]" />
          <h3 className="min-w-0 flex-1 text-[length:var(--t-body)] font-semibold tracking-tight">
            {formatVisibleApprovalText(questionText)}
          </h3>
          {item.issue && (
            <Button
              size="xs"
              variant="ghost"
              className="shrink-0 text-muted-foreground"
              onClick={() => item.issue && platform.openExternal(item.issue.url)}
            >
              <ExternalLink /> Issue
            </Button>
          )}
        </div>
        <InvisibleCharsWarning count={invisibleCount} testId="triage-invisible-chars-warning" />
        {item.body && (
          <div className="bot-prose" data-slot="bot-prose" data-authority="untrusted-bot-text">
            <span className="bh">PM's rationale</span>
            <p className="m-0 whitespace-pre-wrap break-words" data-testid="triage-rationale">
              {formatVisibleApprovalText(item.body)}
            </p>
          </div>
        )}
        {activeConflict && activeConflict.length > 0 ? (
          <div
            className="space-y-3 rounded-[var(--r-md,10px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_6%,var(--s2,var(--card)))] p-3"
            data-testid="triage-conflict-panel"
          >
            <div className="flex items-center gap-2 text-2xs font-medium text-[var(--needs,var(--status-waiting))]">
              <AlertTriangle className="size-3.5 shrink-0" />
              <span>Matching work is already running</span>
            </div>
            <div className="space-y-1">
              {activeConflict.map((work) => (
                <NaraRow
                  key={work.id}
                  state={work.status === "running" ? "running" : "waiting"}
                  leading={<StatusDot tone={work.status === "running" ? "running" : "waiting"} />}
                  title={formatVisibleApprovalText(work.purpose)}
                  subtitle={`${formatVisibleApprovalText(work.workKey)} · ${work.status}`}
                  trailing={
                    work.sessionId ? (
                      <Button
                        size="xs"
                        variant="ghost"
                        className="nara-focus-inset shrink-0 text-[var(--fg2)] hover:text-[var(--fg)]"
                        onClick={() => work.sessionId && openSession(work.sessionId)}
                      >
                        Open session
                      </Button>
                    ) : undefined
                  }
                />
              ))}
            </div>
            {forcing ? (
              <div className="flex flex-wrap items-center gap-2">
                <Input
                  autoFocus
                  value={forceReason}
                  onChange={(e) => setForceReason(e.target.value)}
                  placeholder="Why start a duplicate? (recorded)"
                  aria-label="Reason to start anyway"
                  className="h-8 min-w-50 flex-1 text-[length:var(--t-ui)]"
                />
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={!forceReason.trim() || busy}
                  onClick={() => accept.mutate({ resolution: "force", reason: forceReason.trim() })}
                >
                  Start anyway
                </Button>
                <Button size="sm" variant="ghost" onClick={() => setForcing(false)}>
                  {t("ambient.cancel")}
                </Button>
              </div>
            ) : (
              <div className="flex flex-wrap items-center gap-1.5">
                <Button
                  size="sm"
                  className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
                  disabled={busy}
                  onClick={() =>
                    accept.mutate({
                      resolution: "wait",
                      behindId: primaryExisting?.id,
                    })
                  }
                >
                  <Clock /> Wait
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!primaryExisting?.sessionId || busy}
                  onClick={() =>
                    primaryExisting?.sessionId &&
                    accept.mutate({
                      resolution: "join",
                      sessionId: primaryExisting.sessionId,
                    })
                  }
                >
                  <GitMerge /> Join
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={busy}
                  onClick={() => accept.mutate({ resolution: "skip" })}
                >
                  <SkipForward /> Skip
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  className="border-[color-mix(in_oklch,var(--failed)_38%,transparent)] bg-[color-mix(in_oklch,var(--failed)_14%,transparent)] text-[var(--failed)] hover:bg-[color-mix(in_oklch,var(--failed)_22%,transparent)]"
                  disabled={busy}
                  onClick={() => setForcing(true)}
                >
                  <Zap /> Force
                </Button>
              </div>
            )}
          </div>
        ) : !open ? (
          <p className="text-2xs text-muted-foreground">
            {item.status === "resolved" ? "Accepted" : "Declined"}
          </p>
        ) : declining ? (
          <div className="flex items-center gap-2">
            <Input
              autoFocus
              value={reason}
              onChange={(e) => setReason(e.target.value)}
              placeholder="Why not? (optional, kept with the decision)"
              aria-label="Reason to decline"
              className="h-8 text-[length:var(--t-ui)]"
            />
            <Button
              size="sm"
              variant="destructive"
              disabled={busy}
              onClick={() => decline.mutate()}
            >
              Decline
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setDeclining(false)}>
              {t("ambient.cancel")}
            </Button>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              size="sm"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => accept.mutate(undefined)}
              disabled={busy}
            >
              <Check /> {accept.isPending ? "Starting…" : "Take it on"}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              className="text-muted-foreground"
              onClick={() => setDeclining(true)}
              disabled={busy}
            >
              <X /> Decline…
            </Button>
            <span className="ml-auto text-3xs text-muted-foreground">
              Take it on starts an agent session for the issue
            </span>
          </div>
        )}
      </div>
    </div>
  );
}
