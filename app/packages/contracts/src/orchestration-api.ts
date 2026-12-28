import { z } from "zod";
import {
  DuplicateTurnStatus,
  MessageDeliveryStatus,
  StartSessionRequest,
  StartSessionResponse,
} from "./api";
import { CheckRounds } from "./checks";
import { AutonomyLevel, Id, ReasoningEffort } from "./common";
import { InboxItemStatus } from "./entities/inbox";
import { Session } from "./entities/session";
import { UnpushedWork } from "./execution";
import { UserInput } from "./input";
import { ConflictRecord, NoticeTarget } from "./orchestration";
import { MaterialRef } from "./project-materials";
import { ConflictDecision } from "./work";

export const PlannedWorkflow = z.object({
  selector: z.string().min(1),
  label: z.string().min(1),
  disposition: z.string().nullable(),
  sha256: z.string().min(1),
});
export type PlannedWorkflow = z.infer<typeof PlannedWorkflow>;

export const ProposedSwarmBatches = z.object({
  batches: z.array(
    z.object({
      batchId: Id,
      planSha: z.string(),
      state: z.literal("proposed"),
      baseOid: z.string(),
      slices: z.array(
        z.object({
          ref: z.string(),
          task: z.string().min(1).optional(),
          ownedPaths: z.array(z.string()),
          provider: z.string(),
          model: z.string(),
          effort: z.string().nullable(),
          acceptanceCommand: z.string(),
          composition: PlannedWorkflow.nullable().optional(),
        }),
      ),
    }),
  ),
});
export type ProposedSwarmBatches = z.infer<typeof ProposedSwarmBatches>;

export const SwarmBatchDecision = z.object({
  slices: z.array(z.object({ sliceId: Id, state: z.string(), afRunId: z.string().nullable() })),
  dispatchError: z.object({ code: z.string(), message: z.string() }).optional(),
});
export type SwarmBatchDecision = z.infer<typeof SwarmBatchDecision>;

/** HTTP shapes for the orchestrator and PM chats, notices and conflicts (`/api/orchestration`). */

/** `GET|POST /api/orchestration/orchestrator` and `.../projects/:id/pm`. */
export const RoleSessionResponse = z.object({ session: Session.nullable() });
export type RoleSessionResponse = z.infer<typeof RoleSessionResponse>;

export const HomeWorkCardRef = z.object({
  requestId: z.string().min(1).max(128),
  projectId: Id,
  projectName: z.string().min(1).max(200),
  sessionId: Id,
  status: MessageDeliveryStatus,
  title: z.string().min(1).max(200),
});
export type HomeWorkCardRef = z.infer<typeof HomeWorkCardRef>;

/** `POST .../orchestrator/messages` and `.../projects/:id/pm/messages`. */
export const RoleMessageRequest = z.object({
  input: UserInput,
  whenBusy: z.enum(["queue", "steer", "reject"]).default("queue"),
  targetProjectId: Id.optional(),
  requestId: z.string().min(1).max(128).optional(),
  clientMessageId: z.string().trim().min(1).max(256).optional(),
});
export type RoleMessageRequest = z.infer<typeof RoleMessageRequest>;
export type RoleMessageRequestInit = z.input<typeof RoleMessageRequest>;

export const RoleMessageResponse = z.union([
  z.object({
    sessionId: Id,
    duplicate: z.literal(true),
    status: DuplicateTurnStatus,
    workCard: HomeWorkCardRef.optional(),
  }),
  z.object({
    sessionId: Id,
    duplicate: z.literal(false).optional(),
    status: MessageDeliveryStatus,
    workCard: HomeWorkCardRef.optional(),
  }),
]);
export type RoleMessageResponse = z.infer<typeof RoleMessageResponse>;

export const HomeProjectRequest = z.object({
  projectId: Id,
  input: UserInput,
  whenBusy: z.enum(["queue", "steer", "reject"]).default("queue"),
  requestId: z.string().min(1).max(128).optional(),
  materialRef: MaterialRef.optional(),
});
export type HomeProjectRequest = z.infer<typeof HomeProjectRequest>;

