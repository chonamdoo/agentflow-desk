import { z } from "zod";

export const P45_ACTION_CLASSES = [
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
  "send",
  "financial",
  "destructive",
  "bot_contact",
  "credential_fill",
  "af_delegate",
] as const;

export const P45ActionClassSchema = z.enum(P45_ACTION_CLASSES);
export type P45ActionClass = z.infer<typeof P45ActionClassSchema>;

export const MAX_FOLLOW_UPS_PER_WORKTREE = 16;
export const MAX_WALKTHROUGH_VISIBLE_NODES = 50;
export const MAX_COCKPIT_VISIBLE_FILES = 50;
export const MAX_CONFLICT_PREVIEW_FILES = 500;
export const MAX_CONFLICT_PREVIEW_HUNKS = 500;
export const CODING_STATUS_PROBE_TIMEOUT_MS = 1_500;
export const SHADOW_CHECKPOINT_LARGE_FILE_BYTES = 50 * 1024 * 1024;
export const NESTED_REPO_MAX_DEPTH = 12;
export const NESTED_REPO_MAX_ENTRIES = 200_000;
export const NESTED_REPO_MAX_FINDINGS = 256;

export const Sha256HexSchema = z.string().regex(/^[0-9a-f]{64}$/);
export const GitCommitShaSchema = z.string().regex(/^[0-9a-f]{40}$/);
export const SafeIdentifierSchema = z.string().regex(/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/);

export const WorktreeSlugSchema = z
  .string()
  .regex(/^[a-z0-9][a-z0-9_-]{1,63}$/)
  .refine(
    (value) => value !== ".git" && value !== ".agent-flow" && value !== "agent-flow",
    "Worktree slug cannot be a reserved repository metadata name",
  );

export const SafeBranchNameSchema = z
  .string()
  .min(1)
  .max(128)
  .regex(/^[a-zA-Z0-9][a-zA-Z0-9._/-]{0,127}$/)
  .refine(
    (value) =>
      !value.includes("..") &&
      !value.startsWith("-") &&
      !value.endsWith("/") &&
      !value.endsWith(".lock") &&
      !value.includes("@{"),
    "Invalid git branch name",
  );

export const SafeAbsolutePathSchema = z
  .string()
  .min(1)
  .max(4096)
  .refine(
    (value) =>
      !value.includes("\0") &&
      !value.includes("\r") &&
      !value.includes("\n") &&
      !value.split(/[\\/]/).includes("..") &&
      (value.startsWith("/") || /^[a-zA-Z]:[\\/]/.test(value)),
    "Path must be absolute without traversal or control characters",
  );

export const BotWorktreeStatusSchema = z.enum([
  "PREPARING",
  "ACTIVE",
  "RELEASING",
  "RELEASED",
  "RESTORE_QUARANTINE",
  "FAILED",
]);
export type BotWorktreeStatus = z.infer<typeof BotWorktreeStatusSchema>;

export const InspectionGitCommandSchema = z.discriminatedUnion("kind", [
  z.object({
    kind: z.literal("init_bare_mirror"),
  }),
  z.object({
    kind: z.literal("transfer_pinned_commit"),
    sourceRepoDir: SafeAbsolutePathSchema,
    commitSha: GitCommitShaSchema,
  }),
  z.object({
    kind: z.literal("worktree_add_locked_detached"),
    worktreePath: SafeAbsolutePathSchema,
    commitSha: GitCommitShaSchema,
    lockReason: z.string().min(1).max(200),
  }),
  z.object({
    kind: z.literal("worktree_unlock_remove"),
    worktreePath: SafeAbsolutePathSchema,
    force: z.boolean().optional(),
  }),
  z.object({
    kind: z.literal("worktree_prune_expire_now"),
  }),
  z.object({
    kind: z.literal("status_porcelain"),
    worktreePath: SafeAbsolutePathSchema,
  }),
  z.object({
    kind: z.literal("merge_tree_preview"),
    baseCommitSha: GitCommitShaSchema,
    headCommitSha: GitCommitShaSchema,
  }),
  z.object({
    kind: z.literal("rev_list_ahead_count"),
    worktreePath: SafeAbsolutePathSchema,
    upstreamRef: z
      .string()
      .min(1)
      .max(128)
      .regex(/^[a-zA-Z0-9._/@{}-]+$/),
  }),
  z.object({
    kind: z.literal("diff_unified"),
    baseCommitSha: GitCommitShaSchema,
    headCommitSha: GitCommitShaSchema,
  }),
  z.object({
    kind: z.literal("branch_cleanup_squash_safe"),
    branchName: SafeBranchNameSchema,
    targetCommitSha: GitCommitShaSchema,
  }),
]);
export type InspectionGitCommand = z.infer<typeof InspectionGitCommandSchema>;

