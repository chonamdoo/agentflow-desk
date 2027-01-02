import { z } from "zod";
import { AutonomyLevel, Id, ProviderId, ReasoningEffort, Role, Timestamp } from "./common";
import { ApprovalDecider, ApprovalDecision } from "./items";

/**
 * What a provider can do (§7.1). The UI and orchestration read these flags and never branch
 * on the provider id (Principle 5).
 */
export const KNOWN_OMITTED_MODEL_REASONS = [
  "invalid_entry",
  "empty_id",
  "invalid_id",
  "duplicate_id",
  "unsupported_model",
  "policy_blocked",
] as const;
export type KnownOmittedModelReason = (typeof KNOWN_OMITTED_MODEL_REASONS)[number];

export const OmittedModelReasonSummary = z.object({
  reason: z.string().min(1),
  count: z.int().nonnegative(),
  samples: z.array(z.string()).optional(),
});
export type OmittedModelReasonSummary = z.infer<typeof OmittedModelReasonSummary>;

export const KNOWN_DISCOVERY_FAILURE_KINDS = [
  "auth_required",
  "all_omitted",
  "unavailable",
] as const;
export type KnownDiscoveryFailureKind = (typeof KNOWN_DISCOVERY_FAILURE_KINDS)[number];
export const DiscoveryFailureKind = z.string().min(1);
export type DiscoveryFailureKind = KnownDiscoveryFailureKind | (string & {});

export const ProviderCapabilities = z.object({
  resume: z.boolean().default(false),
  steer: z.boolean().default(false),
  interrupt: z.boolean().default(false),
  approvals: z.boolean().default(false),
  userQuestions: z.boolean().default(false),
  subagents: z.boolean().default(false),
  rollback: z.boolean().default(false),
  fork: z.boolean().default(false),
  images: z.boolean().default(false),
  planMode: z.boolean().default(false),
  reasoningEffort: z.boolean().default(false),
  mcp: z.boolean().default(false),
  skills: z.boolean().default(false),
  /**
   * An autonomy change reaches a running turn from its next tool call. When false (or absent),
   * a running turn keeps its autonomy and the change applies from the next turn.
   */
  liveAutonomy: z.boolean().optional(),
  /**
   * The `read_only` permission level is enforced natively: no file edits, no writing shell
   * commands, no commits or pushes (§11.2). When false (or absent), sessions on this provider
   * cannot use `read_only`.
   */
  readOnly: z.boolean().optional(),
  /**
   * The provider's own apps list the conversations CodeDen starts as the user's history (Codex:
   * the Recents of the Codex apps). The adapter hides them as it goes, and the runner's
   * `provider.history.*` commands find and hide the ones already listed (`./provider-history`).
   * False or absent: the provider's apps don't list them, or CodeDen can't hide them.
   */
  vendorHistory: z.boolean().optional(),
  /**
   * The provider runs with no sign-in, API key or file from this machine, so a sandbox's runner
   * can host it (the Fake provider). Until provider credentials can be delivered into sandboxes
   * (`docs/remote-runners.md` §14), only such providers run in a `docker` project's sessions.
   * False or absent: it needs credentials.
   */
  credentialFree: z.boolean().optional(),
  /**
   * The conversation can be compacted on demand (`ProviderSession.compact`, the runner's
   * `session.compact`): the provider summarizes its history to free up context, as a turn of its
   * own. False or absent: only the provider's own automatic compaction runs.
   */
  compact: z.boolean().optional(),
  discoveryStatus: z.enum(["live", "pending", "failed"]).optional().catch(undefined),
  discoveryError: z.string().nullable().optional().catch(undefined),
  discoveryFailureKind: DiscoveryFailureKind.nullable().optional().catch(undefined),
  omittedModelCount: z.int().nonnegative().optional().catch(undefined),
  omittedModelReasons: z.array(OmittedModelReasonSummary).optional().catch(undefined),
  fetchedAt: z.string().nullable().optional().catch(undefined),
  /**
   * The provider reports each MCP server's live state while the session runs (connected,
   * starting, failed, needs sign-in, disabled) as `session.updated.mcpServers`. False or absent:
   * only the configured servers are known (What's loaded lists them from config, §12.4).
   */
  mcpStatus: z.boolean().optional(),
  /**
   * The provider reports the hooks from the user's own settings that ran in a turn (event,
   * outcome, exit code, output) as `hook_run` items (§12.4). False or absent: hook runs stay out
   * of sight.
   */
  hookRuns: z.boolean().optional(),
  /**
   * `SessionOptions.systemPrompt` reaches the model when the session starts and again on every
   * resume, and stays in force after compaction, so notes such as the token saver (#602) hold for
   * the whole conversation. False or absent: it may reach only the first prompt, so sessions on
   * the provider get no token saver note.
   */
  systemPrompt: z.boolean().optional(),
  oneShot: z.boolean().optional(),
  followups: z.boolean().optional(),
  liveTodoStream: z.boolean().optional(),
  liveSubagentStream: z.boolean().optional(),
  officialLogin: z.boolean().optional(),
  identityVerification: z.boolean().optional(),
  isolatedMultiProfile: z.boolean().optional(),
  individualLogout: z.boolean().optional(),
  concurrentMultiAccount: z.boolean().optional(),
  perAccountUsageSource: z.boolean().optional(),
  latestVersionCheck: z.boolean().optional(),
  optInAutoUpdate: z.boolean().optional(),
});
export type ProviderCapabilities = z.infer<typeof ProviderCapabilities>;

