import type { Project, UiLanguage } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronRight, TriangleAlert, X } from "lucide-react";
import { useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import {
  getStarterCopy,
  isSessionDirectlyFailed,
  latestFailedStarterTurn,
  type StarterBlockKind,
  selectLatestProjectAgentSession,
} from "@/lib/new-session-starters";
import { useSnapshotData } from "@/lib/queries";
import { redactSecrets } from "@/lib/redact";
import { useBrowserOnline } from "@/lib/web-update-policy";
import { draftActionAllowed } from "@/stores/composer";
import { draftsLocked, useConnectionStore } from "@/stores/connection";

export function PreviousSessionFailure({
  project,
  lang,
  blockKind,
  draftEpoch,
}: {
  project: Project;
  lang: UiLanguage;
  blockKind: StarterBlockKind | null;
  draftEpoch: number;
}) {
  const client = useClient();
  const sessions = useSnapshotData((s) => s.sessions, []);
  const inbox = useSnapshotData((s) => s.inbox, []);
  const hostHeld = useConnectionStore((s) => s.hostMode !== "normal");
  const authLocked = useConnectionStore((s) => draftsLocked(s) || s.auth !== "ok");
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore((s) => s.accountScope ?? "");
  const disconnected = useConnectionStore((s) => s.disconnected);
  const offline = !useBrowserOnline() || disconnected;
  const [hidden, setHidden] = useState<string | null>(null);
  const latestAgentSession = useMemo(
    () =>
      selectLatestProjectAgentSession(sessions, project, {
        draftsLocked: authLocked,
        hostHeld,
        draftAccessAllowed: draftActionAllowed(draftEpoch),
        blockKind,
      }),
    [sessions, project, authLocked, hostHeld, draftEpoch, blockKind],
  );
  const directlyFailed = useMemo(
    () => (latestAgentSession ? isSessionDirectlyFailed(latestAgentSession, inbox) : false),
    [latestAgentSession, inbox],
  );
  const shouldProbeLatestTurn =
    latestAgentSession !== null &&
    !directlyFailed &&
    latestAgentSession.status === "idle" &&
    !offline;
  const latestTurnQuery = useQuery({
    queryKey: [
      "starter-failed-session",
      project.id,
      latestAgentSession?.id ?? "",
      latestAgentSession?.updatedAt ?? "",
      draftEpoch,
      hostInstanceId,
      accountScope,
    ],
    queryFn: () =>
      client.getSessionSnapshot(latestAgentSession?.id ?? "", { turns: 1, countEarlier: false }),
    enabled: shouldProbeLatestTurn,
    staleTime: 30_000,
    retry: false,
  });
  const latestRootThreadId =
    latestTurnQuery.data?.session.rootThreadId ??
    latestTurnQuery.data?.threads.find((thread) => thread.parentThreadId === null)?.id ??
    null;
  const snapshot = latestTurnQuery.data;
  const turn =
    shouldProbeLatestTurn &&
    snapshot?.session.id === latestAgentSession.id &&
    snapshot.session.projectId === project.id &&
    snapshot.session.updatedAt === latestAgentSession.updatedAt
      ? latestFailedStarterTurn(snapshot.turns, latestRootThreadId)
      : undefined;
  const sessionId = latestAgentSession?.id;
  const updatedAt = latestAgentSession?.updatedAt;
  const key = useMemo(
    () =>
      JSON.stringify([hostInstanceId, accountScope, draftEpoch, project.id, sessionId, updatedAt]),
    [hostInstanceId, accountScope, draftEpoch, project.id, sessionId, updatedAt],
  );
  if (!latestAgentSession || (!directlyFailed && !turn)) return null;
  const session = latestAgentSession;
  if (key === hidden) return null;
  const copy = getStarterCopy(lang);
  const error = turn?.error ?? session.startError;
  const note =
    error?.code === "auth_required"
      ? copy.loginFailure
      : redactSecrets(error?.message ?? "")
          .split("\n", 1)[0]
          ?.trim() || copy.previousFailureBadge;
  return (
    <div
      data-testid="starter-failed-session-section"
      data-project-id={project.id}
      data-session-id={session.id}
      className="my-[var(--s3u)] flex items-center rounded-[var(--r-xl)] border border-[var(--line)] bg-[var(--s1)] pr-[var(--s2_5u)] text-left hover:border-[var(--ring)]"
    >
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: session.id }}
        data-testid="starter-last-failure-link"
        data-project-id={project.id}
        data-session-id={session.id}
        className="flex min-w-0 flex-1 flex-wrap items-center gap-[var(--s3_5u)] rounded-[var(--r-xl)] p-[var(--s4u)] text-[var(--fg)] focus-visible:outline-2 focus-visible:outline-[var(--ring)]"
      >
        <span className="grid size-[var(--sz-control-md)] shrink-0 place-items-center rounded-[var(--r-md)] bg-[color-mix(in_oklch,var(--needs)_12%,transparent)] text-[var(--needs)]">
          <TriangleAlert className="size-[var(--sz-icon-md)]" aria-hidden="true" />
        </span>
        <span className="min-w-0 flex-1 basis-1/3">
          <strong
            data-testid="starter-last-failure-title"
            className="block truncate text-[length:var(--t-body)]"
          >
            {redactSecrets(session.title || session.purpose || copy.previousFailureBadge)}
          </strong>
          <span className="line-clamp-2 wrap-anywhere text-[length:var(--t-ui)] text-[var(--fg2)]">
            {note}
          </span>
        </span>
        <span className="inline-flex shrink-0 items-center gap-[var(--s1u)] text-[length:var(--t-ui)] font-medium text-[var(--action)]">
          <span className="sr-only sm:not-sr-only">{copy.previousFailureAction}</span>
          <ChevronRight className="size-[var(--sz-icon-sm)]" aria-hidden="true" />
        </span>
      </Link>
      <Button
        type="button"
        variant="ghost"
        size="icon-sm"
        aria-label={copy.dismissFailure}
        onClick={(event) => {
          const card = event.currentTarget.parentElement;
          const next = card?.nextElementSibling;
          const selector = 'button:enabled:not([aria-disabled="true"])';
          const target =
            next instanceof HTMLButtonElement && next.matches(selector)
              ? next
              : next?.querySelector<HTMLButtonElement>(selector);
          target?.focus();
          if (!target || document.activeElement !== target) card?.parentElement?.focus();
          setHidden(key);
        }}
      >
        <X aria-hidden="true" />
      </Button>
    </div>
  );
}