export const DirtyInspectionReasonSchema = z.enum([
  "clean",
  "untracked_or_modified_files",
  "unpushed_commits",
  "dirty_submodules",
  "gitdir_tampered",
  "config_mutated_mid_scan",
  "git_version_unsupported",
  "config_unreadable",
]);
export type DirtyInspectionReason = z.infer<typeof DirtyInspectionReasonSchema>;

export const DirtyInspectionResultSchema = z.object({
  safeToRemove: z.boolean(),
  reason: DirtyInspectionReasonSchema,
  untrackedFiles: z.array(z.string()),
  modifiedFiles: z.array(z.string()),
  unpushedCommitCount: z.number().int().min(0),
  submoduleDirty: z.boolean(),
  configSha256Before: Sha256HexSchema.nullable(),
  configSha256After: Sha256HexSchema.nullable(),
  gitVersion: z.string(),
});
export type DirtyInspectionResult = z.infer<typeof DirtyInspectionResultSchema>;

export const WalkthroughDiffHunkSchema = z.object({
  hunkId: z.string().min(1).max(128),
  filePath: z.string().min(1).max(512),
  header: z.string().min(1).max(256),
  additions: z.number().int().min(0),
  deletions: z.number().int().min(0),
  snippet: z.string().max(4096),
});
export type WalkthroughDiffHunk = z.infer<typeof WalkthroughDiffHunkSchema>;

export const ConflictPreviewFileSchema = z.object({
  filePath: z.string().min(1).max(512),
  status: z.enum(["added", "modified", "deleted", "conflicted"]),
  additions: z.number().int().min(0),
  deletions: z.number().int().min(0),
  summary: z.string().min(1).max(240),
});
export type ConflictPreviewFile = z.infer<typeof ConflictPreviewFileSchema>;

export const ConflictPreviewResultSchema = z.object({
  baseCommitSha: GitCommitShaSchema,
  headCommitSha: GitCommitShaSchema,
  hasConflicts: z.boolean(),
  treeSha: GitCommitShaSchema.nullable(),
  conflictingPaths: z.array(z.string()),
  files: z.array(ConflictPreviewFileSchema).max(MAX_CONFLICT_PREVIEW_FILES),
  hunks: z.array(WalkthroughDiffHunkSchema).max(MAX_CONFLICT_PREVIEW_HUNKS),
  truncatedFiles: z.boolean().optional(),
  truncatedHunks: z.boolean().optional(),
});
export type ConflictPreviewResult = z.infer<typeof ConflictPreviewResultSchema>;

export const SkippedLargeFileSchema = z.object({
  relativePath: z.string().min(1).max(512),
  sizeBytes: z.number().int().positive(),
});
export type SkippedLargeFile = z.infer<typeof SkippedLargeFileSchema>;

export const ShadowCheckpointReceiptSchema = z.object({
  checkpointId: z.string().min(1).max(128),
  botId: SafeIdentifierSchema,
  runId: SafeIdentifierSchema,
  commitSha: GitCommitShaSchema,
  createdAt: z.number().int().nonnegative(),
  fileCount: z.number().int().nonnegative(),
  skippedLargeFiles: z.array(SkippedLargeFileSchema),
  completeUndoGuaranteed: z.boolean(),
  treeSha256: Sha256HexSchema,
});
export type ShadowCheckpointReceipt = z.infer<typeof ShadowCheckpointReceiptSchema>;

export const NestedRepoFindingKindSchema = z.enum([
  "git_dir",
  "git_file",
  "git_file_target",
  "agent_flow_dot",
  "agent_flow_dir",
]);
export type NestedRepoFindingKind = z.infer<typeof NestedRepoFindingKindSchema>;

export const NestedRepoFindingSchema = z.object({
  path: SafeAbsolutePathSchema,
  kind: NestedRepoFindingKindSchema,
  mountStrategy: z.enum(["tmpfs", "ro_bind_dev_null", "seatbelt_deny"]),
  gitdirTarget: SafeAbsolutePathSchema.optional(),
});
export type NestedRepoFinding = z.infer<typeof NestedRepoFindingSchema>;

export const NestedRepoScanResultSchema = z.object({
  workspaceRoot: SafeAbsolutePathSchema,
  findings: z.array(NestedRepoFindingSchema).max(NESTED_REPO_MAX_FINDINGS),
  scannedEntries: z.number().int().nonnegative(),
  maxDepthReached: z.number().int().nonnegative(),
  complete: z.boolean(),
});
export type NestedRepoScanResult = z.infer<typeof NestedRepoScanResultSchema>;