export const ServiceTierInfo = z.object({
  id: z.string().min(1),
  label: z.string().min(1),
  description: z.string().optional(),
});
export type ServiceTierInfo = z.infer<typeof ServiceTierInfo>;

/** A model a provider offers. */
export const ModelInfo = z.object({
  id: z.string(),
  /**
   * The concrete model id this entry runs today, when the provider reports it and it differs
   * from `id` (an alias such as `opus` → `claude-opus-5-5`). Lets a stored full id match the
   * alias entry that covers it.
   */
  resolvedId: z.string().optional(),
  label: z.string(),
  description: z.string().optional(),
  efforts: z.preprocess(
    (v) => (Array.isArray(v) ? v.filter((item) => ReasoningEffort.safeParse(item).success) : v),
    z.array(ReasoningEffort).default([]),
  ),
  defaultEffort: z.preprocess(
    (v) => (ReasoningEffort.safeParse(v).success ? v : undefined),
    ReasoningEffort.optional(),
  ),
  serviceTiers: z.array(ServiceTierInfo).optional(),
  isDefault: z.boolean().optional(),
  contextWindow: z.int().positive().optional(),
});
export type ModelInfo = z.infer<typeof ModelInfo>;

function dropUnreadableModels(raw: unknown): unknown {
  if (!Array.isArray(raw)) return raw;
  return raw.filter((entry) => {
    const parsed = ModelInfo.safeParse(entry);
    if (!parsed.success) {
      const id = typeof entry === "object" && entry !== null ? entry.id : undefined;
      console.error("[contracts] unreadable model entry skipped", {
        id,
        issues: parsed.error.issues,
      });
    }
    return parsed.success;
  });
}

export const ModelInfoList = z.preprocess(dropUnreadableModels, z.array(ModelInfo));

/** Static description of a provider adapter as loaded by a runner. */
export const ProviderInfo = z.object({
  id: ProviderId,
  displayName: z.string(),
  capabilities: ProviderCapabilities,
  models: ModelInfoList.default([]),
});
export type ProviderInfo = z.infer<typeof ProviderInfo>;

/**
 * A copy of a tool that exists on disk but does not run, e.g. an npm shim whose package was
 * removed. Reported so the user can reinstall it or delete the leftover file (§14).
 */
export const BrokenExecutableCode = z.enum([
  "dangling_link",
  "not_executable",
  "shim_target_missing",
  "unknown",
]);
export type BrokenExecutableCode = z.infer<typeof BrokenExecutableCode>;

export const BrokenExecutable = z.object({
  /** The file that was found, e.g. `C:\Users\x\AppData\Roaming\npm\claude.cmd`. */
  path: z.string(),
  code: BrokenExecutableCode.optional().catch("unknown"),
  /** What is wrong, as a phrase that follows the path: "points at a missing package". */
  reason: z.string(),
  /** The file a shim or link points at, when that is what is missing. */
  target: z.string().nullable().optional(),
});
export type BrokenExecutable = z.infer<typeof BrokenExecutable>;

