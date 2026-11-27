import type { ApprovalDecision, ItemOf, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, ShieldAlert, ShieldCheck, ShieldX } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { snapshotKey } from "@/lib/queries";
import { cn } from "@/lib/utils";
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

const decisionLabel: Record<ApprovalDecision, string> = {
  allow_once: "Approved once",
  allow_session: "Always allowed this session",
  deny: "Denied",
};

/**
 * An approval the agent is waiting on (§11.2), answerable inline. Plan approvals (plan mode)
 * get their own card; `plan` is the plan they approve, for views without the plan card.
 */
export function ApprovalCard({
  item,
  sessionId,
  compact = false,
  plan,
}: {
  item: ItemOf<"approval_request">;
  sessionId: string;
  compact?: boolean;
  plan?: string;
}) {
  if (item.action === "plan") {
    return <PlanApprovalCard item={item} sessionId={sessionId} compact={compact} plan={plan} />;
  }
  return <ActionApprovalCard item={item} sessionId={sessionId} compact={compact} />;
}

function ActionApprovalCard({
  item,
  sessionId,
  compact,
}: {
  item: ItemOf<"approval_request">;
  sessionId: string;
  compact: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const pending = item.status === "in_progress";
  const decide = useMutation({
    mutationFn: (decision: ApprovalDecision) =>
      client.respond(sessionId, item.requestId, { kind: "approval", decision }),
    onSuccess: (_data, decision) => {
      const nextStatus = decision === "deny" ? "dismissed" : "resolved";
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
        s
          ? {
              ...s,
              inbox: s.inbox.map((entry) =>
                entry.sessionId === sessionId &&
                entry.requestId === item.requestId &&
                entry.status === "open"
                  ? { ...entry, status: nextStatus }
                  : entry,
              ),
            }
          : s,
      );
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
    },
    onError: (e) => toast.error("Couldn't send the decision", { description: e.message }),
  });

  if (!pending) {
    const denied = item.decision === "deny" || item.status === "declined";
    const Icon = denied ? ShieldX : ShieldCheck;
    return (
      <div className="flex items-center gap-2 rounded-lg border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]/60 px-3 py-2 text-[13px] text-[var(--fg3,var(--muted-foreground))]">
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
          {item.decision ? decisionLabel[item.decision] : "Cancelled"}
          {item.decidedBy && item.decidedBy !== "user" ? ` by ${item.decidedBy}` : ""}
        </span>
      </div>
    );
  }

  const busy = decide.isPending || decide.isSuccess;
  const args = toolArguments(item);
  return (
    <div className="ds-amber-rim ds-card-enter overflow-hidden rounded-[var(--r-xl,16px)] bg-[var(--s1,var(--card))]">
      <div className="flex items-center gap-2 border-b border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_22%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-3.5 py-2">
        <ShieldAlert className="size-4 text-[var(--needs,var(--status-waiting))]" />
        <span className="text-2xs font-semibold tracking-wider text-[var(--needs,var(--status-waiting))] uppercase">
          Approval needed
        </span>
        <span className="ml-auto rounded-full bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_15%,transparent)] px-2 py-px text-3xs font-medium text-[var(--needs,var(--status-waiting))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--needs,var(--status-waiting))_30%,transparent)]">
          {actionLabel[item.action]}
        </span>
      </div>
      <div className="space-y-2.5 px-3.5 py-3 wrap-break-word">
        <p className="text-[14px] font-medium text-[var(--fg,var(--foreground))]">{item.title}</p>
        {item.reason && !compact && (
          <p className="text-[13px] leading-relaxed text-[var(--fg3,var(--muted-foreground))]">
            {item.reason}
          </p>
        )}
        {item.command && (
          <pre className="overflow-x-auto rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-3 py-2 font-mono text-[12px] text-[var(--fg,var(--foreground))]/90 scroll-thin">
            <span className="text-[var(--fg4,var(--muted-foreground))] select-none">$ </span>
            {item.command}
          </pre>
        )}
        {item.paths && item.paths.length > 0 && (
          <div className="font-mono text-2xs text-[var(--fg3,var(--muted-foreground))]">
            {item.paths.join(" · ")}
          </div>
        )}
        {item.url && (
          <a
            href={item.url}
            target="_blank"
            rel="noopener noreferrer"
            className="block truncate font-mono text-[12px] text-[var(--human,oklch(0.735_0.145_212))] underline-offset-2 hover:underline"
          >
            {item.url}
          </a>
        )}
        {!compact && args && (
          <pre className="max-h-40 overflow-auto rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--surface))] px-3 py-2 font-mono text-[12px] text-[var(--fg,var(--foreground))]/90 scroll-thin">
            {args}
          </pre>
        )}
        <div className="flex flex-wrap items-center gap-2 pt-0.5">
          {item.options.includes("allow_once") && (
            <Button
              size="sm"
              disabled={busy}
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() => decide.mutate("allow_once")}
            >
              <Check /> Approve
            </Button>
          )}
          {item.options.includes("allow_session") && (
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => decide.mutate("allow_session")}
            >
              Always allow this session
            </Button>
          )}
          {item.options.includes("deny") && (
            <Button
              size="sm"
              variant="ghost"
              disabled={busy}
              className="text-muted-foreground hover:text-status-failed"
              onClick={() => decide.mutate("deny")}
            >
              Deny
            </Button>
          )}
          {!compact && item.cwd && (
            <span className="ml-auto truncate font-mono text-3xs text-muted-foreground/70">
              {item.cwd}
            </span>
          )}
        </div>
      </div>
    </div>
  );
}

/** The arguments of a tool approval (an MCP tool, say), when it has any. */
function toolArguments(item: ItemOf<"approval_request">): string | undefined {
  const input = item.toolInput;
  if (item.action !== "tool" || input === undefined || input === null) return undefined;
  if (typeof input === "object" && Object.keys(input).length === 0) return undefined;
  return JSON.stringify(input, null, 2);
}
