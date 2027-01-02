import { z } from "zod";
import { WireTurnKind } from "../agent-events";
import { SessionChecks } from "../checks";
import {
  AutonomyLevel,
  ErrorInfo,
  GitHubIssueRef,
  GitHubPrRef,
  Id,
  ProviderId,
  ReasoningEffort,
  Role,
  Timestamp,
} from "../common";
import { Item } from "../items";
import { McpServerState } from "../mcp-status";
import { AfScope } from "../provider";
import { ProviderAccountId } from "../provider-accounts";
import { StartedBy, workFields } from "../work";
import { SessionResult } from "../workbench";

/**
 * Session lifecycle.
 * - `created`: row exists, nothing started on a runner yet.
 * - `queued`: waiting behind conflicting work (§8.4 `wait`).
 * - `starting`: workspace prepared / provider process launching.
 * - `running`: a turn is in progress.
 * - `waiting`: blocked on the user (approval or question).
 * - `idle`: between turns, ready for input.
 * - `interrupted`: cut off (runner restart, crash); resumable.
 * - `completed` / `failed` / `stopped`: terminal.
 */
const SessionStatusCore = z.enum([
  "created",
  "queued",
  "starting",
  "running",
  "waiting",
  "idle",
  "interrupted",
  "completed",
  "failed",
  "stopped",
]);
export const SessionStatus = Object.assign(
  z
    .union([SessionStatusCore, z.literal("archived")])
    .transform((v): z.infer<typeof SessionStatusCore> => (v === "archived" ? "stopped" : v)),
  { options: SessionStatusCore.options },
);
export type SessionStatus = z.infer<typeof SessionStatus>;

/**
 * The statuses of a session that is working or about to: not started yet (`created`, `queued`,
 * `starting`), in a turn (`running`) or blocked on the user (`waiting`). It is the one list the
 * server and the UI share: such a session counts as running or queued work for conflict
 * detection (§8.4), its worktree is never cleaned up (§9), and its project can't be archived
 * until it is stopped (§13).
 */
export const ACTIVE_SESSION_STATUSES: readonly SessionStatus[] = [
  "created",
  "queued",
  "starting",
  "running",
  "waiting",
];

/** Whether a session is working or about to (`ACTIVE_SESSION_STATUSES`). */
export const isActiveSession = (session: { status: SessionStatus }): boolean =>
  ACTIVE_SESSION_STATUSES.includes(session.status);

/**
 * How a session was made from another one: `fork` continues the source's conversation through
 * the provider's native fork; `handoff` starts a new conversation, possibly on another
 * provider, from a brief of the source's work; `review` is a read-only session, often on
 * another provider, that reviews the source's changes from a review brief (§9). All start from
 * the source's code.
 */
export const ForkKind = z.enum(["fork", "handoff", "review", "side_chat"]);
export type ForkKind = z.infer<typeof ForkKind>;

export const isSideChatSession = (
  session: { forkedFrom?: { kind?: ForkKind } | null } | null | undefined,
): boolean => session?.forkedFrom?.kind === "side_chat";

/**
 * Where a forked, handed-off or reviewing session came from: the source session and the
 * checkpoint its worktree started from (null when the source had none yet). The source is left
 * as it was.
 */
export const ForkOrigin = z.object({
  sessionId: Id,
  checkpoint: z.int().nonnegative().nullable(),
  /**
   * A fork, a handoff or a review; absent on forks recorded before handoffs existed, so means
   * `fork`.
   */
  kind: ForkKind.optional(),
  /**
   * The source's turn the fork was taken at ("Fork from here"): its conversation ends with
   * that turn and its code is that turn's checkpoint. Absent or null: the source's latest
   * moment.
   */
  turnId: Id.nullable().optional(),
  /**
   * That turn's number among the source's own turns (1 is its first), counted when it was
   * forked. Checkpoint numbers can differ from it (a checkpoint that failed to write takes no
   * number), so this is what to show as "turn N". Absent when unknown.
   */
  turnNumber: z.int().positive().nullable().optional(),
  /**
   * Who started the work the session continues, when it wasn't the user: the source's
   * `startedBy`, or the one the source recorded here when it was itself forked or handed off.
   * The new session is the user's, but the work and any issue text in it are still the
   * factory's, an automation's or a PM's, so PR feedback goes by this and trusts it no more than
   * the source. Absent: the user's (and on sessions recorded before it existed).
   */
  startedBy: StartedBy.optional(),
});
export type ForkOrigin = z.infer<typeof ForkOrigin>;

export const SessionMode = z.enum(["code", "general", "ideation", "doc"]);
export type SessionMode = z.infer<typeof SessionMode>;

