import type { InboxItem, TriageDecisionResponse } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Check, CircleDot, ExternalLink, Filter, X } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { platform } from "@/lib/platform";

/** "Should I take this on? #12 Fix the login" -> the issue title part. */
function questionOf(item: InboxItem): string {
  return item.title.replace(/^Should I take this on\?\s*/, "") || item.title;
}

/**
 * A triage decision (§10, §11.1): the PM classified a new issue as ready and asks whether to
 * take it on. Shows its classification and rationale; accept starts a session for the issue,
 * decline closes the decision with an optional reason.
 */
export function TriageCard({ item }: { item: InboxItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [declining, setDeclining] = useState(false);
  const [reason, setReason] = useState("");
  const open = item.status === "open";
  const fail = (e: Error) =>
    toast.error("Couldn't record the decision", { description: e.message });

  const onAccepted = (res: TriageDecisionResponse) => {
    const start = res.start;
    if (start?.status === "conflict") {
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      toast.warning("Matching work is already running", {
        description: "Decide on the conflict card in your inbox.",
      });
      return;
    }
    const sessionId = start && "sessionId" in start ? start.sessionId : null;
    toast.success(start?.status === "queued" ? "Queued behind running work" : "Taking it on", {
      action: sessionId
        ? {
            label: "Open session",
            onClick: () => void navigate({ to: "/sessions/$sessionId", params: { sessionId } }),
          }
        : undefined,
    });
  };
  const accept = useMutation({
    mutationFn: () => client.automations.acceptTriage(item.id),
    onSuccess: onAccepted,
    onError: fail,
  });
  const decline = useMutation({
    mutationFn: () =>
      client.automations.declineTriage(item.id, reason.trim() ? { reason: reason.trim() } : {}),
    onSuccess: () => toast.success("Declined; the issue keeps its triage labels"),
    onError: fail,
  });
  const busy = accept.isPending || decline.isPending;

  return (
    <div
      className="rounded-[var(--r-xl,16px)] border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_32%,transparent)] bg-[var(--s1,var(--card))] shadow-[var(--lift-2,0_6px_18px_-6px_oklch(0_0_0/42%)),inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%))]"
      data-testid="triage-card"
    >
      <div className="flex items-center gap-2 border-b border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_20%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_7%,transparent)] px-4 py-2 text-2xs">
        <Filter className="size-3.5 text-[var(--needs,var(--status-waiting))]" />
        <span className="font-semibold tracking-[0.085em] text-[var(--needs,var(--status-waiting))] uppercase">
          Should I take this on?
        </span>
        <span
          className="ml-auto rounded-full px-2 py-px font-medium text-[var(--done,var(--status-done))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--done,var(--status-done))_28%,transparent)] bg-[color-mix(in_oklch,var(--done,var(--status-done))_14%,transparent)]"
          data-testid="triage-classification"
          title="The PM's triage classification"
        >
          PM: Ready
        </span>
      </div>
      <div className="space-y-3 px-4 py-3.5">
        <div className="flex items-start gap-2">
          <CircleDot className="mt-0.5 size-4 shrink-0 text-[var(--done,var(--status-done))]" />
          <h3 className="min-w-0 flex-1 text-[14px] font-semibold tracking-tight">
            {questionOf(item)}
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
        {item.body && (
          <div className="rounded-[var(--r-lg,12px)] border border-dashed border-foreground/20 bg-foreground/[0.03] px-3 py-2.5">
            <div className="text-3xs font-bold tracking-[0.1em] text-muted-foreground/80 uppercase">
              PM's rationale
            </div>
            <p
              className="mt-1.5 font-mono text-2xs leading-relaxed text-muted-foreground"
              data-testid="triage-rationale"
            >
              {item.body}
            </p>
          </div>
        )}
        {!open ? (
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
              className="h-8 text-[13px]"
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
              Cancel
            </Button>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              size="sm"
              className="bg-foreground text-background hover:bg-foreground/90"
              onClick={() => accept.mutate()}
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
