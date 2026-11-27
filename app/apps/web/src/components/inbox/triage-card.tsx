import type { InboxItem, Snapshot, TriageDecisionResponse } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Check, CircleDot, ExternalLink, Filter, X } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";

function questionOf(item: InboxItem): string {
  return item.title.replace(/^Should I take this on\?\s*/, "") || item.title;
}

export function TriageCard({ item }: { item: InboxItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [declining, setDeclining] = useState(false);
  const [reason, setReason] = useState("");
  const open = item.status === "open";
  const fail = (e: Error) =>
    toast.error("Couldn't record the decision", { description: e.message });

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
    settleItem("resolved");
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
    onSuccess: () => {
      settleItem("dismissed");
      toast.success("Declined; the issue keeps its triage labels");
    },
    onError: fail,
  });
  const busy = accept.isPending || decline.isPending;

  return (
    <div
      className="ds-amber-rim ds-card-enter overflow-hidden rounded-[var(--r-xl,16px)] bg-[var(--s1,var(--card))]"
      data-testid="triage-card"
    >
      <div className="flex items-center gap-2 border-b border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_20%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_7%,transparent)] px-4 py-2 text-2xs">
        <Filter className="size-3.5 text-[var(--needs,var(--status-waiting))]" />
        <span className="font-semibold tracking-[0.085em] text-[var(--needs,var(--status-waiting))] uppercase">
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
          <div className="bot-prose" data-slot="bot-prose" data-authority="untrusted-bot-text">
            <span className="bh">PM's rationale</span>
            <p className="m-0 whitespace-pre-wrap break-words" data-testid="triage-rationale">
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
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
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
