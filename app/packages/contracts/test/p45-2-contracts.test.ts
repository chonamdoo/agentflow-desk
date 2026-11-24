import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import {
  BotWorktreeRecordSchema,
  CodingStatusProbeResultSchema,
  ConflictPreviewResultSchema,
  DirtyInspectionResultSchema,
  FollowUpItemSchema,
  InspectionGitCommandSchema,
  MAX_WALKTHROUGH_VISIBLE_NODES,
  NestedRepoScanResultSchema,
  P45_ACTION_CLASSES,
  P45ActionClassSchema,
  ReadOnlyPtyViewDescriptorSchema,
  ShadowCheckpointReceiptSchema,
  WalkthroughGraphSchema,
  WorktreeSlugSchema,
} from "../src/p45-worktrees";

describe("P4.5-2 worktrees contracts", () => {
  it("remains 100% browser-safe with zero node:* imports", () => {
    const src = readFileSync(resolve(import.meta.dirname, "../src/p45-worktrees.ts"), "utf8");
    expect(src).not.toMatch(/from\s+["']node:/);
    expect(src).not.toMatch(/require\(\s*["']node:/);
  });

  it("enforces canonical 12 CONTRACTS.md ActionClass literals", () => {
    expect(P45_ACTION_CLASSES).toHaveLength(12);
    for (const actionClass of P45_ACTION_CLASSES) {
      expect(P45ActionClassSchema.parse(actionClass)).toBe(actionClass);
    }
    expect(() => P45ActionClassSchema.parse("draft_create")).toThrow();
    expect(() => P45ActionClassSchema.parse("other")).toThrow();
  });

  it("validates typed InspectionGitCommand union and rejects path traversal or reserved slugs", () => {
    const valid = InspectionGitCommandSchema.parse({
      kind: "worktree_add_locked_detached",
      worktreePath: "/private/tmp/desk/bots/bot-1/inspection-checkouts/wt-1",
      commitSha: "a".repeat(40),
      lockReason: "desk-inspection",
    });
    expect(valid.kind).toBe("worktree_add_locked_detached");

    expect(() =>
      InspectionGitCommandSchema.parse({
        kind: "worktree_add_locked_detached",
        worktreePath: "/private/tmp/desk/../escape",
        commitSha: "a".repeat(40),
        lockReason: "bad",
      }),
    ).toThrow();

    expect(() =>
      InspectionGitCommandSchema.parse({
        kind: "raw_exec",
        args: ["reset", "--hard"],
      }),
    ).toThrow();

    expect(WorktreeSlugSchema.parse("wt_alpha-1")).toBe("wt_alpha-1");
    expect(() => WorktreeSlugSchema.parse(".git")).toThrow();
    expect(() => WorktreeSlugSchema.parse("agent-flow")).toThrow();
    expect(() => WorktreeSlugSchema.parse("../escape")).toThrow();
  });

  it("enforces walkthrough node cap, read-only PTY viewer mode, and strict record schemas", () => {
    const tooManyNodes = Array.from({ length: MAX_WALKTHROUGH_VISIBLE_NODES + 1 }, (_, i) => ({
      nodeId: `node_${i}`,
      label: `Node ${i}`,
      layer: i % 3,
      kind: "module" as const,
      filePaths: [`src/f${i}.ts`],
      summary: "Module summary",
    }));
    expect(() =>
      WalkthroughGraphSchema.parse({
        nodes: tooManyNodes,
        edges: [],
        totalNodeCount: tooManyNodes.length,
      }),
    ).toThrow();

    expect(
      ReadOnlyPtyViewDescriptorSchema.parse({
        viewerToken: "vtok_0123456789abcdef",
        sessionId: "sess_1",
        generation: 2,
        mode: "read_only",
        issuedAt: 1000,
        expiresAt: 2000,
        detached: false,
      }).mode,
    ).toBe("read_only");

    expect(() =>
      ReadOnlyPtyViewDescriptorSchema.parse({
        viewerToken: "vtok_0123456789abcdef",
        sessionId: "sess_1",
        generation: 2,
        mode: "read_write",
        issuedAt: 1000,
        expiresAt: 2000,
        detached: false,
      }),
    ).toThrow();

    expect(
      ShadowCheckpointReceiptSchema.parse({
        checkpointId: "chk_1",
        botId: "bot_1",
        runId: "run_1",
        commitSha: "b".repeat(40),
        createdAt: 1_700_000_000_000,
        fileCount: 3,
        skippedLargeFiles: [{ relativePath: "big.bin", sizeBytes: 55_000_000 }],
        completeUndoGuaranteed: false,
        treeSha256: "c".repeat(64),
      }).completeUndoGuaranteed,
    ).toBe(false);

    expect(
      CodingStatusProbeResultSchema.parse({
        afRunId: "run_1",
        state: "running",
        terminal: false,
        staleProbe: true,
        probedAt: 100,
        latencyMs: 1500,
      }).staleProbe,
    ).toBe(true);

    expect(
      BotWorktreeRecordSchema.parse({
        worktreeId: "wt_1",
        botId: "bot_1",
        runId: "run_1",
        repoId: "repo_1",
        slug: "slug_1",
        canonicalPath: "/tmp/desk/bots/bot_1/inspection-checkouts/slug_1",
        mirrorRepoPath: "/tmp/desk/bots/bot_1/inspection-repos/repo_1.git",
        commitSha: "d".repeat(40),
        status: "ACTIVE",
        lockReason: "inspect",
        createdAt: 10,
        updatedAt: 10,
      }).status,
    ).toBe("ACTIVE");

    expect(
      NestedRepoScanResultSchema.parse({
        workspaceRoot: "/tmp/ws",
        findings: [],
        scannedEntries: 1,
        maxDepthReached: 1,
        complete: true,
      }).complete,
    ).toBe(true);

    expect(
      DirtyInspectionResultSchema.parse({
        safeToRemove: false,
        reason: "gitdir_tampered",
        untrackedFiles: [],
        modifiedFiles: [],
        unpushedCommitCount: 0,
        submoduleDirty: false,
        configSha256Before: null,
        configSha256After: null,
        gitVersion: "git version 2.45.0",
      }).reason,
    ).toBe("gitdir_tampered");

    expect(
      FollowUpItemSchema.parse({
        followUpId: "fu_1",
        worktreeId: "wt_1",
        botId: "bot_1",
        repoId: "repo_1",
        rawTask: "Follow up",
        rawAcceptance: "pnpm test",
        briefSha256: "e".repeat(64),
        taint: 0,
        approvalId: null,
        status: "dispatching",
        delegatedRequestId: "00000000-0000-5000-8000-000000000001",
        createdAt: 100,
        dispatchedAt: null,
      }).status,
    ).toBe("dispatching");

    const preview = ConflictPreviewResultSchema.parse({
      baseCommitSha: "a".repeat(40),
      headCommitSha: "b".repeat(40),
      hasConflicts: false,
      treeSha: "c".repeat(40),
      conflictingPaths: [],
      files: [],
      hunks: [],
      truncatedFiles: true,
      truncatedHunks: true,
    });
    expect(preview.truncatedFiles).toBe(true);
    expect(preview.truncatedHunks).toBe(true);
  });
});