export const BotWorktreeRecordSchema = z.object({
  worktreeId: SafeIdentifierSchema,
  botId: SafeIdentifierSchema,
  runId: SafeIdentifierSchema,
  repoId: SafeIdentifierSchema,
  slug: WorktreeSlugSchema,
  canonicalPath: SafeAbsolutePathSchema,
  mirrorRepoPath: SafeAbsolutePathSchema,
  commitSha: GitCommitShaSchema,
  status: BotWorktreeStatusSchema,
  lockReason: z.string().min(1).max(200),
  createdAt: z.number().int().nonnegative(),
  updatedAt: z.number().int().nonnegative(),
});
export type BotWorktreeRecord = z.infer<typeof BotWorktreeRecordSchema>;

export const RetiredWorktreeSlugSchema = z.object({
  slug: WorktreeSlugSchema,
  canonicalPath: SafeAbsolutePathSchema,
  retiredReason: z.string().min(1).max(200),
  retiredAt: z.number().int().nonnegative(),
});
export type RetiredWorktreeSlug = z.infer<typeof RetiredWorktreeSlugSchema>;

export const CodingStatusProbeResultSchema = z.object({
  afRunId: SafeIdentifierSchema,
  state: z.enum(["running", "waiting", "done", "failed", "aborted", "unknown"]),
  terminal: z.boolean(),
  runDoneEventSha256: Sha256HexSchema.optional(),
  headCommitSha: GitCommitShaSchema.optional(),
  staleProbe: z.boolean(),
  probedAt: z.number().int().nonnegative(),
  latencyMs: z.number().int().nonnegative(),
});
export type CodingStatusProbeResult = z.infer<typeof CodingStatusProbeResultSchema>;

export const FollowUpItemSchema = z.object({
  followUpId: SafeIdentifierSchema,
  worktreeId: SafeIdentifierSchema,
  botId: SafeIdentifierSchema,
  repoId: SafeIdentifierSchema,
  rawTask: z.string().min(1).max(8_192),
  rawAcceptance: z.string().min(1).max(8_192),
  briefSha256: Sha256HexSchema,
  taint: z.union([z.literal(0), z.literal(1)]),
  approvalId: z.string().min(1).max(128).nullable(),
  status: z.enum(["queued", "dispatching", "dispatched", "cancelled"]),
  delegatedRequestId: z.string().uuid().nullable(),
  createdAt: z.number().int().nonnegative(),
  dispatchedAt: z.number().int().nonnegative().nullable(),
});
export type FollowUpItem = z.infer<typeof FollowUpItemSchema>;

export const ReadOnlyPtyViewDescriptorSchema = z.object({
  viewerToken: z.string().min(16).max(128),
  sessionId: SafeIdentifierSchema,
  generation: z.number().int().positive(),
  mode: z.literal("read_only"),
  issuedAt: z.number().int().nonnegative(),
  expiresAt: z.number().int().positive(),
  detached: z.boolean(),
});
export type ReadOnlyPtyViewDescriptor = z.infer<typeof ReadOnlyPtyViewDescriptorSchema>;

export const WalkthroughNodeSchema = z.object({
  nodeId: SafeIdentifierSchema,
  label: z.string().min(1).max(96),
  layer: z.number().int().min(0).max(8),
  kind: z.enum(["entry", "module", "store", "guard", "ui", "test"]),
  filePaths: z.array(z.string().min(1).max(512)).min(1),
  summary: z.string().min(1).max(240),
});
export type WalkthroughNode = z.infer<typeof WalkthroughNodeSchema>;

export const WalkthroughEdgeSchema = z.object({
  from: SafeIdentifierSchema,
  to: SafeIdentifierSchema,
  relation: z.string().min(1).max(48),
});
export type WalkthroughEdge = z.infer<typeof WalkthroughEdgeSchema>;

export const WalkthroughGraphSchema = z.object({
  nodes: z.array(WalkthroughNodeSchema).max(MAX_WALKTHROUGH_VISIBLE_NODES),
  edges: z.array(WalkthroughEdgeSchema),
  totalNodeCount: z.number().int().nonnegative(),
});
export type WalkthroughGraph = z.infer<typeof WalkthroughGraphSchema>;

export const WorktreeCockpitSnapshotSchema = z.object({
  worktree: BotWorktreeRecordSchema,
  afCompletionStatus: z.enum(["pending", "running", "run_done_verified", "failed", "aborted"]),
  afRunId: SafeIdentifierSchema.nullable(),
  afRunDoneEventSha256: Sha256HexSchema.nullable(),
  deskPreviewStatus: z.enum(["none", "clean_preview", "conflict_preview", "quarantined"]),
  conflictPreview: ConflictPreviewResultSchema.nullable(),
  graph: WalkthroughGraphSchema,
  followUps: z.array(FollowUpItemSchema).max(MAX_FOLLOW_UPS_PER_WORKTREE),
  activeCodingSessionId: SafeIdentifierSchema.nullable(),
  ptyViewer: ReadOnlyPtyViewDescriptorSchema.nullable(),
});
export type WorktreeCockpitSnapshot = z.infer<typeof WorktreeCockpitSnapshotSchema>;
