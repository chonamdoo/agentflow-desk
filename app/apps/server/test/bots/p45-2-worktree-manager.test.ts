import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type ConflictPreviewResult,
  type DirtyInspectionResult,
  MAX_FOLLOW_UPS_PER_WORKTREE,
} from "../../../../packages/contracts/src/p45-worktrees";
import {
  BotWorktreeManager,
  BotWorktreeManagerError,
  type InspectionWorktreeRunnerPort,
} from "../../src/bots/worktrees/bot-worktree-manager";
import {
  type ControlBridgeRunStatus,
  computeDeterministicDelegationRequestId,
  computeLosslessBriefSha256,
  FollowUpRouter,
  FollowUpRouterError,
} from "../../src/bots/worktrees/follow-up-router";
import { reconcileWorktreesOnBoot } from "../../src/bots/worktrees/worktree-boot-reconcile";
import { WorktreeStore, WorktreeStoreError } from "../../src/bots/worktrees/worktree-store";

const openDbs: DatabaseSync[] = [];

afterEach(() => {
  vi.useRealTimers();
  while (openDbs.length > 0) {
    const db = openDbs.pop();
    if (db) {
      db.close();
    }
  }
});

function makeDb(): DatabaseSync {
  const db = new DatabaseSync(":memory:");
  openDbs.push(db);
  return db;
}

function makeCleanInspection(): DirtyInspectionResult {
  return {
    safeToRemove: true,
    reason: "clean",
    untrackedFiles: [],
    modifiedFiles: [],
    unpushedCommitCount: 0,
    submoduleDirty: false,
    configSha256Before: "a".repeat(64),
    configSha256After: "a".repeat(64),
    gitVersion: "git version 2.45.0",
  };
}

function makeDirtyInspection(
  reason: DirtyInspectionResult["reason"] = "untracked_or_modified_files",
): DirtyInspectionResult {
  return {
    safeToRemove: false,
    reason,
    untrackedFiles: ["scratch.tmp"],
    modifiedFiles: [],
    unpushedCommitCount: 0,
    submoduleDirty: false,
    configSha256Before: "a".repeat(64),
    configSha256After: "a".repeat(64),
    gitVersion: "git version 2.45.0",
  };
}

function makeMockRunner(
  overrides: Partial<InspectionWorktreeRunnerPort> = {},
): InspectionWorktreeRunnerPort {
  return {
    createLockedCheckout: vi.fn(async (p) => ({
      mirrorRepoPath: `${p.deskHome}/bots/${p.botId}/inspection-repos/${p.repoIdSlug}.git`,
      checkoutPath: `${p.deskHome}/bots/${p.botId}/inspection-checkouts/${p.slug}`,
    })),
    removeLockedCheckout: vi.fn(async () => ({
      removed: true,
      inspection: makeCleanInspection(),
    })),
    previewMergeConflicts: vi.fn(
      async (p): Promise<ConflictPreviewResult> => ({
        baseCommitSha: p.baseCommitSha,
        headCommitSha: p.headCommitSha,
        hasConflicts: false,
        treeSha: "e".repeat(40),
        conflictingPaths: [],
        files: [],
        hunks: [],
      }),
    ),
    ...overrides,
  };
}

