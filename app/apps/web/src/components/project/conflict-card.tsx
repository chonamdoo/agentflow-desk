import type {
  ConflictDecision,
  ConflictRecord,
  StartSessionRequestInit,
  StartSessionResponse,
} from "@codeden/contracts";
import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { AlertTriangle, Clock, GitMerge, ListPlus, SkipForward, Zap } from "lucide-react";
import { type CSSProperties, useLayoutEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { type CodeDenClient, useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { LOCAL_CONFLICT_PREFIX } from "@/lib/new-session";

export class StaleConflictAttemptError extends Error {}

const startedBy = {
  user: "You",
  orchestrator: "The orchestrator",
  pm: "The PM",
  automation: "An automation",
};

const doneText: Record<ConflictDecision["resolution"], string> = {
  wait: "Queued behind the running work",
  skip: "Skipped",
  join: "Sent to the running session",
  force: "Started anyway",
};

async function decide(
  client: CodeDenClient,
  conflict: ConflictRecord,
  decision: ConflictDecision,
): Promise<StartSessionResponse> {
  if (!conflict.id.startsWith(LOCAL_CONFLICT_PREFIX))
    return (await client.resolveConflict(conflict.id, decision)).result;
  const start = conflict.start as StartSessionRequestInit;
  return client.startSession({ ...start, conflict: decision });
}

/** What a resolved conflict led to: a session start, an automation run, or nothing. */
export interface ConflictOutcome {
  status: string;
  sessionId?: string | null;
}

/**
 * A start request that matched running work (§8.4). The same four choices the agents get:
 * wait (queue behind), skip, join (send as a follow-up) or force (with a recorded reason).
 * `decideWith` replaces the retry of the saved request: an automation's run now, or the New
 * session draft as it is when the decision is made.
 * `replace` opens the resulting session in place of the current history entry (the New session
 * draft becomes that session, so Back doesn't return to an emptied draft). `startBlocked` says
 * why nothing can start right now (an empty draft): Wait, Join and Force wait, Skip still works.
 */
export function ConflictCard({
  conflict,
  onResolved,
  decideWith,
  replace = false,
  startBlocked = null,
}: {
  conflict: ConflictRecord;
  onResolved?: (result: ConflictOutcome) => void;
  decideWith?: (decision: ConflictDecision) => Promise<ConflictOutcome>;
  replace?: boolean;
  startBlocked?: string | null;
}) {
  const { t } = useI18n();
  const client = useClient();
  const { lang } = useI18n();
  const supports = (action: ConflictDecision["resolution"]) =>
    conflict.supportedResolutions?.includes(action) ?? true;
  const unavailable = (["wait", "join", "skip", "force"] as const)
    .filter((action) => !supports(action))
    .map((action) => action.charAt(0).toUpperCase() + action.slice(1))
    .join(", ");
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [forcing, setForcing] = useState(false);
  const [reason, setReason] = useState("");
  const existing = conflict.existing[0];
  const mutationKey = ["new-session", conflict.projectId];
  const busy = useIsMutating({ mutationKey }) > 0;
  const blocked = Boolean(startBlocked) || busy;
  const active = useRef<string | null>(null);
  useLayoutEffect(() => {
    active.current = conflict.id;
    return () => {
      active.current = null;
    };
  }, [conflict.id]);
  const resolve = useMutation({
    mutationKey: [...mutationKey, "conflict"],
    mutationFn: (decision: ConflictDecision): Promise<ConflictOutcome> =>
      decideWith ? decideWith(decision) : decide(client, conflict, decision),
    onMutate: () => ({ id: conflict.id, onResolved }),
    onSuccess: (result, decision, origin) => {
      void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
      const current = active.current === origin.id;
      origin.onResolved?.(result);
      if (!current) return;
      toast.success(doneText[decision.resolution]);
      if (!replace && result.sessionId && ["started", "joined", "queued"].includes(result.status)) {
        void navigate({
          to: "/sessions/$sessionId",
          params: { sessionId: result.sessionId },
          replace,
        });
      }
    },
    onError: (error, _decision, origin) => {
      if (error instanceof StaleConflictAttemptError || active.current !== origin?.id) return;
      toast.error("Couldn't resolve the conflict", { description: error.message });
    },
  });
  const choose = (decision: ConflictDecision) => {
    if (!supports(decision.resolution) || queryClient.isMutating({ mutationKey })) return;
    resolve.mutate(decision);
  };

  return (
    <div
      className="card p-4 [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_color-mix(in_oklch,var(--needs)_38%,transparent),var(--lift-1)]"
      data-testid="conflict-card"
    >
      <div className="mb-3 flex flex-wrap items-center gap-2.5">
        <span className="badge" style={{ "--tone": "var(--needs)" } as CSSProperties}>
          <AlertTriangle className="size-3.5 shrink-0" />
          <span>Already running</span>
        </span>
        <span className="t-3xs ink4">{ago(conflict.createdAt, "en")}</span>
        <code className="chip t-3xs ml-auto py-0.5 font-mono">{conflict.request.workKey}</code>
      </div>
      <div className="space-y-3">
        <p className="text-2xs leading-relaxed text-[var(--fg2)]">
          <strong className="font-semibold text-[var(--fg)]">
            {startedBy[conflict.request.startedBy.kind]}
          </strong>{" "}
          asked to{" "}
          <strong className="font-semibold text-[var(--fg)]">“{conflict.request.purpose}”</strong>,
          but matching work is already in progress:
        </p>
        <div className="lst">
          {conflict.existing.map((work) => (
            <div key={work.id} className="lrow py-2.5">
              <span className="g flex items-center justify-center">
                <StatusDot tone={work.status === "running" ? "running" : "waiting"} />
              </span>
              <div className="min-w-0">
                <div className="truncate t-ui text-[var(--fg)]">{work.purpose}</div>
                <div className="mt-0.5 font-mono text-3xs text-[var(--fg4)]">
                  {startedBy[work.startedBy.kind]} · {work.status} · {ago(work.startedAt, "en")}
                  {work.progress && ` · ${work.progress.text}`}
                </div>
              </div>
              {work.sessionId && (
                <Link
                  to="/sessions/$sessionId"
                  params={{ sessionId: work.sessionId }}
                  className="shrink-0 text-3xs font-medium text-[var(--ember)] hover:underline"
                >
                  {t("stopAll.open")}
                </Link>
              )}
            </div>
          ))}
        </div>
        {forcing ? (
          <div className="flex flex-wrap items-center gap-2">
            <Input
              autoFocus
              value={reason}
              onChange={(e) => setReason(e.target.value)}
              placeholder="Why start a duplicate? (recorded)"
              aria-label="Reason to start anyway"
              className="h-8 min-w-50 flex-1 text-[length:var(--t-ui)]"
            />
            <Button
              size="sm"
              variant="destructive"
              disabled={!reason.trim() || blocked || !supports("force")}
              onClick={() => choose({ resolution: "force", reason: reason.trim() })}
            >
              Start anyway
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setForcing(false)}>
              {t("ambient.cancel")}
            </Button>
          </div>
        ) : (
          <div className="space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
                onClick={() => choose({ resolution: "wait", behindId: existing?.id })}
                disabled={blocked || !supports("wait")}
              >
                <Clock /> Wait
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={!existing?.sessionId || blocked || !supports("join")}
                onClick={() =>
                  existing?.sessionId &&
                  choose({ resolution: "join", sessionId: existing.sessionId })
                }
              >
                <GitMerge /> Join
              </Button>
              <Button
                size="sm"
                variant="outline"
                onClick={() => choose({ resolution: "skip" })}
                disabled={busy || !supports("skip")}
              >
                <SkipForward /> Skip
              </Button>
              <Button
                size="sm"
                variant="outline"
                className="border-[color-mix(in_oklch,var(--failed)_38%,transparent)] bg-[color-mix(in_oklch,var(--failed)_14%,transparent)] text-[var(--failed)] hover:bg-[color-mix(in_oklch,var(--failed)_22%,transparent)]"
                disabled={blocked || !supports("force")}
                onClick={() => setForcing(true)}
              >
                <Zap /> Force…
              </Button>
            </div>
            {startBlocked && <p className="text-3xs text-[var(--needs)]">{startBlocked}</p>}
            {unavailable ? (
              <p className="text-3xs text-[var(--needs)]">
                {lang === "ko"
                  ? `이 서버는 이 요청에서 ${unavailable} 작업을 지원하지 않습니다.`
                  : `This server does not support ${unavailable} for this request.`}
              </p>
            ) : (
              !startBlocked && (
                <p className="flex items-center gap-1.5 text-3xs text-[var(--fg4)]">
                  <ListPlus className="size-3 shrink-0" /> Wait queues it to start when the current
                  run finishes
                </p>
              )
            )}
          </div>
        )}
      </div>
    </div>
  );
}