export const EVERYDAY_SESSION_MODES: readonly SessionMode[] = ["general", "ideation", "doc"];

export const EverydayLens = z.enum([
  "free_brainstorm",
  "devils_advocate",
  "decision_2x2",
  "writing_planning",
  "life_career_ops",
]);
export type EverydayLens = z.infer<typeof EverydayLens>;

export const isEverydaySessionMode = (mode?: SessionMode | null): boolean =>
  mode === "general" || mode === "ideation" || mode === "doc";

export const isEverydaySession = (session: { sessionMode?: SessionMode | null }): boolean =>
  isEverydaySessionMode(session.sessionMode);

export const LIMIT_RESUME_REASONS = [
  "setting_off",
  "reset_unknown",
  "attempts_exhausted",
  "stopped",
  "expired",
  "account_changed",
  "policy_denied",
  "notify_only",
  "cancelled",
] as const;
export const LimitResumeReason = z.enum(LIMIT_RESUME_REASONS);
export type LimitResumeReason = z.infer<typeof LimitResumeReason>;

export const LimitResume = z.discriminatedUnion("state", [
  z.object({
    state: z.literal("scheduled"),
    failedTurnId: Id,
    resumeAt: Timestamp,
    reason: z.null().optional(),
    revision: z.string().min(1).optional(),
  }),
  z.object({
    state: z.literal("not_scheduled"),
    failedTurnId: Id,
    resumeAt: z.null().optional(),
    reason: z.string().min(1),
  }),
]);
export type LimitResume = z.infer<typeof LimitResume>;

export const LIMIT_NOTIFICATION_REASONS = [
  "setting_off",
  "reset_unknown",
  "cancelled",
  "stopped",
  "expired",
  "account_changed",
  "policy_denied",
  "auto_resume_active",
] as const;
export const LimitNotificationReason = z.enum(LIMIT_NOTIFICATION_REASONS);
export type LimitNotificationReason = z.infer<typeof LimitNotificationReason>;

export const LimitNotification = z.discriminatedUnion("state", [
  z.object({
    state: z.literal("scheduled"),
    failedTurnId: Id,
    notifyAt: Timestamp,
    notifiedAt: z.null().optional(),
    reason: z.null().optional(),
    revision: z.string().min(1).optional(),
  }),
  z.object({
    state: z.literal("notified"),
    failedTurnId: Id,
    notifyAt: z.null().optional(),
    notifiedAt: Timestamp,
    reason: z.null().optional(),
  }),
  z.object({
    state: z.literal("not_scheduled"),
    failedTurnId: Id,
    notifyAt: z.null().optional(),
    notifiedAt: z.null().optional(),
    reason: z.string().min(1),
  }),
]);
export type LimitNotification = z.infer<typeof LimitNotification>;

export const CONTEXT_HANDOFF_NOTICE_CODE = "context_handoff";

export const ContextHandoffHop = z.object({
  provider: z.string().min(1),
  model: z.string().nullable().optional(),
  accountId: z.string().nullable().optional(),
  accountDisplayName: z.string().nullable().optional(),
  switchedAt: Timestamp,
});
export type ContextHandoffHop = z.infer<typeof ContextHandoffHop>;

export const SessionContextHandoff = z.object({
  seqIndex: z.number().int().positive(),
  sources: z.array(ContextHandoffHop),
  target: ContextHandoffHop,
  updatedAt: Timestamp,
});
export type SessionContextHandoff = z.infer<typeof SessionContextHandoff>;

