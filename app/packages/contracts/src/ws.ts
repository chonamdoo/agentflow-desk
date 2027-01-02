import { z } from "zod";
import { Capabilities } from "./capabilities";
import { AutonomyLevel, ErrorInfo, Id, ProviderId, Timestamp } from "./common";
import { Automation } from "./entities/automation";
import { InboxItem } from "./entities/inbox";
import { Project } from "./entities/project";
import { ItemRecord, Session, Thread, Turn } from "./entities/session";
import { BotRealtimeEvent, RawEventEnvelope } from "./events";
import { HostMode } from "./host-mode";
import { RoleSessionsRef } from "./orchestration";
import { ProviderInfo } from "./provider";
import { RunnerRecord } from "./runners";
import { Settings } from "./settings";
import { UpdateStatus } from "./updates";
import { ScheduledRun } from "./work";

/**
 * Server <-> UI realtime protocol (§6 "Realtime to the UI").
 *
 * 1. The client loads a `Snapshot` over HTTP (`GET /api/snapshot`); it includes the current `seq`.
 * 2. It opens `/ws` and sends `subscribe { fromSeq: snapshot.seq }`.
 * 3. The server sends every event with `seq > fromSeq` (catch-up), then live `events` batches.
 * 4. On reconnect the client subscribes from the last `seq` it applied.
 * 5. If the server cannot serve the gap, it sends `resync`; the client reloads the snapshot.
 */

/** Runner connection state as seen by the server. */
export const RunnerConnectionStatus = z.object({
  state: z.enum(["disabled", "starting", "connected", "disconnected", "incompatible"]),
  runnerId: z.string().nullable(),
  version: z.string().nullable(),
  providers: z.array(ProviderInfo),
  lastError: z.string().nullable(),
  responsive: z.preprocess((v) => (v === null ? false : v), z.boolean().optional()),
});
export type RunnerConnectionStatus = z.infer<typeof RunnerConnectionStatus>;

/** The snapshot carries sessions archived in the last this many days... */
export const SNAPSHOT_ARCHIVED_SESSIONS_DAYS = 7;
/** ...and at most this many of them, the most recently archived. */
export const SNAPSHOT_ARCHIVED_SESSIONS_MAX = 100;

/** Server-scoped monotonic version tracking HTTP and WS `af:` inbox visibility ordering. */
const AfInboxVersion = z.object({
  serverId: z.string().min(1),
  revision: z.int().positive(),
});

export const AfHoldMode = z.enum(["pause", "cancel"]);
export type AfHoldMode = z.infer<typeof AfHoldMode>;

export const AfHoldStateSchema = z.object({
  gen: z.number(),
  mode: AfHoldMode,
  scope: z.enum(["repo", "global"]).optional(),
  drained: z.boolean().optional(),
});
export type AfHoldState = z.infer<typeof AfHoldStateSchema>;

export const AfBoardKitSchema = z.object({
  version: z.string().nullable(),
  digest: z.string().nullable().optional(),
  capabilities: z.array(z.string()).default([]),
  differs_from_machine: z.boolean().nullable().default(false),
});
export type AfBoardKit = z.infer<typeof AfBoardKitSchema>;

export const AfCardSchema = z.object({
  key: z.string(),
  origin: z.string().nullable().optional(),
  title: z.string().nullable().optional(),
  provider: z.string().nullable().optional(),
  host: z.string().nullable().optional(),
  request_id: z.string().nullable().optional(),
  run: z.string().nullable().optional(),
  card_state: z.string(),
  project: z.string().optional(),
  refused: z.string().nullable().optional(),
  cleanup: z.object({ pending: z.array(z.unknown()).default([]) }).optional(),
  /** Epoch milliseconds when the card entered ABORTING, as observed by the server. */
  aborting_since: z.number().optional(),
});
export type AfCard = z.infer<typeof AfCardSchema>;

export const AfBoardRunReviewSlotSchema = z.object({
  reviewer: z.string(),
  model_requested: z.string().nullable().optional(),
  model_observed: z.string().nullable().optional(),
  effort: z.string().nullable().optional(),
  verdict: z.string().nullable().optional(),
  seq: z.number().optional(),
});
export type AfBoardRunReviewSlot = z.infer<typeof AfBoardRunReviewSlotSchema>;

