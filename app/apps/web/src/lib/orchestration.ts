import {
  isSideChatSession,
  type Session,
  type Snapshot,
  type WorkSummary,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useClient } from "./api";
import { isActive } from "./format";
import { useLivePollResolver } from "./live-poll";
import { useSnapshotData } from "./queries";
import { isWorkSession } from "./session-filter";

export const projectStatusKey = (projectId: string) => ["project-status", projectId] as const;

/** A session as a `WorkSummary` (the same shape the status digest uses). */
export function sessionWork(s: Session): WorkSummary {
  return {
    kind: "session",
    id: s.id,
    sessionId: s.id,
    projectId: s.projectId,
    startedBy: s.startedBy,
    purpose: s.purpose,
    workKey: s.workKey,
    scope: s.scope,
    progress: s.progress,
    status: s.status,
    startedAt: s.createdAt,
  };
}

function activeWork(sessions: readonly Session[], projectId: string): WorkSummary[] {
  return sessions
    .filter(
      (s) =>
        s.projectId === projectId &&
        isWorkSession(s) &&
        !isSideChatSession(s) &&
        isActive(s.status),
    )
    .map(sessionWork);
}

const NO_SESSIONS: Snapshot["sessions"] = [];

export function useProjectStatus(projectId: string, enabled = true): { work: WorkSummary[] } {
  const client = useClient();
  const live = useSnapshotData((s) => s.sessions, NO_SESSIONS);
  const liveIds = new Set(live.map((s) => s.id));
  const hasLiveActive = live.some(
    (s) =>
      s.projectId === projectId && isWorkSession(s) && !isSideChatSession(s) && isActive(s.status),
  );
  const resolvePollMs = useLivePollResolver(15_000);
  const { data } = useQuery({
    queryKey: projectStatusKey(projectId),
    queryFn: () => client.orchestration.projectStatus(projectId),
    enabled,
    refetchInterval: (query) => {
      const serverActive = (query.state.data?.sessions ?? []).some(
        (s) =>
          !liveIds.has(s.id) && isWorkSession(s) && !isSideChatSession(s) && isActive(s.status),
      );
      return resolvePollMs(hasLiveActive || serverActive);
    },
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: "always",
  });
  const onlyOnServer = (data?.sessions ?? []).filter((s) => !liveIds.has(s.id));
  return { work: activeWork([...live, ...onlyOnServer], projectId) };
}

/** The `<codeden_status>` digest and notices prepended to role-session messages (§8.4). */
export interface FoldedMessage {
  /** The status digest block (with its tags), when present. */
  status: string | null;
  /** The "Updates since your last turn" list (without the `<codeden_updates>` tags). */
  updates: string | null;
  /** What the sender actually wrote. */
  text: string;
  /** The message is an automatic wake-up for notices, not something a person typed. */
  wake: boolean;
}

const STATUS_RE =
  /^\s*<(?:agentflow|codeden)_status\b[^>]*>[\s\S]*?<\/(?:agentflow|codeden)_status>\s*/;
const UPDATES_RE =
  /^<(?:agentflow|codeden)_updates\b[^>]*>([\s\S]*?)<\/(?:agentflow|codeden)_updates>\s*/;
const TRAILING_UPDATES_RE =
  /\s*<(?:agentflow|codeden)_updates\b[^>]*>([\s\S]*?)<\/(?:agentflow|codeden)_updates>\s*$/;
const TRAILING_STATUS_RE =
  /\s*<(?:agentflow|codeden)_status\b[^>]*>[\s\S]*?<\/(?:agentflow|codeden)_status>\s*$/;
const UPDATES_HEAD = "Updates since your last turn:";
const WAKE_PREFIX = "Automatic wake-up for the updates above.";

/**
 * Split a role-session user message into the injected status, updates and the real text.
 * The server wraps both injected blocks in tags; messages sent before the updates had tags
 * fall back to `legacyUpdatesEnd`. Leading slash commands place the injected blocks at the end.
 */
export function foldDigest(raw: string): FoldedMessage {
  let rest = raw;
  let status: string | null = null;
  let updates: string | null = null;
  const match = STATUS_RE.exec(rest);
  if (match) {
    status = match[0].trim();
    rest = rest.slice(match[0].length);
  }
  const tagged = UPDATES_RE.exec(rest);
  if (tagged) {
    updates = (tagged[1] ?? "").trim();
    rest = rest.slice(tagged[0].length);
  } else if (rest.startsWith(UPDATES_HEAD)) {
    const end = legacyUpdatesEnd(rest);
    updates = rest.slice(0, end).trim();
    rest = rest.slice(end);
  }
  if (status === null && updates === null) {
    const trailingUpdates = TRAILING_UPDATES_RE.exec(rest);
    if (trailingUpdates) {
      updates = (trailingUpdates[1] ?? "").trim();
      rest = rest.slice(0, trailingUpdates.index);
    }
    const trailingStatus = TRAILING_STATUS_RE.exec(rest);
    if (trailingStatus) {
      status = trailingStatus[0].trim();
      rest = rest.slice(0, trailingStatus.index);
    }
  }
  const text = rest.trim();
  return { status, updates, text, wake: text.startsWith(WAKE_PREFIX) };
}

/**
 * Where an untagged updates list (older messages) ends. Notices quote free text in `"…"`,
 * which can span paragraphs, so the list ends at the first blank line outside a quote: where
 * the number of `"` so far is even. If quotes never balance (a stray `"` inside a notice),
 * fall back to the first blank line rather than hiding the sender's text.
 */
export function legacyUpdatesEnd(rest: string): number {
  const first = rest.indexOf("\n\n");
  if (first === -1) return rest.length;
  let quotes = 0;
  let counted = 0;
  for (let blank = first; blank !== -1; blank = rest.indexOf("\n\n", blank + 2)) {
    for (; counted < blank; counted++) if (rest[counted] === '"') quotes++;
    if (quotes % 2 === 0) return blank;
  }
  return first;
}