/** An agent session of any role (§8.1). */
export const Session = z.object({
  id: Id,
  /** Null for the orchestrator. */
  projectId: Id.nullable(),
  role: Role,
  sessionMode: SessionMode.optional(),
  lens: EverydayLens.nullable().optional(),
  /** The session that started this one (PM for agents, orchestrator for PMs). */
  parentSessionId: Id.nullable(),
  /** Who/why/what (§8.4): startedBy, purpose, workKey, scope, progress. */
  ...workFields,
  title: z.string().nullable(),
  provider: ProviderId,
  accountId: ProviderAccountId.nullable().optional(),
  hostLoginInUse: z.boolean().optional(),
  model: z.string().nullable(),
  effort: ReasoningEffort.nullable(),
  serviceTier: z.string().min(1).nullable().optional(),
  autonomy: AutonomyLevel,
  effectiveAutonomy: AutonomyLevel.optional(),
  /**
   * True while the session is planning (where the provider reports `capabilities.planMode`):
   * the agent explores and proposes a plan, and implements only once the plan is approved.
   * Absent means false.
   */
  planMode: z.boolean().optional(),
  /**
   * The project's checks, frozen when the session was created, and whether it keeps going
   * until they pass (§9 Project checks). Absent or null: the project had no checks then (or the
   * session predates them), so there is nothing to run.
   */
  checks: SessionChecks.nullable().optional(),
  status: SessionStatus,
  /** Directory the agent runs in. */
  cwd: z.string(),
  /** Set when the session owns a worktree under `~/.codeden/wt/`. */
  worktreePath: z.string().nullable(),
  branch: z.string().nullable(),
  baseBranch: z.string().nullable(),
  issue: GitHubIssueRef.nullable(),
  pr: GitHubPrRef.nullable(),
  /** Provider resume token (session/thread id). */
  resumeToken: z.string().nullable(),
  /** Runner currently hosting the session. */
  runnerId: z.string().nullable(),
  automationRunId: Id.nullable(),
  /** The session's root thread, once the provider started it. */
  rootThreadId: Id.nullable(),
  /** Structured result from the agent's `finish` tool, once reported. */
  result: SessionResult.nullable().optional(),
  /** When the session was archived: hidden from the sidebar, its worktree cleaned up. */
  archivedAt: Timestamp.nullable().optional(),
  pinnedAt: Timestamp.nullable().optional(),
  /**
   * When CodeDen removed the session's worktree (archive or inactivity cleanup). The branch and
   * checkpoints stay; the worktree is recreated from the branch on the next message.
   */
  worktreeRemovedAt: Timestamp.nullable().optional(),
  /** Set when the session was forked from another one (its conversation and code). */
  forkedFrom: ForkOrigin.nullable().optional(),
  /**
   * Why the provider last refused to open the session, as the runner reported it (code
   * `open_failed`), with its `kind` when the provider classified it: `setup` for a CLI too old to
   * run, `auth` for one that isn't signed in. Absent or null when no open failed.
   */
  startError: ErrorInfo.nullable().optional(),
  /**
   * The session's MCP servers and their live state, as its provider last reported them
   * (`capabilities.mcpStatus`, `session.updated.mcpServers`). Absent or null: not reported, e.g.
   * a provider without the capability or a session that hasn't started.
   */
  mcpServers: z.array(McpServerState).nullable().optional(),
  af_run: z.string().nullable().optional(),
  afScope: AfScope.nullable().optional(),
  limitResume: LimitResume.nullable().optional(),
  limitNotification: LimitNotification.nullable().optional(),
  contextHandoff: SessionContextHandoff.nullable().optional(),
  createdAt: Timestamp,
  updatedAt: Timestamp,
  endedAt: Timestamp.nullable(),
});
export type Session = z.infer<typeof Session>;

/** Thread projection (§6 `threads`). */
export const Thread = z.object({
  id: Id,
  sessionId: Id,
  parentThreadId: Id.nullable(),
  parentItemId: Id.nullable(),
  title: z.string().nullable(),
  agentType: z.string().nullable(),
  createdAt: Timestamp,
});
export type Thread = z.infer<typeof Thread>;

export const TurnStatus = z.enum(["running", "completed", "failed", "interrupted"]);
export type TurnStatus = z.infer<typeof TurnStatus>;

const RUNNING_TURN_STATUS_ALIASES = new Set(["starting", "queued"]);

export const WireTurnStatus = z.preprocess(
  (value) =>
    typeof value === "string" && RUNNING_TURN_STATUS_ALIASES.has(value) ? "running" : value,
  TurnStatus,
);

/** Turn projection (§6 `turns`). */
export const Turn = z.object({
  id: Id,
  threadId: Id,
  sessionId: Id,
  status: WireTurnStatus,
  startedAt: Timestamp,
  rowId: z.int().positive().optional(),
  completedAt: Timestamp.nullable(),
  error: ErrorInfo.nullable(),
  /**
   * The provider's position at the end of this turn (`forkPoint` on its end event): the
   * conversation can be forked through this turn. Absent or null when it can't, e.g. a turn
   * recorded before CodeDen kept these, or a provider that doesn't report them.
   */
  forkPoint: z.string().nullable().optional(),
  /** What the turn was for (`kind` on its `turn.started`). Absent or null: `work`. */
  kind: WireTurnKind.nullable().optional(),
  stopReason: z.string().nullable().optional(),
});
export type Turn = z.infer<typeof Turn>;

/** Item projection (§6 `items`): the latest state of an item plus its location. */
export const ItemRecord = z.object({
  sessionId: Id,
  threadId: Id,
  turnId: Id,
  /** Order within the thread. */
  position: z.int().nonnegative(),
  item: Item,
  createdAt: Timestamp,
  updatedAt: Timestamp,
});
export type ItemRecord = z.infer<typeof ItemRecord>;
