import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it } from "vitest";
import { InputArbiter } from "../../src/bots/computer/input-arbiter";
import { TakeoverController } from "../../src/bots/computer/takeover-fsm";
import {
  approveRequestRecord,
  createApprovalRequestRecord,
} from "../../src/bots/core/bot-approvals-store";
import { BotStore } from "../../src/bots/core/bot-store";
import {
  type AfCommandBridge,
  createBotPlatformAdapters,
  createBotPlatformWiring,
  reconcileBotWorktreesOnBoot,
  recoverBotPlatformOnBoot,
} from "../../src/bots/p45-wiring/adapters";
import {
  computeDeterministicDelegationRequestId,
  computeLosslessBriefSha256,
} from "../../src/bots/worktrees/follow-up-router";
import type { RunnerRouter } from "../../src/services/runner-port";

const tempDirs: string[] = [];
const openDbs: DatabaseSync[] = [];

afterEach(() => {
  while (openDbs.length > 0) {
    const db = openDbs.pop();
    if (db) db.close();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function makeBotDb(): DatabaseSync {
  const db = new DatabaseSync(":memory:");
  openDbs.push(db);
  new BotStore(db);
  return db;
}

function initCodingRepo(repoDir: string): { headSha: string; ledgerPath: string } {
  mkdirSync(repoDir, { recursive: true });
  const gitEnv = {
    ...process.env,
    GIT_AUTHOR_NAME: "Test Author",
    GIT_AUTHOR_EMAIL: "test@example.com",
    GIT_COMMITTER_NAME: "Test Author",
    GIT_COMMITTER_EMAIL: "test@example.com",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
  };
  execFileSync("git", ["init", "-q", "-b", "main"], { cwd: repoDir, env: gitEnv });
  writeFileSync(join(repoDir, "README.md"), "# Coding Repo\n", "utf8");
  execFileSync("git", ["add", "README.md"], { cwd: repoDir, env: gitEnv });
  execFileSync("git", ["commit", "-q", "-m", "initial"], { cwd: repoDir, env: gitEnv });
  const headSha = execFileSync("git", ["rev-parse", "HEAD"], {
    cwd: repoDir,
    env: gitEnv,
    encoding: "utf8",
  }).trim();

  const afDir = join(repoDir, ".agent-flow");
  mkdirSync(afDir, { recursive: true });
  const ledgerPath = join(afDir, "ledger.jsonl");
  writeFileSync(ledgerPath, '{"seq":1,"event":"run.started"}\n', "utf8");
  return { headSha, ledgerPath };
}

function makeUnusedRunners(): RunnerRouter {
  return {
    home: () =>
      ({
        request: async () => ({
          workspaceRoot: "",
          nestedProtectedDirs: [],
          truncated: false,
        }),
      }) as never,
    forSession: () => {
      throw new Error("unused");
    },
    forRunnerId: () => {
      throw new Error("unused");
    },
  };
}

describe("P4.5-2 BotWorktreeManager, FollowUpRouter & boot reconciliation wiring in adapters", () => {
  it("reconciles orphaned bot worktrees on boot while preserving dirty checkouts and never touching coding repos or .agent-flow", async () => {
    const deskHome = makeTempDir("af-desk-home-");
    const codingRepo = makeTempDir("af-coding-repo-");
    const { headSha, ledgerPath } = initCodingRepo(codingRepo);
    const ledgerBefore = readFileSync(ledgerPath, "utf8");

    const db = makeBotDb();
    const botPlatform = createBotPlatformAdapters({
      db,
      homeDir: deskHome,
      runners: makeUnusedRunners(),
      forbiddenCodingRepoRoots: [codingRepo],
    });
    expect(createBotPlatformAdapters).toBe(createBotPlatformWiring);

    const cleanOrphan = await botPlatform.worktreeManager.createInspectionWorktree({
      botId: "bot_recon_1",
      runId: "run_clean_1",
      repoId: "repo_main",
      slug: "wt_clean_orphan",
      sourceRepoDir: codingRepo,
      commitSha: headSha,
      lockReason: "inspect-clean",
    });
    expect(existsSync(cleanOrphan.canonicalPath)).toBe(true);
    botPlatform.worktreeStore.transitionWorktreeStatus(
      cleanOrphan.worktreeId,
      ["ACTIVE"],
      "RELEASING",
    );

    const dirtyOrphan = await botPlatform.worktreeManager.createInspectionWorktree({
      botId: "bot_recon_1",
      runId: "run_dirty_1",
      repoId: "repo_main",
      slug: "wt_dirty_orphan",
      sourceRepoDir: codingRepo,
      commitSha: headSha,
      lockReason: "inspect-dirty",
    });
    writeFileSync(join(dirtyOrphan.canonicalPath, "unsaved-notes.txt"), "keep me", "utf8");
    botPlatform.worktreeStore.transitionWorktreeStatus(
      dirtyOrphan.worktreeId,
      ["ACTIVE"],
      "RELEASING",
    );

    const missingPathOrphan = botPlatform.worktreeStore.allocateWorktree({
      botId: "bot_recon_1",
      runId: "run_missing_1",
      repoId: "repo_main",
      slug: "wt_missing_disk",
      canonicalPath: join(
        deskHome,
        "bots",
        "bot_recon_1",
        "inspection-checkouts",
        "wt_missing_disk",
      ),
      mirrorRepoPath: join(deskHome, "bots", "bot_recon_1", "inspection-repos", "repo_main.git"),
      commitSha: headSha,
      lockReason: "inspect-missing",
    });

    const foreignCodingRow = botPlatform.worktreeStore.allocateWorktree({
      botId: "bot_recon_1",
      runId: "run_foreign_1",
      repoId: "repo_main",
      slug: "wt_foreign_coding",
      canonicalPath: join(codingRepo, ".agent-flow"),
      mirrorRepoPath: join(deskHome, "bots", "bot_recon_1", "inspection-repos", "repo_main.git"),
      commitSha: headSha,
      lockReason: "foreign-must-never-delete",
    });

    const stuckFollowUp = botPlatform.worktreeStore.enqueueFollowUp({
      worktreeId: dirtyOrphan.worktreeId,
      botId: "bot_recon_1",
      repoId: "repo_main",
      rawTask: "Resume after restart",
      rawAcceptance: "pnpm test",
      briefSha256: computeLosslessBriefSha256("repo_main", "Resume after restart", "pnpm test"),
      taint: 0,
      approvalId: null,
    }).item;
    const stuckReqId = computeDeterministicDelegationRequestId(
      "repo_main",
      "Resume after restart",
      "pnpm test",
    );
    botPlatform.worktreeStore.beginDispatchFollowUp(stuckFollowUp.followUpId, stuckReqId);

    const arbiter = new InputArbiter({ initialOwner: "bot" });
    const takeover = new TakeoverController({ arbiter });
    const boot = recoverBotPlatformOnBoot({
      db,
      homeDir: deskHome,
      arbiter,
      takeover,
      forbiddenCodingRepoRoots: [codingRepo],
    });

    expect(boot.estopActive).toBe(false);
    expect(boot.arbiterOwner).toBe("none");
    expect(boot.worktreeReconcile).not.toBeNull();

    const report = await boot.worktreeReconcile;
    expect(report).not.toBeNull();
    expect(report?.scanned).toBe(4);
    expect(report?.retiredCount).toBe(2);
    expect(report?.quarantinedCount).toBe(2);
    expect(report?.recoveredFollowUps).toBe(1);

    expect(existsSync(cleanOrphan.canonicalPath)).toBe(false);
    expect(
      botPlatform.worktreeStore.isSlugOrPathRetired("wt_clean_orphan", cleanOrphan.canonicalPath),
    ).toBe(true);
    expect(
      botPlatform.worktreeStore.isSlugOrPathRetired(
        "wt_missing_disk",
        missingPathOrphan.canonicalPath,
      ),
    ).toBe(true);

    expect(existsSync(dirtyOrphan.canonicalPath)).toBe(true);
    expect(readFileSync(join(dirtyOrphan.canonicalPath, "unsaved-notes.txt"), "utf8")).toBe(
      "keep me",
    );
    expect(botPlatform.worktreeStore.getWorktree(dirtyOrphan.worktreeId)?.status).toBe(
      "RESTORE_QUARANTINE",
    );

    expect(botPlatform.worktreeStore.getWorktree(foreignCodingRow.worktreeId)?.status).toBe(
      "RESTORE_QUARANTINE",
    );
    expect(existsSync(ledgerPath)).toBe(true);
    expect(readFileSync(ledgerPath, "utf8")).toBe(ledgerBefore);
    expect(readFileSync(join(codingRepo, "README.md"), "utf8")).toBe("# Coding Repo\n");

    const queuedAfterBoot = botPlatform.worktreeStore.listQueuedFollowUps(dirtyOrphan.worktreeId);
    expect(queuedAfterBoot).toHaveLength(1);
    expect(queuedAfterBoot[0]?.delegatedRequestId).toBe(stuckReqId);

    const secondPass = await reconcileBotWorktreesOnBoot({
      db,
      homeDir: deskHome,
      forbiddenCodingRepoRoots: [codingRepo],
    });
    expect(secondPass.retiredCount).toBe(0);
    expect(secondPass.quarantinedCount).toBe(2);
    expect(secondPass.actions.every((a) => a.outcome === "kept_quarantined")).toBe(true);
  });

  it("wires FollowUpRouter to SQLite owner approval CAS and AfControlBridge with E-Stop enforcement", async () => {
    const deskHome = makeTempDir("af-desk-followup-");
    const codingRepo = makeTempDir("af-coding-followup-");
    const { headSha } = initCodingRepo(codingRepo);

    const db = makeBotDb();
    const botStore = new BotStore(db, { skipSchemaInit: true });
    const now = Date.now();
    botStore.createBot({
      botId: "bot_fu_1",
      slug: "bot-fu-1",
      displayName: "FollowUp Bot",
      kind: "primary",
      role: "assistant",
      soulSha256: "a".repeat(64),
      autonomyLevel: 1,
    });

    let afRunState: "running" | "done" = "running";
    const afCalls: string[][] = [];
    const afInvoker: AfCommandBridge = async (call) => {
      afCalls.push(call.argv);
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return {
          code: 0,
          stdout: JSON.stringify({
            project: { id: "repo_fu" },
            runs: [{ run: "af_prior_1", desired: afRunState }],
          }),
          stderr: "",
        };
      }
      if (call.argv[0] === "status" && call.argv.includes("--summary")) {
        return {
          code: 0,
          stdout: JSON.stringify({
            summary: {
              run: "af_prior_1",
              base_oid: headSha,
              sha: headSha,
              verify: [],
            },
          }),
          stderr: "",
        };
      }
      if (call.argv[0] === "status" && call.argv.includes("--events")) {
        return {
          code: 0,
          stdout: `${JSON.stringify({ seq: 1, name: "run.done" })}\n`,
          stderr: "",
        };
      }
      if (call.argv[0] === "start") {
        return {
          code: 0,
          stdout: JSON.stringify({ run: "af_next_2" }),
          stderr: "",
        };
      }
      return { code: 1, stdout: "", stderr: "unexpected" };
    };

    const botPlatform = createBotPlatformWiring({
      db,
      homeDir: deskHome,
      runners: makeUnusedRunners(),
      afInvoker,
      resolveRepoPath: () => codingRepo,
      forbiddenCodingRepoRoots: [codingRepo],
    });

    db.prepare(
      `INSERT INTO af_delegations (
         delegation_id, request_id, bot_id, run_id, step_id, repo_id,
         task_sha256, repeat_failed_task_key, taint, af_run_id, status
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      "del_1",
      "req_prior_1",
      "bot_fu_1",
      "run_fu_1",
      "step_prior_1",
      "repo_fu",
      "b".repeat(64),
      "bot_fu_1:repo_fu:prior",
      0,
      "af_prior_1",
      "SUBMITTED",
    );

    const wt = await botPlatform.worktreeManager.createInspectionWorktree({
      botId: "bot_fu_1",
      runId: "run_fu_1",
      repoId: "repo_fu",
      slug: "wt_fu_1",
      sourceRepoDir: codingRepo,
      commitSha: headSha,
      lockReason: "followup-test",
    });

    const preview = await botPlatform.worktreeManager.previewConflicts(
      wt.worktreeId,
      headSha,
      headSha,
    );
    expect(preview.hasConflicts).toBe(false);

    const rawTask = "Add regression guard";
    const rawAcceptance = "pnpm test";
    const briefSha256 = computeLosslessBriefSha256("repo_fu", rawTask, rawAcceptance);
    const approval = createApprovalRequestRecord(
      db,
      {
        botId: "bot_fu_1",
        runId: "run_fu_1",
        actionId: "act_fu_1",
        actionClass: "af_delegate",
        reversible: false,
        tainted: true,
        payloadSha256: briefSha256,
        ttlSec: 300,
      },
      now,
    );
    approveRequestRecord(db, approval.approvalId, {
      approvedBy: "owner",
      channel: "desktop",
      nowMs: now + 10,
    });

    const enqueued = await botPlatform.followUpRouter.enqueueBotFollowUp({
      worktreeId: wt.worktreeId,
      botId: "bot_fu_1",
      repoId: "repo_fu",
      rawTask,
      rawAcceptance,
      taint: 1,
      approvalId: approval.approvalId,
    });
    expect(enqueued.deduplicated).toBe(false);

    await expect(
      botPlatform.followUpRouter.drainNextFollowUpForNewDelegation({
        worktreeId: wt.worktreeId,
        priorAfRunId: "af_prior_1",
      }),
    ).rejects.toMatchObject({ code: "E_RUN_NOT_TERMINAL" });

    afRunState = "done";
    const drained = await botPlatform.followUpRouter.drainNextFollowUpForNewDelegation({
      worktreeId: wt.worktreeId,
      priorAfRunId: "af_prior_1",
    });
    expect(drained.delegatedAfRunId).toBe("af_next_2");
    expect(drained.requestId).toBe(
      computeDeterministicDelegationRequestId("repo_fu", rawTask, rawAcceptance),
    );
    expect(afCalls.some((argv) => argv[0] === "start" && argv.includes(drained.requestId))).toBe(
      true,
    );

    const secondTask = "Blocked under estop";
    const secondSha = computeLosslessBriefSha256("repo_fu", secondTask, rawAcceptance);
    const secondApproval = createApprovalRequestRecord(
      db,
      {
        botId: "bot_fu_1",
        runId: "run_fu_1",
        actionId: "act_fu_2",
        actionClass: "af_delegate",
        reversible: false,
        tainted: true,
        payloadSha256: secondSha,
        ttlSec: 300,
      },
      now + 20,
    );
    approveRequestRecord(db, secondApproval.approvalId, {
      approvedBy: "owner",
      channel: "desktop",
      nowMs: now + 30,
    });
    db.prepare("UPDATE desk_flags SET value = '1', updated_at = ? WHERE key = 'estop'").run(
      now + 40,
    );

    await expect(
      botPlatform.followUpRouter.enqueueBotFollowUp({
        worktreeId: wt.worktreeId,
        botId: "bot_fu_1",
        repoId: "repo_fu",
        rawTask: secondTask,
        rawAcceptance,
        taint: 1,
        approvalId: secondApproval.approvalId,
      }),
    ).rejects.toMatchObject({ code: "E_APPROVAL_CAS_FAILED" });
  });
});