export const AfBoardRunReviewSchema = z.object({
  floor: z.string().nullable().optional(),
  required: z.number().optional(),
  max_parallel: z.number().optional(),
  independence: z.string().nullable().optional(),
  slots: z.array(AfBoardRunReviewSlotSchema).default([]),
});
export type AfBoardRunReview = z.infer<typeof AfBoardRunReviewSchema>;

export const AfRunSchema = z.object({
  run: z.string(),
  project: z.string().optional(),
  desired: z.string().optional(),
  card_state: z.string(),
  worktree: z.string().nullable().optional(),
  attempt: z
    .object({
      task: z.string(),
      n: z.number(),
    })
    .nullable()
    .optional(),
  lock: z
    .object({
      held: z.boolean(),
      pid: z.number().optional(),
      verb: z.string().optional(),
      age_s: z.number().optional(),
    })
    .optional(),
  cleanup: z
    .object({
      pending: z.array(z.unknown()).default([]),
      recovery: z.array(z.string()).default([]),
    })
    .optional(),
  scope: z
    .object({
      grade: z.string().optional(),
      containment: z.string().optional(),
      root: z.string().nullable().optional(),
      frozen: z.boolean().optional(),
      leaves: z.array(z.unknown()).optional(),
    })
    .optional(),
  actions: z.array(z.record(z.string(), z.unknown())).optional(),
  waiting: z
    .object({
      kind: z.string(),
      since: z.number().optional(),
      retry_at: z.number().nullable().optional(),
      retries: z.number().optional(),
      argv: z.array(z.string()).nullable().optional(),
    })
    .optional(),
  review: AfBoardRunReviewSchema.nullable().optional(),
});
export type AfRun = z.infer<typeof AfRunSchema>;

export const AfPrSchema = z.object({
  run: z.string(),
  sha: z.string(),
  url: z.string(),
  merged: z.boolean(),
});
export type AfPr = z.infer<typeof AfPrSchema>;

export const AfCapacitySchema = z.object({
  max_live_runs: z.number().int().nonnegative(),
  counted: z.number().int().nonnegative(),
});
export type AfCapacity = z.infer<typeof AfCapacitySchema>;

export const AfPresetSummarySchema = z.object({
  name: z.string(),
  provider: ProviderId,
  model: z.string().optional(),
  effort: z.string().optional(),
  autonomy: z.string().optional(),
});
export type AfPresetSummary = z.infer<typeof AfPresetSummarySchema>;

export const AfUnregisteredScopeSchema = z.object({
  leaf: z.string(),
  project: z.string().nullable().optional(),
  path: z.string().nullable().optional(),
  run: z.string().nullable().optional(),
  members: z.number().int().nonnegative().optional(),
  supervisor_alive: z.boolean().optional(),
});
export type AfUnregisteredScope = z.infer<typeof AfUnregisteredScopeSchema>;

export const AfStartRequestSchema = z.object({
  request_id: z.string(),
  origin: z.string().optional(),
  run: z.string().nullable().optional(),
  title: z.string().nullable().optional(),
  provider: z.string().nullable().optional(),
  state: z.string(),
  refused: z.string().nullable().optional(),
});
export type AfStartRequest = z.infer<typeof AfStartRequestSchema>;

export const AfProjectStateSchema = z.object({
  id: z.string(),
  path: z.string(),
  kit: AfBoardKitSchema.nullable().optional(),
  cards: z.array(AfCardSchema).default([]),
  runs: z.array(AfRunSchema).default([]),
  requests: z.array(AfStartRequestSchema).optional(),
  prs: z.array(AfPrSchema).optional(),
  capacity: AfCapacitySchema.nullable().optional(),
  hold: AfHoldStateSchema.nullable().optional(),
  scope: z
    .object({
      grade: z.string().optional(),
      containment: z.string().optional(),
      root: z.string().nullable().optional(),
    })
    .nullable()
    .optional(),
  /** Host recovery timer availability reported by `af doctor`. */
  recovery: z.object({ timer: z.boolean() }).nullable().optional(),
  state_root: z.string().optional(),
  state_root_mismatch: z.boolean().optional(),
});
export type AfProjectState = z.infer<typeof AfProjectStateSchema>;

