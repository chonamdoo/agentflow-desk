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

describe("P4.5-2 Server WorktreeStore Permanent Tombstones, CAS FSM, Boot Reconcile & FollowUpRouter", () => {
  it("enforces W9 permanent tombstone immutability, blocks slug/path reuse after deletion, and enforces strict CAS transitions", () => {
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

    expect(() => store.retireWorktree(wt.worktreeId, "too_early_preparing")).toThrowError(
      expect.objectContaining({ code: "E_INVALID_STATE_TRANSITION" }),
    );

    const active = store.transitionWorktreeStatus(wt.worktreeId, ["PREPARING"], "ACTIVE");
    expect(active.status).toBe("ACTIVE");

    expect(() => store.retireWorktree(wt.worktreeId, "too_early_active")).toThrowError(
      expect.objectContaining({ code: "E_INVALID_STATE_TRANSITION" }),
    );

    expect(() =>
      store.transitionWorktreeStatus(wt.worktreeId, ["PREPARING"], "FAILED"),
    ).toThrowError(expect.objectContaining({ code: "E_INVALID_STATE_TRANSITION" }));

    store.transitionWorktreeStatus(wt.worktreeId, ["ACTIVE"], "RELEASING");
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

    expect(() =>
      store.transitionWorktreeStatus(wt.worktreeId, ["RELEASED"], "ACTIVE"),
    ).toThrowError(expect.objectContaining({ code: "E_INVALID_STATE_TRANSITION" }));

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

    store.transitionWorktreeStatus(wt2.worktreeId, ["PREPARING"], "FAILED");
    expect(() => store.transitionWorktreeStatus(wt2.worktreeId, ["FAILED"], "ACTIVE")).toThrowError(
      expect.objectContaining({ code: "E_INVALID_STATE_TRANSITION" }),
    );

    const wt3 = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_5",
      repoId: "repo_1",
      slug: "wt_delta",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_delta",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "d".repeat(40),
      lockReason: "tx",
    });
    db.exec("BEGIN IMMEDIATE");
    const insideTx = store.transitionWorktreeStatus(wt3.worktreeId, ["PREPARING"], "ACTIVE");
    expect(insideTx.status).toBe("ACTIVE");
    store.transitionWorktreeStatus(wt3.worktreeId, ["ACTIVE"], "RESTORE_QUARANTINE");
    expect(() =>
      store.transitionWorktreeStatus(wt3.worktreeId, ["RESTORE_QUARANTINE"], "ACTIVE"),
    ).toThrowError(expect.objectContaining({ code: "E_INVALID_STATE_TRANSITION" }));
    db.exec("COMMIT");
  });

  it("blocks retiring PREPARING worktrees, isolates runner throws during boot reconcile, and preserves foreign/dirty paths", async () => {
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

    const preparingRow = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_prep",
      repoId: "repo_1",
      slug: "wt_prep_only",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_prep_only",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "a".repeat(40),
      lockReason: "prep",
    });
    await expect(
      manager.retireInspectionWorktree(preparingRow.worktreeId, "too_early"),
    ).rejects.toMatchObject({ code: "E_INVALID_STATE_TRANSITION" });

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
    const throwingRow = store.allocateWorktree({
      botId: "bot_1",
      runId: "run_throw",
      repoId: "repo_1",
      slug: "wt_throws",
      canonicalPath: "/desk/bots/bot_1/inspection-checkouts/wt_throws",
      mirrorRepoPath: "/desk/bots/bot_1/inspection-repos/repo_1.git",
      commitSha: "c".repeat(40),
      lockReason: "throw",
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
    store.transitionWorktreeStatus(interruptedClean.worktreeId, ["PREPARING"], "RELEASING");

    const perRowRunner = makeMockRunner({
      removeLockedCheckout: vi.fn(async (p) => {
        if (p.checkoutPath === throwingRow.canonicalPath) {
          throw new Error("Simulated EIO on one row");
        }
        return { removed: true, inspection: makeCleanInspection() };
      }),
    });

    const stuckItem = store.enqueueFollowUp({
      worktreeId: created.worktreeId,
      botId: "bot_1",
      repoId: "repo_1",
      rawTask: "Crash-interrupted follow-up",
      rawAcceptance: "pnpm test",
      briefSha256: computeLosslessBriefSha256("repo_1", "Crash-interrupted follow-up", "pnpm test"),
      taint: 0,
      approvalId: null,
    }).item;
    const stuckUuid = computeDeterministicDelegationRequestId(
      "repo_1",
      "Crash-interrupted follow-up",
      "pnpm test",
    );
    store.beginDispatchFollowUp(stuckItem.followUpId, stuckUuid);
    expect(store.listQueuedFollowUps(created.worktreeId)).toHaveLength(0);

    const bootReport = await reconcileWorktreesOnBoot({
      deskHome: "/desk",
      store,
      runner: perRowRunner,
      pathExists: (p) => p !== preparingRow.canonicalPath,
    });
    expect(bootReport.recoveredFollowUps).toBe(1);
    const recoveredQueue = store.listQueuedFollowUps(created.worktreeId);
    expect(recoveredQueue).toHaveLength(1);
    expect(recoveredQueue[0]?.followUpId).toBe(stuckItem.followUpId);
    expect(recoveredQueue[0]?.delegatedRequestId).toBe(stuckUuid);
    expect(bootReport.retiredCount).toBe(2);
    expect(bootReport.quarantinedCount).toBe(3);
    expect(store.getWorktree(foreignRow.worktreeId)?.status).toBe("RESTORE_QUARANTINE");
    expect(store.getWorktree(throwingRow.worktreeId)?.status).toBe("RESTORE_QUARANTINE");
    expect(store.isSlugOrPathRetired("wt_interrupted", interruptedClean.canonicalPath)).toBe(true);
    expect(
      bootReport.actions.some(
        (a) => a.worktreeId === throwingRow.worktreeId && a.outcome === "quarantined_error",
      ),
    ).toBe(true);
    expect(BotWorktreeManagerError).toBeDefined();
  });

  it("enforces 1,500ms probe timeout, approval-preserving queue cap, submit rollback on failure, UUIDv5 retry, and fail-closed PTY viewer", async () => {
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
    store.transitionWorktreeStatus(wt.worktreeId, ["PREPARING"], "ACTIVE");

    let nextStatus: ControlBridgeRunStatus | "hang" = {
      afRunId: "af_run_1",
      state: "running",
      terminal: false,
    };
    let failSubmitOnce = true;
    const submitted: Array<{ requestId: string; rawTask: string; rawAcceptance: string }> = [];
    const consumeSpy = vi.fn(async (p: { approvalId: string }) => p.approvalId === "appr_valid");
    let sessionAlive = true;
    let sessionGeneration = 1;
    const terminateSpy = vi.fn(() => {
      sessionAlive = false;
    });

    const ptyRegistryWithTerminate = {
      getLiveSession: (sessionId: string) =>
        sessionId === "pty_sess_1"
          ? { sessionId, generation: sessionGeneration, alive: sessionAlive }
          : null,
      terminate: terminateSpy,
    };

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
        consumeFollowUpApproval: consumeSpy,
      },
      delegationSubmit: {
        submitNewRun: vi.fn(async (p) => {
          if (failSubmitOnce) {
            failSubmitOnce = false;
            throw new Error("Simulated transient af submit error");
          }
          submitted.push({
            requestId: p.requestId,
            rawTask: p.rawTask,
            rawAcceptance: p.rawAcceptance,
          });
          return { afRunId: "af_run_2" };
        }),
      },
      ptyRegistry: ptyRegistryWithTerminate,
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
    const consumeCountBeforeDedup = consumeSpy.mock.calls.length;

    const dedup = await router.enqueueBotFollowUp({
      worktreeId: wt.worktreeId,
      botId: "bot_1",
      repoId: "repo_1",
      rawTask: "Fix Tainted Bug",
      rawAcceptance: "pnpm test",
      taint: 1,
      approvalId: "appr_valid",
    });
    expect(dedup.deduplicated).toBe(true);
    expect(consumeSpy).toHaveBeenCalledTimes(consumeCountBeforeDedup);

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
    const consumeCountBeforeFull = consumeSpy.mock.calls.length;
    await expect(
      router.enqueueBotFollowUp({
        worktreeId: wt.worktreeId,
        botId: "bot_1",
        repoId: "repo_1",
        rawTask: "Task overflow 17",
        rawAcceptance: "Check 17",
        taint: 1,
        approvalId: "appr_valid",
      }),
    ).rejects.toBeInstanceOf(WorktreeStoreError);
    expect(consumeSpy).toHaveBeenCalledTimes(consumeCountBeforeFull);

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
    await expect(
      router.drainNextFollowUpForNewDelegation({
        worktreeId: wt.worktreeId,
        priorAfRunId: "af_run_1",
      }),
    ).rejects.toThrow("Simulated transient af submit error");
    expect(store.listQueuedFollowUps(wt.worktreeId)[0]?.followUpId).toBe(taintedOk.item.followUpId);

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
    expect(terminateSpy).not.toHaveBeenCalled();
    expect(() => router.validateReadOnlyPtyViewer(viewer.viewerToken)).toThrowError(
      expect.objectContaining({ code: "E_PTY_VIEWER_EXPIRED" }),
    );

    const viewer2 = router.createReadOnlyPtyViewDescriptor({
      sessionId: "pty_sess_1",
      generation: 1,
    });
    expect(router.validateReadOnlyPtyViewer(viewer2.viewerToken).sessionId).toBe("pty_sess_1");

    sessionGeneration = 2;
    expect(() => router.validateReadOnlyPtyViewer(viewer2.viewerToken)).toThrow(
      FollowUpRouterError,
    );
    terminateSpy();
    expect(() =>
      router.createReadOnlyPtyViewDescriptor({ sessionId: "pty_sess_1", generation: 2 }),
    ).toThrowError(expect.objectContaining({ code: "E_PTY_SESSION_MISMATCH" }));

    const noRegistryRouter = new FollowUpRouter({
      store,
      controlBridge: { readRunStatus: vi.fn() },
      approvalConsume: { consumeFollowUpApproval: vi.fn() },
      delegationSubmit: { submitNewRun: vi.fn() },
    });
    expect(() =>
      noRegistryRouter.createReadOnlyPtyViewDescriptor({ sessionId: "pty_sess_1", generation: 1 }),
    ).toThrowError(expect.objectContaining({ code: "E_PTY_SESSION_MISMATCH" }));
  });
});