/** A problem found while detecting a provider, with the one action that fixes it (§14). */
export const ProviderIssue = z.object({
  code: z.enum([
    "not_installed",
    /** Found on disk, but no copy runs (see `ProviderStatus.broken`). */
    "broken_install",
    "not_logged_in",
    "login_expiring",
    "version_unsupported",
    "detect_failed",
  ]),
  message: z.string(),
  fix: z
    .object({
      kind: z.enum(["install", "login", "upgrade"]),
      /** Command to run (in an embedded terminal), e.g. `claude auth login`. */
      command: z.string(),
    })
    .optional(),
  /**
   * For `version_unsupported`: the oldest version CodeDen runs at all. Set when sessions can't
   * open on the installed version, so the provider counts as unavailable; absent when the version
   * is only older than the one CodeDen was tested with and still runs.
   */
  minVersion: z.string().optional(),
});
export type ProviderIssue = z.infer<typeof ProviderIssue>;

/** Result of `ProviderAdapter.detect()`: installed? version? logged in? (§14). */
export const ProviderStatus = z.object({
  providerId: ProviderId,
  installed: z.boolean(),
  version: z.string().nullable(),
  executablePath: z.string().nullable(),
  /** `null` when login state could not be determined. */
  loggedIn: z.boolean().nullable(),
  authMethod: z.string().nullable(),
  account: z.string().nullable(),
  loginExpiresAt: Timestamp.nullable(),
  /** False when the installed version is outside the adapter's tested range. */
  supported: z.boolean(),
  issues: z.array(ProviderIssue).default([]),
  /** Copies that were found but do not run, skipped in favour of a working one (if any). */
  broken: z.array(BrokenExecutable).optional(),
  checkedAt: Timestamp,
});
export type ProviderStatus = z.infer<typeof ProviderStatus>;

/** An MCP server handed to a provider session (CodeDen's local proxy, user servers). */
export const McpServerConfig = z.discriminatedUnion("transport", [
  z.object({
    transport: z.literal("http"),
    name: z.string(),
    url: z.url(),
    headers: z.record(z.string(), z.string()).optional(),
    /** Max seconds one tool call may take (long-running tools such as `ask_user`). */
    toolTimeoutSec: z.int().positive().max(86_400).optional(),
    /** Tools of this server run without approval prompts (CodeDen's own tools). */
    trusted: z.boolean().optional(),
  }),
  z.object({
    transport: z.literal("stdio"),
    name: z.string(),
    command: z.string(),
    args: z.array(z.string()).default([]),
    env: z.record(z.string(), z.string()).optional(),
  }),
]);
export type McpServerConfig = z.infer<typeof McpServerConfig>;

/**
 * CodeDen's own credential files, relative to its data directory (§15): the install token the
 * local API accepts, the runner lock holding the runner's bearer token, and the remote access
 * store (password hash and device sessions). An agent that read the tokens could drive CodeDen
 * itself, so agents never read or write these without the user, at any level (§11.2).
 */
export const CODEDEN_CREDENTIAL_FILES = [
  "install-token",
  "runner/runner.json",
  "remote-access.json",
] as const;

/**
 * Marks the copy CodeDen keeps of a data-folder file it could not read before resetting it to
 * defaults: `<file>.invalid-<timestamp>`, next to the file. A copy of a credential file holds the
 * same secrets, so `<credential file>.invalid-*` is guarded like the file itself (§11.2).
 */
export const INVALID_COPY_SUFFIX = ".invalid-";

/**
 * Where the runner keeps each session's private MCP config, relative to CodeDen's data directory
 * (§15): one owner-only folder per session (`<dir>/session-<id>-<random>/`) with its MCP servers,
 * bearer token included, for providers that read them from a file instead of a command line
 * (Claude Code's `--mcp-config <file>`). Removed when the session ends. Another session's token
 * would let an agent call CodeDen as that session's role, so everything in this folder is guarded
 * like `CODEDEN_CREDENTIAL_FILES` (§11.2).
 */
export const CODEDEN_MCP_CONFIG_DIR = "runner/mcp";

export const AfScope = z
  .object({
    run: z.string().optional(),
    task: z.string().optional(),
    project: z.string().optional(),
    role: z.enum(["worker", "planner", "reviewer", "pm", "orchestrator"]).optional(),
    attempt: z.number().int().nonnegative().optional(),
    statusFile: z.string(),
    afPath: z.string().optional(),
    /** Fixed provider CLI arguments persisted in `start.requested.exec_args`. */
    execArgs: z.array(z.string()).optional(),
  })
  .superRefine((val, ctx) => {
    const isRoleScope = val.role === "pm" || val.role === "orchestrator";
    if (isRoleScope) {
      if (!val.project || val.project.length === 0) {
        ctx.addIssue({ code: "custom", message: "project is required for role scope" });
      }
      if (val.run !== undefined || val.attempt !== undefined || val.task !== undefined) {
        ctx.addIssue({
          code: "custom",
          message: "role scope cannot specify run, task, or attempt",
        });
      }
      return;
    }
    if (!val.run || val.run.length === 0) {
      ctx.addIssue({ code: "custom", message: "run is required for worker scope" });
    }
    if (val.attempt === undefined) {
      ctx.addIssue({ code: "custom", message: "attempt is required for worker scope" });
    }
  });