export const AfAttachBlockedSchema = z.object({
  project: z.string(),
  card: z.string(),
  run: z.string().nullable(),
  code: z.string(),
  until: Timestamp.nullable(),
  count: z.int().nonnegative().nullable(),
  inbox_id: z.string().nullable(),
});
export type AfAttachBlocked = z.infer<typeof AfAttachBlockedSchema>;

export const AfAttachStateSchema = z.object({
  running: z.boolean(),
  host_id: z.string().nullable(),
  reason: z.string().nullable(),
  active_runs: z.array(z.string()),
  blocked: z.array(AfAttachBlockedSchema),
});
export type AfAttachState = z.infer<typeof AfAttachStateSchema>;

export const AfStateSchema = z.object({
  state_root: z.string().nullable().optional(),
  host_state_root: z.string().nullable().optional(),
  state_root_mismatch: z.boolean().optional(),
  state_root_warning: z.string().nullable().optional(),
  hold: AfHoldStateSchema.nullable().optional(),
  /** Host scope summary reported by `af doctor`. */
  scope: z
    .object({
      grade: z.string().optional(),
      containment: z.string().optional(),
      root: z.string().nullable().optional(),
    })
    .nullable()
    .optional(),
  /** Host recovery timer availability reported by `af doctor`. */
  recovery: z.object({ timer: z.boolean() }).nullable().optional(),
  presets: z.array(AfPresetSummarySchema).optional(),
  unregistered_scopes: z.array(AfUnregisteredScopeSchema).optional(),
  projects: z.array(AfProjectStateSchema).default([]),
  cards: z.array(AfCardSchema).default([]),
  runs: z.array(AfRunSchema).default([]),
  attach: AfAttachStateSchema.optional(),
});
export type AfState = z.infer<typeof AfStateSchema>;

export const PolicyAutonomySource = z.enum([
  "request",
  "project_override",
  "global_default",
  "role_default",
  "automation_approved",
  "surface_default",
]);
export type PolicyAutonomySource = z.infer<typeof PolicyAutonomySource>;

export const PolicyAutonomyRestrictionReason = z.enum([
  "plan_mode",
  "role_read_only",
  "owner_cap",
  "unattended_cap",
  "blackbox_cap",
  "parent_cap",
  "non_owner_grant",
]);
export type PolicyAutonomyRestrictionReason = z.infer<typeof PolicyAutonomyRestrictionReason>;

export const PolicyAutonomyRestriction = z.object({
  reason: PolicyAutonomyRestrictionReason,
  cap: AutonomyLevel,
});
export type PolicyAutonomyRestriction = z.infer<typeof PolicyAutonomyRestriction>;

export const PolicySurface = z.enum(["session", "bot", "room", "automation", "workflow", "swarm"]);
export type PolicySurface = z.infer<typeof PolicySurface>;

export const ExecutionDecision = z.object({
  allowed: z.boolean(),
  code: z.string().nullable(),
  reason: z.string().nullable(),
  effectiveAutonomy: AutonomyLevel.nullable(),
  requestedAutonomy: AutonomyLevel.optional(),
  requestedAutonomySource: PolicyAutonomySource.optional(),
  autonomyRestrictions: z.array(PolicyAutonomyRestriction).optional(),
});
export type ExecutionDecision = z.infer<typeof ExecutionDecision>;

/** Everything the app shell needs on load. Transcripts are loaded per session. */
export const SnapshotProviderCapabilities = z.looseObject({
  reasoningEffort: z.boolean().optional(),
  routingTools: z.boolean().optional(),
  autoFallback: z.boolean().optional(),
  afCodingDelegation: z.boolean().optional(),
  af_coding_delegation: z.boolean().optional(),
  readOnly: z.boolean().optional(),
  mcpSse: z.boolean().optional(),
  mcpSseInstalls: z.boolean().optional(),
  skillSwitches: z.boolean().optional(),
  officialLogin: z.boolean().optional(),
  identityVerification: z.boolean().optional(),
  isolatedMultiProfile: z.boolean().optional(),
  individualLogout: z.boolean().optional(),
  concurrentMultiAccount: z.boolean().optional(),
  perAccountUsageSource: z.boolean().optional(),
  latestVersionCheck: z.boolean().optional(),
  optInAutoUpdate: z.boolean().optional(),
});
export type SnapshotProviderCapabilities = z.infer<typeof SnapshotProviderCapabilities>;