export const HomeProjectResponse = z.object({
  workCard: HomeWorkCardRef,
});
export type HomeProjectResponse = z.infer<typeof HomeProjectResponse>;

/**
 * `POST /api/orchestration/orchestrator/start-fresh` and `.../projects/:id/pm/start-fresh`
 * ("Start fresh", §8.1): archive the role's current session, read-only and kept, and start a new
 * one under the same work key on the provider and model the settings name. Refused (409) while a
 * turn runs or the session has a question or approval open, and when `sessionId` is no longer
 * the role's current session. A person's action: no MCP tool calls it.
 */
export const StartFreshRoleRequest = z.object({
  /** The role session the person is looking at: the one to archive. */
  sessionId: Id,
});
export type StartFreshRoleRequest = z.infer<typeof StartFreshRoleRequest>;

export const StartFreshRoleResponse = z.object({
  /** The role's new session: empty apart from CodeDen's system prompt; its first turn gets the digest. */
  session: Session,
  /** The archived session, still reachable by its link (and, for a PM, the project's archived list). */
  archivedSessionId: Id.nullish(),
});
export type StartFreshRoleResponse = z.infer<typeof StartFreshRoleResponse>;

/** `GET /api/orchestration/notices` query. */
export const ListNoticesQuery = z.object({
  projectId: Id.optional(),
  target: NoticeTarget.optional(),
  limit: z.coerce.number().int().min(1).max(500).default(100),
});
export type ListNoticesQuery = z.infer<typeof ListNoticesQuery>;

/** `GET /api/conflicts` query. Defaults to open conflicts. */
export const ListConflictsQuery = z.object({
  status: InboxItemStatus.optional(),
  projectId: Id.optional(),
});
export type ListConflictsQuery = z.infer<typeof ListConflictsQuery>;

/**
 * `POST /api/conflicts/:id/resolve`: the decision (wait, skip, join or force with a reason).
 * `start` replaces the request saved with the conflict: the New session draft as it is when the
 * card is answered, so edits made after the first send are what starts. Same project only. It
 * starts under the conflict's work key (edited text never derives another one); for wait, join
 * or force, a `start` that names a different `workKey` is refused with `work_key_changed`: send
 * it again instead, so it is checked for running work.
 */
export const ResolveConflictRequest = ConflictDecision.and(
  z.object({ start: StartSessionRequest.optional() }),
);
export type ResolveConflictRequest = z.infer<typeof ResolveConflictRequest>;
export type ResolveConflictRequestInit = z.input<typeof ResolveConflictRequest>;

export const ResolveConflictResponse = z.object({
  conflict: ConflictRecord,
  result: StartSessionResponse,
});
export type ResolveConflictResponse = z.infer<typeof ResolveConflictResponse>;

/**
 * `PATCH /api/sessions/:id`: change the model, effort, autonomy, plan mode, the checks loop or
 * title mid-session. Model and effort apply on the next turn (a running turn keeps its settings);
 * `null` returns to the role default.
 */
export const CompactionMode = z.enum(["provider", "custom", "inherit"]);
export type CompactionMode = z.infer<typeof CompactionMode>;

export const UpdateSessionRequest = z
  .object({
    model: z.string().min(1).nullable().optional(),
    effort: ReasoningEffort.nullable().optional(),
    serviceTier: z.string().min(1).nullable().optional(),
    /**
     * Autonomy level (§11.2), saved on the session and pushed to the live provider session.
     * It applies from the next tool call when the provider reports `liveAutonomy`, otherwise
     * from the next turn. Approvals already waiting stay waiting.
     */
    autonomy: AutonomyLevel.optional(),
    /**
     * Turn plan mode on or off (agent sessions on a provider with `capabilities.planMode`).
     * Saved on the session and pushed to the live provider session like `autonomy`. Off
     * returns the agent to the session's permission level.
     */
    planMode: z.boolean().optional(),
    /**
     * Keep going until checks pass (§9 Project checks), from the next turn's end. Only for a
     * session with frozen checks (`Session.checks`); the commands themselves never change.
     */
    untilChecksPass: z.boolean().optional(),
    /** Automatic rounds for `untilChecksPass`. */
    checkRounds: CheckRounds.optional(),
    autoCompactMode: CompactionMode.nullable().optional(),
    autoCompactThresholdPercent: z.int().min(1).max(100).nullable().optional(),
    title: z.string().trim().min(1).max(200).optional(),
    pinned: z.boolean().optional(),
  })
  .refine(
    (r) =>
      r.model !== undefined ||
      r.effort !== undefined ||
      r.serviceTier !== undefined ||
      r.autonomy !== undefined ||
      r.planMode !== undefined ||
      r.untilChecksPass !== undefined ||
      r.checkRounds !== undefined ||
      r.autoCompactMode !== undefined ||
      r.autoCompactThresholdPercent !== undefined ||
      r.title !== undefined ||
      r.pinned !== undefined,
    { message: "Nothing to change" },
  );