export type AfScope = z.infer<typeof AfScope>;

/** Options for `ProviderAdapter.openSession`. */
export const SessionOptions = z.object({
  /** CodeDen session id. */
  sessionId: Id,
  role: Role,
  /** Working directory (worktree, repo root, or the orchestrator folder). */
  cwd: z.string().min(1),
  model: z.string().optional(),
  effort: ReasoningEffort.optional(),
  autonomy: AutonomyLevel,
  /** Extra system prompt appended to the provider's own. */
  systemPrompt: z.string().optional(),
  /** Provider session/thread id from a previous `resumeToken()`. */
  resumeToken: z.string().optional(),
  /**
   * Provider session/thread id of a conversation to fork as the session opens
   * (`capabilities.fork`): the provider copies it and the session resumes the copy, whose id
   * `resumeToken()` returns at once; the original is untouched. Ignored when `resumeToken` is
   * set, which wins. CodeDen's own forks copy the conversation earlier, in the fork request
   * (`provider.fork`), and so arrive with a `resumeToken`.
   */
  forkFrom: z.string().min(1).optional(),
  mcpServers: z.array(McpServerConfig).default([]),
  /** Extra env vars for the agent process (CodeDen secrets are never included). */
  env: z.record(z.string(), z.string()).optional(),
  /**
   * False: the runner leaves `CI` out of the agent's environment instead of adding `CI=true`
   * (the session's project turned it off, `Project.agentCiEnv`, §4.2). Absent means true.
   */
  ciEnv: z.boolean().optional(),
  /** Extra directories the agent may read/write. */
  additionalDirectories: z.array(z.string()).default([]),
  /**
   * The branch this session owns: the branch of its own worktree, never the base branch. Under
   * Auto the agent may force-push it with a lease (`git push --force-with-lease`) without an
   * approval, for example after a rebase (§11.2).
   */
  ownBranch: z.string().min(1).optional(),
  /** Start in plan mode where supported. */
  planMode: z.boolean().default(false),
  /**
   * No writes to the workspace (orchestrator and PMs, §11.2): file edits and writing commands
   * are denied natively (Claude permission policy, Codex read-only sandbox).
   */
  readOnly: z.boolean().optional(),
  /** MCP tool names or `<prefix>.*` patterns allowed to prompt for approval in a read-only session. */
  allowedMcpTools: z.array(z.string().min(1)).optional(),
  /**
   * CodeDen's data directory (§6). Touching its credential files (`CODEDEN_CREDENTIAL_FILES`)
   * asks at every level and is refused for read-only sessions (§11.2, §15); `$CODEDEN_HOME` in
   * the agent's commands resolves to it.
   */
  codedenHome: z.string().min(1).optional(),
  /**
   * The session's own artifacts folder in CodeDen's home (`<home>/artifacts/<session id>`, §6):
   * its screenshots and pasted images. Reading there runs freely, as in its own worktree; writing,
   * deleting, and anything else in the home still ask at every level (§11.2).
   */
  artifactsDir: z.string().min(1).optional(),
  afScope: AfScope.optional(),
});
export type SessionOptions = z.infer<typeof SessionOptions>;
export type SessionOptionsInit = z.input<typeof SessionOptions>;

/** Response to an `approval_request` or `user_question` item (`ProviderSession.respond`). */
export const RuntimeResponse = z.discriminatedUnion("kind", [
  z.object({
    kind: z.literal("approval"),
    decision: ApprovalDecision,
    /** Optional note passed to the agent (e.g. why it was denied). */
    message: z.string().optional(),
    /** Who decided; default the user. CodeDen's own decisions are recorded as `policy`. */
    decidedBy: ApprovalDecider.optional(),
  }),
  z.object({
    kind: z.literal("answer"),
    /** Selected option labels and/or free text, keyed by question id. */
    answers: z.record(z.string(), z.array(z.string())),
  }),
  /** Withdraw the request (session stopping, request superseded). */
  z.object({ kind: z.literal("cancel") }),
]);
export type RuntimeResponse = z.infer<typeof RuntimeResponse>;