export const SubagentFormat = z.enum(["markdown_frontmatter", "toml", "none"]);
export type SubagentFormat = z.infer<typeof SubagentFormat>;

export const SnapshotProviderDescriptor = z.looseObject({
  id: z.string().min(1),
  botBindingHarness: z.string().optional(),
  displayName: z.string().optional(),
  loginDeferredToSession: z.boolean().optional(),
  aliases: z.array(z.string()).optional(),
  enabled: z.boolean().optional(),
  setupLabel: z.string().optional(),
  loginCommand: z.string().nullish(),
  cliSyncSupported: z.boolean().optional(),
  minUsageIntervalSecs: z.number().int().nonnegative().optional(),
  skillsDir: z.string().nullish(),
  projectSkillsDir: z.string().nullish(),
  subagentDir: z.string().nullish(),
  subagentFormat: SubagentFormat.optional(),
  capabilities: SnapshotProviderCapabilities.optional(),
});
export type SnapshotProviderDescriptor = z.infer<typeof SnapshotProviderDescriptor>;

export const Snapshot = z.object({
  seq: z.int().nonnegative(),
  serverVersion: z.string(),
  generatedAt: Timestamp,
  settings: Settings,
  projects: z.array(Project),
  /**
   * Every session that isn't archived, plus the recently archived ones
   * (`SNAPSHOT_ARCHIVED_SESSIONS_DAYS`, at most `SNAPSHOT_ARCHIVED_SESSIONS_MAX`), oldest first.
   * Older archived sessions are fetched when needed: one by id (`GET /api/sessions/:id`), or a
   * project's a page at a time (`GET /api/projects/:id/sessions/archived`). So a live
   * `session.updated` for a session the client doesn't have is one archived before that window.
   */
  sessions: z.array(Session),
  /**
   * How many archived agent sessions each project has, by project id: all of them, not only
   * those in `sessions`. Projects without any are left out.
   */
  archivedSessionCounts: z.record(Id, z.int().nonnegative()).default({}),
  inbox: z.array(InboxItem),
  /** Monotonic version identifying when this snapshot's `af:` inbox slice was computed. */
  afInboxVersion: AfInboxVersion.optional(),
  automations: z.array(Automation),
  /** Upcoming scheduled runs across projects (§8.4 Now / Next). */
  scheduled: z.array(ScheduledRun).default([]),
  /** The orchestrator and PM sessions (§8.1), also present in `sessions`. */
  roleSessions: RoleSessionsRef.optional(),
  /** The home runner's connection, the one the shell shows (§4.2). */
  runner: RunnerConnectionStatus,
  /** Every runner the server drives, the home runner first, with its live state. */
  runners: z.array(RunnerRecord).default([]),
  af: AfStateSchema.optional(),
  hostMode: HostMode.optional(),
  features: z.object({ automations: z.boolean().optional() }).optional(),
  capabilities: Capabilities.optional().catch(undefined),
  executionMatrix: z
    .record(
      ProviderId,
      z.record(
        z.enum(["session", "bot", "room", "automation", "workflow", "swarm"]),
        ExecutionDecision,
      ),
    )
    .optional()
    .catch(undefined),
  providers: z.array(SnapshotProviderDescriptor).optional(),
});
export type Snapshot = z.infer<typeof Snapshot>;

/**
 * One session's transcript (`GET /api/sessions/:id/snapshot`): the whole session, or with
 * `SessionSnapshotQuery.turns` the latest root turns only (and the subagent threads they hold).
 */
export const SessionSnapshot = z.object({
  seq: z.int().nonnegative(),
  session: Session,
  threads: z.array(Thread),
  turns: z.array(Turn),
  items: z.array(ItemRecord),
  /**
   * Root-thread turns that started before the earliest one included, left out of this snapshot
   * (load them with `before`). Always 0 for the whole session or with `countEarlier: false`.
   */
  earlierTurns: z.int().nonnegative().default(0),
  /** Whether earlier root turns exist, including when `countEarlier: false` omits the count. */
  hasMoreTurns: z.boolean().optional(),
  focused: z
    .object({
      threads: z.array(Thread),
      turns: z.array(Turn),
      items: z.array(ItemRecord),
    })
    .optional(),
});
export type SessionSnapshot = z.infer<typeof SessionSnapshot>;