export type UpdateSessionRequest = z.infer<typeof UpdateSessionRequest>;

/**
 * `POST /api/sessions/:id/archive`: stop the session if it is running, hide it from the
 * sidebar and remove its worktree. The branch and checkpoints stay.
 */
export const ArchiveSessionRequest = z.object({
  /** Remove the worktree even when it has uncommitted changes (those changes are lost). */
  force: z.boolean().default(false),
});
export type ArchiveSessionRequest = z.infer<typeof ArchiveSessionRequest>;

export const WorktreeOrigin = z.enum(["desk_created", "external", "unknown"]);
export type WorktreeOrigin = z.infer<typeof WorktreeOrigin>;

export const WorktreePreservationReason = z.enum([
  "external_origin",
  "unknown_origin",
  "unapproved_repository",
  "identity_unavailable",
  "identity_mismatch",
  "active_session",
  "open_terminal",
  "dirty_files",
  "ignored_files",
  "git_locked",
  "cleanup_busy",
  "open_handles",
  "unsafe_worktree",
  "missing",
  "inspection_failed",
  "session_unarchived",
  "path_changed",
  "already_removed",
]);
export type WorktreePreservationReason = z.infer<typeof WorktreePreservationReason>;

export const WorktreeCleanupOutcome = z.object({
  status: z.enum(["removed", "kept_changes", "skipped_external", "none", "failed"]),
  reason: WorktreePreservationReason.nullish(),
  message: z.string().nullable(),
  unpushed: UnpushedWork.nullish(),
});
export type WorktreeCleanupOutcome = z.infer<typeof WorktreeCleanupOutcome>;

export const ArchiveSessionResponse = z.object({
  session: Session,
  worktree: WorktreeCleanupOutcome,
  seq: z.number().int().optional(),
});
export type ArchiveSessionResponse = z.infer<typeof ArchiveSessionResponse>;

export const DeleteSessionResponse = z.object({
  ok: z.boolean(),
  sessionId: Id,
  purgeQueued: z.boolean().optional(),
  worktree: z
    .object({
      removed: z.boolean(),
      reason: z.string().nullable().optional(),
      path: z.string().nullable().optional(),
    })
    .optional(),
});
export type DeleteSessionResponse = z.infer<typeof DeleteSessionResponse>;

export const WorktreeRemovalTarget = z.object({
  sessionId: Id,
  projectId: Id,
  worktreePath: z.string().min(1),
  origin: WorktreeOrigin,
  expectedFingerprint: z.string().regex(/^[0-9a-f]{64}$/),
});
export type WorktreeRemovalTarget = z.infer<typeof WorktreeRemovalTarget>;

export const RemoveSessionWorktreeRequest = WorktreeRemovalTarget.omit({ origin: true })
  .extend({
    confirm: z.literal(true),
  })
  .strict();
export type RemoveSessionWorktreeRequest = z.infer<typeof RemoveSessionWorktreeRequest>;

export const RemoveSessionWorktreeResponse = z.object({
  session: Session,
  worktree: z.object({
    status: z.literal("removed"),
    reason: z.null(),
    message: z.string().nullable(),
  }),
});
export type RemoveSessionWorktreeResponse = z.infer<typeof RemoveSessionWorktreeResponse>;