describe("P4.5-2 Server WorktreeStore Permanent Tombstones, Manager, Boot Reconcile & FollowUpRouter", () => {
  it("enforces W9 permanent tombstone immutability and blocks slug/path reuse even after deleting bot_worktrees rows", () => {
    const db = makeDb();
    let now = 1_700_000_000_000;
    const store = new WorktreeStore(db, { clock: () => now });

    const wt = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_1",
      repoId: "repo_1",
      slug: "wt_alpha",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_alpha",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "a".repeat(40),
      lockReason: "inspect",
    });
    expect(wt.status).toBe("PREPARING");

    const active = store.transitionWorktreeStatus(wt.worktreeId, "ACTIVE");
    expect(active.status).toBe("ACTIVE");

    now += 1000;
    const tombstone = store.retireWorktree(wt.worktreeId, "completed_inspection");
    expect(tombstone.slug).toBe("wt_alpha");
    expect(store.listRetiredSlugs()).toHaveLength(1);

    expect(() =>
      db.exec(
        "UPDATE retired_worktree_slugs SET retired_reason = 'tampered' WHERE slug = 'wt_alpha'",
      ),
    ).toThrow(/E_RETIRED_TOMBSTONE_IMMUTABLE/);
    expect(() => db.exec("DELETE FROM retired_worktree_slugs WHERE slug = 'wt_alpha'")).toThrow(
      /E_RETIRED_TOMBSTONE_IMMUTABLE/,
    );

    expect(() => store.transitionWorktreeStatus(wt.worktreeId, "ACTIVE")).toThrowError(
      expect.objectContaining({ code: "E_RETIRED_SLUG_OR_PATH_REUSE" }),
    );

    db.prepare("DELETE FROM bot_worktrees WHERE worktree_id = ?").run(wt.worktreeId);

    expect(() =>
      store.allocateWorktree({
        botId: "bot_1",
        runId: "run_2",
        repoId: "repo_1",
        slug: "wt_alpha",
        canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_different",
        mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
        commitSha: "b".repeat(40),
        lockReason: "reuse-slug",
      }),
    ).toThrowError(expect.objectContaining({ code: "E_RETIRED_SLUG_OR_PATH_REUSE" }));

    expect(() =>
      store.allocateWorktree({
        botId: "bot_1",
        runId: "run_3",
        repoId: "repo_1",
        slug: "wt_beta",
        canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_alpha",
        mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
        commitSha: "b".repeat(40),
        lockReason: "reuse-path",
      }),
    ).toThrowError(expect.objectContaining({ code: "E_RETIRED_SLUG_OR_PATH_REUSE" }));

    const wt2 = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_4",
      repoId: "repo_1",
      slug: "wt_gamma",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_gamma",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "c".repeat(40),
      lockReason: "fresh",
    });
    expect(() =>
      db
        .prepare("UPDATE bot_worktrees SET slug = 'wt_alpha' WHERE worktree_id = ?")
        .run(wt2.worktreeId),
    ).toThrow(/E_RETIRED_SLUG_OR_PATH_REUSE/);

    db.exec("BEGIN IMMEDIATE");
    const insideTx = store.transitionWorktreeStatus(wt2.worktreeId, "ACTIVE");
    expect(insideTx.status).toBe("ACTIVE");
    db.exec("COMMIT");
  });

  it("allocates Desk-private worktrees, blocks coding-repo overlap and dirty retirement, and reconciles interrupted/quarantined leases on boot", async () => {
    const db = makeDb();
    const store = new WorktreeStore(db);
    const cleanRunner = makeMockRunner();
    const manager = new BotWorktreeManager({
      deskHome: "/desk",
      store,
      runner: cleanRunner,
    });

    await expect(
      manager.createInspectionWorktree({
        botId: "bot_1",
        runId: "run_1",
        repoId: "repo_1",
        slug: "wt_bad",
        sourceRepoDir: "/desk",
        commitSha: "a".repeat(40),
        lockReason: "overlap",
      }),
    ).rejects.toMatchObject({ code: "E_CODING_COMMON_FORBIDDEN" });

    const created = await manager.createInspectionWorktree({
      botId: "bot_1",
      runId: "run_1",
      repoId: "repo_1",
      slug: "wt_clean_1",
      sourceRepoDir: "/repos/coding-app",
      commitSha: "a".repeat(40),
      lockReason: "inspect",
    });
    expect(created.status).toBe("ACTIVE");

    const dirtyRunner = makeMockRunner({
      removeLockedCheckout: vi.fn(async () => ({
        removed: false,
        inspection: makeDirtyInspection("untracked_or_modified_files"),
      })),
    });
    const dirtyManager = new BotWorktreeManager({
      deskHome: "/desk",
      store,
      runner: dirtyRunner,
    });
    const blockedRetire = await dirtyManager.retireInspectionWorktree(created.worktreeId, "done");
    expect(blockedRetire.retired).toBe(false);
    expect(store.getWorktree(created.worktreeId)?.status).toBe("RESTORE_QUARANTINE");

    const foreignRow = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_foreign",
      repoId: "repo_1",
      slug: "wt_foreign",
      canonicalPath: "/repos/coding-app/foreign-dir",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "b".repeat(40),
      lockReason: "foreign",
    });
    const missingRow = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_missing",
      repoId: "repo_1",
      slug: "wt_missing",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_missing",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "c".repeat(40),
      lockReason: "missing",
    });
    const interruptedClean = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_interrupted",
      repoId: "repo_1",
      slug: "wt_interrupted",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_interrupted",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "d".repeat(40),
      lockReason: "interrupted",
    });
    store.transitionWorktreeStatus(interruptedClean.worktreeId, "RELEASING");

    const bootReport = await reconcileWorktreesOnBoot({
      deskHome: "/desk",
      store,
      runner: cleanRunner,
      pathExists: (p) => p !== missingRow.canonicalPath,
    });
    expect(bootReport.retiredCount).toBe(2);
    expect(bootReport.quarantinedCount).toBe(2);
    expect(store.getWorktree(foreignRow.worktreeId)?.status).toBe("RESTORE_QUARANTINE");
    expect(store.isSlugOrPathRetired("wt_missing", missingRow.canonicalPath)).toBe(true);
    expect(store.isSlugOrPathRetired("wt_interrupted", interruptedClean.canonicalPath)).toBe(true);
    expect(cleanRunner.removeLockedCheckout).toHaveBeenCalledTimes(1);
    expect(BotWorktreeManagerError).toBeDefined();
  });

  it("enforces 1,500ms non-blocking probe timeout, <=16 queue cap, taint CAS gate, post-terminal UUIDv5 requestId, and read-only PTY viewer lifecycle", async () => {
    vi.useFakeTimers();
    const db = makeDb();
    let now = 2_000_000;
    const store = new WorktreeStore(db, { clock: () => now });
    const wt = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_1",
      repoId: "repo_1",
      slug: "wt_router",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_router",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "a".repeat(40),
      lockReason: "router",
    });
    store.transitionWorktreeStatus(wt.worktreeId, "ACTIVE");

    let nextStatus: ControlBridgeRunStatus | "hang" = {
      afRunId: "af_run_1",
      state: "running",
      terminal: false,
    };
    const submitted: Array<{ requestId: string; rawTask: string; rawAcceptance: string }> = [];
    let sessionAlive = true;
    let sessionGeneration = 1;

    const router = new FollowUpRouter({
      store,
      controlBridge: {
        readRunStatus: vi.fn(async () => {
          if (nextStatus === "hang") {
            return new Promise<ControlBridgeRunStatus>(() => {});
          }
          return nextStatus;
        }),
      },
      approvalConsume: {
        consumeFollowUpApproval: vi.fn(async (p) => p.approvalId === "appr_valid"),
      },
      delegationSubmit: {
        submitNewRun: vi.fn(async (p) => {
          submitted.push({
            requestId: p.requestId,
            rawTask: p.rawTask,
            rawAcceptance: p.rawAcceptance,
          });
          return { afRunId: "af_run_2" };
        }),
      },
      ptyRegistry: {
        getLiveSession: (sessionId) =>
          sessionId === "pty_sess_1"
            ? { sessionId, generation: sessionGeneration, alive: sessionAlive }
            : null,
      },
      clock: () => now,
    });

    const freshProbe = await router.probeCodingStatus("af_run_1");
    expect(freshProbe.staleProbe).toBe(false);
    expect(freshProbe.state).toBe("running");

    nextStatus = "hang";
    const hungPromise = router.probeCodingStatus("af_run_1");
    now += 1_500;
    await vi.advanceTimersByTimeAsync(1_500);
    const timedOutProbe = await hungPromise;
    expect(timedOutProbe.staleProbe).toBe(true);
    expect(timedOutProbe.state).toBe("running");

    await expect(
      router.enqueueBotFollowUp({
        worktreeId: wt.worktreeId,
        botId: "bot_1",
        repoId: "repo_1",
        rawTask: "Fix Tainted Bug",
        rawAcceptance: "pnpm test",
        taint: 1,
      }),
    ).rejects.toMatchObject({ code: "E_TAINTED_FOLLOWUP_APPROVAL_REQUIRED" });

    await expect(
      router.enqueueBotFollowUp({
        worktreeId: wt.worktreeId,
        botId: "bot_1",
        repoId: "repo_1",
        rawTask: "Fix Tainted Bug",
        rawAcceptance: "pnpm test",
        taint: 1,
        approvalId: "appr_bad",
      }),
    ).rejects.toMatchObject({ code: "E_APPROVAL_CAS_FAILED" });

    const taintedOk = await router.enqueueBotFollowUp({
      worktreeId: wt.worktreeId,
      botId: "bot_1",
      repoId: "repo_1",
      rawTask: "Fix Tainted Bug",
      rawAcceptance: "pnpm test",
      taint: 1,
      approvalId: "appr_valid",
    });
    expect(taintedOk.deduplicated).toBe(false);

    const dedup = await router.enqueueBotFollowUp({
      worktreeId: wt.worktreeId,
      botId: "bot_1",
      repoId: "repo_1",
      rawTask: "Fix Tainted Bug",
      rawAcceptance: "pnpm test",
      taint: 0,
    });
    expect(dedup.deduplicated).toBe(true);

    expect(computeLosslessBriefSha256("repo_1", "Fix Bug", "test")).not.toBe(
      computeLosslessBriefSha256("repo_1", "fix bug", "test"),
    );

    for (let i = 1; i < MAX_FOLLOW_UPS_PER_WORKTREE; i += 1) {
      await router.enqueueBotFollowUp({
        worktreeId: wt.worktreeId,
        botId: "bot_1",
        repoId: "repo_1",
        rawTask: `Task ${i}`,
        rawAcceptance: `Check ${i}`,
        taint: 0,
      });
    }
    await expect(
      router.enqueueBotFollowUp({
        worktreeId: wt.worktreeId,
        botId: "bot_1",
        repoId: "repo_1",
        rawTask: "Task overflow 17",
        rawAcceptance: "Check 17",
        taint: 0,
      }),
    ).rejects.toBeInstanceOf(WorktreeStoreError);

    nextStatus = { afRunId: "af_run_1", state: "running", terminal: false };
    await expect(
      router.drainNextFollowUpForNewDelegation({
        worktreeId: wt.worktreeId,
        priorAfRunId: "af_run_1",
      }),
    ).rejects.toMatchObject({ code: "E_RUN_NOT_TERMINAL" });

    nextStatus = {
      afRunId: "af_run_1",
      state: "done",
      terminal: true,
      runDoneEventSha256: "f".repeat(64),
    };
    const drained = await router.drainNextFollowUpForNewDelegation({
      worktreeId: wt.worktreeId,
      priorAfRunId: "af_run_1",
    });
    const expectedUuid = computeDeterministicDelegationRequestId(
      "repo_1",
      "Fix Tainted Bug",
      "pnpm test",
    );
    expect(drained.requestId).toBe(expectedUuid);
    expect(drained.requestId).toMatch(
      /^[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
    );
    expect(submitted[0]?.requestId).toBe(expectedUuid);

    const viewer = router.createReadOnlyPtyViewDescriptor({
      sessionId: "pty_sess_1",
      generation: 1,
    });
    expect(viewer.mode).toBe("read_only");
    expect(router.validateReadOnlyPtyViewer(viewer.viewerToken).generation).toBe(1);

    expect(router.detachReadOnlyPtyViewer(viewer.viewerToken)).toBe(true);
    expect(sessionAlive).toBe(true);
    expect(() => router.validateReadOnlyPtyViewer(viewer.viewerToken)).toThrowError(
      expect.objectContaining({ code: "E_PTY_VIEWER_EXPIRED" }),
    );

    const viewer2 = router.createReadOnlyPtyViewDescriptor({
      sessionId: "pty_sess_1",
      generation: 1,
    });
    sessionGeneration = 2;
    expect(() => router.validateReadOnlyPtyViewer(viewer2.viewerToken)).toThrow(
      FollowUpRouterError,
    );
    sessionAlive = false;
    expect(() =>
      router.createReadOnlyPtyViewDescriptor({ sessionId: "pty_sess_1", generation: 2 }),
    ).toThrowError(expect.objectContaining({ code: "E_PTY_SESSION_MISMATCH" }));
  });
});