export const ClientSubscribe = z.object({
  type: z.literal("subscribe"),
  /** Deliver events with `seq > fromSeq`. */
  fromSeq: z.int().nonnegative(),
  /** Restrict to these sessions (plus global events); omitted means everything. */
  sessionIds: z.array(Id).optional(),
});

export const ClientToServerMessage = z.discriminatedUnion("type", [
  ClientSubscribe,
  z.object({ type: z.literal("unsubscribe") }),
  z.object({ type: z.literal("ping"), id: z.string() }),
]);
export type ClientToServerMessage = z.infer<typeof ClientToServerMessage>;

export const BotEventMessage = z.object({
  type: z.literal("bot_event"),
  event: BotRealtimeEvent,
});
export type BotEventMessage = z.infer<typeof BotEventMessage>;

export const WorkTasksEventMessage = z.object({
  type: z.literal("work_tasks"),
  action: z.literal("updated"),
  projectId: Id,
  sessionId: Id,
  revision: z.string(),
  at: Timestamp,
});
export type WorkTasksEventMessage = z.infer<typeof WorkTasksEventMessage>;

export const SessionSchedulesEventMessage = z.object({
  type: z.literal("session_schedules"),
  action: z.literal("updated"),
  projectId: Id.nullable().optional(),
  sessionId: Id,
  revision: z.string(),
  at: Timestamp,
});
export type SessionSchedulesEventMessage = z.infer<typeof SessionSchedulesEventMessage>;

export const SessionAgentsEventMessage = z.object({
  type: z.literal("session_agents"),
  action: z.literal("updated"),
  projectId: Id.nullable().optional(),
  sessionId: Id,
  revision: z.string(),
  at: Timestamp,
});
export type SessionAgentsEventMessage = z.infer<typeof SessionAgentsEventMessage>;

export const ServerToClientMessage = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("hello"),
    protocolVersion: z.int().positive(),
    serverVersion: z.string(),
    seq: z.int().nonnegative(),
    connectionId: z.string().optional(),
  }),
  /**
   * Ordered batch of events. Payloads are sent raw; parse with `EventEnvelope` and skip
   * unknown types so older clients survive newer servers.
   */
  z.object({ type: z.literal("events"), events: z.array(RawEventEnvelope) }),
  /** The client must reload its snapshot and resubscribe from `seq`. */
  z.object({
    type: z.literal("resync"),
    reason: z.enum(["gap", "too_far_behind", "server_restarted", "projection_updated"]),
    seq: z.int().nonnegative(),
  }),
  /**
   * A runner's connection changed (ephemeral; not in the event log). `runner` is the home
   * runner's status; `runners` lists every runner with its live state.
   */
  z.object({
    type: z.literal("runner"),
    runner: RunnerConnectionStatus,
    runners: z.array(RunnerRecord).optional(),
  }),
  /** Update check or self-update progress changed (ephemeral; not in the event log, §16). */
  z.object({ type: z.literal("update"), update: UpdateStatus }),
  /** Up to 1,000 open DB inbox items merged with live computed `af:` items (`[]` when empty). */
  z.object({
    type: z.literal("inbox"),
    items: z.array(InboxItem),
    /** Monotonic version identifying when this broadcast's `af:` inbox slice was computed. */
    afInboxVersion: AfInboxVersion.optional(),
  }),
  BotEventMessage,
  WorkTasksEventMessage,
  SessionSchedulesEventMessage,
  SessionAgentsEventMessage,
  z.object({ type: z.literal("pong"), id: z.string() }),
  z.object({ type: z.literal("error"), error: ErrorInfo }),
]);
export type ServerToClientMessage = z.infer<typeof ServerToClientMessage>;

/** `GET /api/health` response (unauthenticated, used by the CLI to find a running server). */
export const HealthResponse = z.object({
  ok: z.literal(true),
  name: z.enum(["agentflow", "codeden"]),
  version: z.string(),
  uptimeSec: z.number().nonnegative(),
  instanceId: z.string().min(1).optional(),
  hostMode: HostMode.optional(),
});
export type HealthResponse = z.infer<typeof HealthResponse>;
