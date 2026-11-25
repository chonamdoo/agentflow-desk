import { execFile, execFileSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { promisify } from "node:util";
import {
  AF_DELEGATION_REQUEST_ID_NAMESPACE,
  type WorkflowDefinition,
} from "@codeden/contracts/bots";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import {
  AfDelegationManager,
  computeAfRunArtifactSha256,
  computeApprovalPayloadSha256,
  computeDelegationRequestId,
  AF_DELEGATION_REQUEST_ID_NAMESPACE as DELEGATION_NS_REEXPORT,
  SqliteAfDelegationStore,
  toAfRunValidatorPayload,
} from "../src/bots/af-delegation/af-delegation";
import { createEncryptedBackup, restoreEncryptedBackup } from "../src/bots/backup/encrypted-backup";
import { SqliteEstopStore } from "../src/bots/box/harness-gate";
import { InputArbiter } from "../src/bots/computer/input-arbiter";
import { TakeoverController } from "../src/bots/computer/takeover-fsm";
import {
  approveRequestRecord,
  consumeApprovalRecord,
  createApprovalRequestRecord,
} from "../src/bots/core/bot-approvals-store";
import { BotStore } from "../src/bots/core/bot-store";
import {
  createBotPlatformWiring,
  createDiskArtifactVault,
  createRealAfControlBridgeAdapter,
  createRealVaultOpaqueFillAdapter,
  recoverBotPlatformOnBoot,
} from "../src/bots/p45-wiring/adapters";
import { P45RunDriver } from "../src/bots/p45-wiring/run-driver";
import { compileSandboxedPage } from "../src/bots/pages/sandboxed-page-compiler";
import {
  createDefaultValidatorRegistry,
  MemoryArtifactVault,
} from "../src/bots/receipts/receipt-validators";
import { BotRunRuntime, computeNeedsYouResumePayloadSha256 } from "../src/bots/runtime/run-fsm";
import { computeScriptApprovalPayloadSha256 } from "../src/bots/scenarios/progressive-skill-loader";
import { SkillCatalogStore } from "../src/bots/scenarios/skill-catalog-store";
import { OccurrenceOutbox } from "../src/bots/watches/occurrence-outbox";
import { computeWorkflowDefinitionSha256 } from "../src/bots/workflows/workflow-runner";
import { WorktreeStore } from "../src/bots/worktrees/worktree-store";
import { openDatabase } from "../src/db/client";
import { setRequestMobileSession } from "../src/network/ingress";
import { resolveBotRouteActor } from "../src/routes/api";
import { createBotsRoutes } from "../src/routes/bots";
import { buildVaultAad, sealVaultValue, type VaultAadBinding } from "../src/security/vault-crypto";

function sha256Hex(value: Buffer | string): string {
  return createHash("sha256").update(value).digest("hex");
}

function resolveRealAfBinary(): string {
  if (process.env.AF_TEST_BIN) return resolve(process.env.AF_TEST_BIN);
  const exeName = process.platform === "win32" ? "af.exe" : "af";
  const platformKey = `${process.platform}-${process.arch}`;
  const repoRoot = resolve(import.meta.dirname, "../../../..");
  const repoRoots = [repoRoot];
  try {
    const commonDir = execFileSync("git", ["-C", repoRoot, "rev-parse", "--git-common-dir"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    if (commonDir) {
      const mainRepoRoot = dirname(resolve(repoRoot, commonDir));
      if (!repoRoots.includes(mainRepoRoot)) repoRoots.push(mainRepoRoot);
    }
  } catch {}

  const candidates: string[] = [];
  if (process.env.AGENTFLOW_CORE_DIR) {
    const coreDir = resolve(process.env.AGENTFLOW_CORE_DIR);
    candidates.push(join(coreDir, "target", "release", exeName));
    candidates.push(join(coreDir, "target", "debug", exeName));
  }
  if (process.env.AFDESK_VENDOR_AF_DIR) {
    candidates.push(join(resolve(process.env.AFDESK_VENDOR_AF_DIR), platformKey, exeName));
  }
  for (const root of repoRoots) {
    candidates.push(join(root, "vendor", "af", platformKey, exeName));
    candidates.push(join(root, "app", "vendor", "af", platformKey, exeName));
    candidates.push(resolve(root, "..", "agentFlow", "target", "release", exeName));
    candidates.push(resolve(root, "..", "agentFlow", "target", "debug", exeName));
  }
  if (process.env.AGENT_FLOW_STATE_ROOT) {
    candidates.push(
      join(resolve(process.env.AGENT_FLOW_STATE_ROOT), "install", "current", exeName),
    );
  }
  const home = homedir();
  candidates.push(join(home, ".local", "share", "agent-flow", "install", "current", exeName));
  candidates.push(
    join(home, "Library", "Application Support", "agent-flow", "install", "current", exeName),
  );
  for (const dir of (process.env.PATH ?? "").split(delimiter)) {
    if (dir) candidates.push(join(dir, exeName));
  }

  for (const candidate of candidates) {
    try {
      if (existsSync(candidate) && statSync(candidate).isFile()) return candidate;
    } catch {}
  }
  return resolve(
    repoRoots[repoRoots.length - 1] ?? repoRoot,
    "..",
    "agentFlow",
    "target",
    "release",
    exeName,
  );
}

function seedPrimaryBot(db: DatabaseSync, botId = "bot-union-1", slug = "union-bot"): void {
  const store = new BotStore(db);
  store.upsertProviderBinding({
    bindingId: `bind-${botId}`,
    harness: "claude-code",
    model: "claude-sonnet-4-6",
    authMode: "host_cli_login",
    vaultRef: null,
    endpoint: null,
  });
  store.createBot({
    botId,
    slug,
    displayName: "Union Primary Bot",
    kind: "primary",
    role: "coordinator",
    soulSha256: "a".repeat(64),
    autonomyLevel: 1,
    execTier: 1,
    bindingId: `bind-${botId}`,
    parentBotId: null,
    expiresAt: null,
  });
}

describe("P4 + P4.5 Final Desk Union Cross-Slice Integration", () => {
  it("(a) round-trips real AfDelegationManager through Core af CLI contract (UUIDv5, positional prompt, name=run.done, git diff from base_oid, 8-tuple artifactSha256) and P4-2 receipt-validators", async () => {
    const baseCommit = `${"0".repeat(39)}a`;
    const headCommit = "1".repeat(40);
    const verifyPayload = [{ step: "test", exitCode: 0, passed: true }];
    const expectedScopeSha = sha256Hex(JSON.stringify(verifyPayload));
    const rawRunDoneLine = `{"schema":1,"name":"run.done","time":"2026-11-25T00:00:00Z","attributes":{"commit":"${headCommit}"}}`;
    const expectedRunDoneSha = sha256Hex(rawRunDoneLine);
    const diffSnapshot = "diff --git a/src/ok.ts b/src/ok.ts\n+export const unionOk = true;\n";
    const expectedRepoPath = "/tmp/af-union-repo-path";
    const seenStatusCwds: string[] = [];
    const seenStartArgvs: string[][] = [];
    const seenGitDiffCalls: Array<{ baseCommit: string; headCommit: string }> = [];
    let emitRunDoneEvent = true;
    let includeVerifyArray = true;
    let includeBaseOid = true;
    let boardDesired = "done";
    let paginateWatchEvents = true;

    const { controlBridge, tamperGate } = createRealAfControlBridgeAdapter({
      defaultComposition: "bugfix",
      resolveRepoPath: (repoId) => {
        if (repoId === "repo-union") return expectedRepoPath;
        throw new Error(`Unknown repoId ${repoId}`);
      },
      readGitDiff: ({ baseCommit: b, headCommit: h }) => {
        seenGitDiffCalls.push({ baseCommit: b, headCommit: h });
        return diffSnapshot;
      },
      invoker: {
        af: async (call) => {
          if (call.argv[0] === "start") {
            seenStartArgvs.push([...call.argv]);
            expect(call.argv).not.toContain("--json");
            expect(call.argv).not.toContain("--project");
            expect(call.argv).not.toContain("--task");
            expect(call.argv).not.toContain("--acceptance");
            const reqIdx = call.argv.indexOf("--request-id");
            const reqId = reqIdx >= 0 ? (call.argv[reqIdx + 1] ?? "") : "";
            expect(reqId).toMatch(
              /^[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
            );
            const runId = `019a0000-0000-7000-8000-${reqId.slice(-12)}`;
            return {
              code: 0,
              stdout: `${JSON.stringify({ requested: reqId, origin: "bot:step-af-1", run: runId })}\n${JSON.stringify({ run: runId })}\n`,
              stderr: "",
            };
          }
          seenStatusCwds.push(call.cwd);
          const runIdx = call.argv.indexOf("--run");
          const afRunId = runIdx >= 0 ? (call.argv[runIdx + 1] as string) : "";
          if (call.argv.includes("--board")) {
            return {
              code: 0,
              stdout: JSON.stringify({
                project: { id: "repo-union" },
                runs: [{ run: afRunId, desired: boardDesired }],
              }),
              stderr: "",
            };
          }
          if (call.argv.includes("--summary")) {
            return {
              code: 0,
              stdout: JSON.stringify({
                summary: {
                  schema: 1,
                  run: afRunId,
                  sha: headCommit,
                  ...(includeBaseOid ? { base_oid: baseCommit } : {}),
                  ...(includeVerifyArray ? { verify: verifyPayload } : {}),
                  changed_paths: { n: 1, paths: ["src/ok.ts"] },
                },
              }),
              stderr: "",
            };
          }
          if (call.argv.includes("--watch") && call.argv.includes("--events")) {
            const afterIdx = call.argv.indexOf("--after-seq");
            if (paginateWatchEvents && afterIdx < 0) {
              return {
                code: 1,
                stdout: '{"name":"run.step","seq":1000}\n',
                stderr: "max events reached; resume with --after-seq 1000\n",
              };
            }
            return {
              code: 0,
              stdout: emitRunDoneEvent ? `${rawRunDoneLine}\n` : '{"name":"run.step","seq":1001}\n',
              stderr: "",
            };
          }
          return { code: 1, stdout: "", stderr: "unexpected command" };
        },
      },
    });

    const db = openDatabase(":memory:");
    try {
      const store = new SqliteAfDelegationStore(db.client);
      const manager = new AfDelegationManager({
        controlBridge,
        tamperGate,
        store,
        persistedEstop: new SqliteEstopStore(db.client),
      });

      const expectedUuidv5 = computeDelegationRequestId("run-1", "step-af-1");
      expect(DELEGATION_NS_REEXPORT).toBe(AF_DELEGATION_REQUEST_ID_NAMESPACE);
      expect(expectedUuidv5).toMatch(
        /^[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
      );

      expect(
        await manager.delegate({
          botId: "bot-1",
          runId: "run-unapproved-l2",
          stepId: "step-unapproved-l2",
          repoId: "repo-union",
          allowedRepoIds: ["repo-union"],
          task: "Implement feature",
          acceptance: "Tests pass",
          taint: 0,
          autonomyLevel: 2,
        }),
      ).toMatchObject({ outcome: "ask", reason: "autonomy_requires_approval" });

      manager.registerOwnerApproval({
        approvalId: "appr-union-1",
        botId: "bot-1",
        repoId: "repo-union",
        taskSha256: computeApprovalPayloadSha256({
          repoId: "repo-union",
          task: "Implement feature",
          acceptance: "Tests pass",
        }),
      });
      const submitted = await manager.delegate({
        botId: "bot-1",
        runId: "run-1",
        stepId: "step-af-1",
        repoId: "repo-union",
        allowedRepoIds: ["repo-union"],
        task: "Implement feature",
        acceptance: "Tests pass",
        taint: 0,
        autonomyLevel: 2,
        ownerApprovalId: "appr-union-1",
      });
      expect(submitted.outcome).toBe("submitted");
      expect(seenStartArgvs[0]).toContain("bot:step-af-1");
      expect(seenStartArgvs[0]?.at(-1)).toContain("Implement feature");
      if (submitted.outcome !== "submitted") return;
      expect(submitted.delegation.requestId).toBe(expectedUuidv5);

      const observed = await manager.verifyCompletion(submitted.delegation.delegationId);
      expect(observed.status).toBe("DONE_VERIFIED");
      expect(seenStatusCwds.length).toBeGreaterThanOrEqual(4);
      expect(seenStatusCwds.every((cwd) => cwd === expectedRepoPath)).toBe(true);
      expect(seenGitDiffCalls).toEqual([{ baseCommit, headCommit }]);
      if (observed.status !== "DONE_VERIFIED") return;
      expect(observed.receipt.runDoneEventSha256).toBe(expectedRunDoneSha);
      expect(observed.receipt.scopeExecOutputSha256).toBe(expectedScopeSha);
      const expected8TupleSha = computeAfRunArtifactSha256({
        stepId: observed.receipt.stepId,
        afRunId: observed.receipt.afRunId,
        repoId: observed.receipt.repoId,
        headCommitSha: observed.receipt.headCommitSha,
        runDoneEventSha256: observed.receipt.runDoneEventSha256,
        tamperVerdictSha256: observed.receipt.tamperVerdictSha256,
        scopeExecOutputSha256: observed.receipt.scopeExecOutputSha256,
        compositeArtifactSha256: observed.receipt.compositeArtifactSha256,
      });
      expect(observed.receipt.artifactSha256).toBe(expected8TupleSha);
      expect(observed.receipt.artifactSha256).not.toBe(observed.receipt.compositeArtifactSha256);

      boardDesired = "aborted";
      manager.registerOwnerApproval({
        approvalId: "appr-union-abort",
        botId: "bot-1",
        repoId: "repo-union",
        taskSha256: computeApprovalPayloadSha256({
          repoId: "repo-union",
          task: "Aborted task",
          acceptance: "N/A",
        }),
      });
      const abortedDel = await manager.delegate({
        botId: "bot-1",
        runId: "run-abort",
        stepId: "step-af-abort",
        repoId: "repo-union",
        allowedRepoIds: ["repo-union"],
        task: "Aborted task",
        acceptance: "N/A",
        taint: 0,
        autonomyLevel: 2,
        ownerApprovalId: "appr-union-abort",
      });
      expect(abortedDel.outcome).toBe("submitted");
      if (abortedDel.outcome !== "submitted") return;
      const abortedObs = await manager.verifyCompletion(abortedDel.delegation.delegationId);
      expect(abortedObs.status).toBe("CANCELLED");
      boardDesired = "done";

      includeBaseOid = false;
      paginateWatchEvents = false;
      manager.registerOwnerApproval({
        approvalId: "appr-union-nobase",
        botId: "bot-1",
        repoId: "repo-union",
        taskSha256: computeApprovalPayloadSha256({
          repoId: "repo-union",
          task: "No base oid task",
          acceptance: "Tests pass",
        }),
      });
      const missingBaseDel = await manager.delegate({
        botId: "bot-1",
        runId: "run-nobase",
        stepId: "step-af-nobase",
        repoId: "repo-union",
        allowedRepoIds: ["repo-union"],
        task: "No base oid task",
        acceptance: "Tests pass",
        taint: 0,
        autonomyLevel: 2,
        ownerApprovalId: "appr-union-nobase",
      });
      expect(missingBaseDel.outcome).toBe("submitted");
      if (missingBaseDel.outcome !== "submitted") return;
      const missingBaseObs = await manager.verifyCompletion(missingBaseDel.delegation.delegationId);
      expect(missingBaseObs.status).toBe("FAILED");
      includeBaseOid = true;

      emitRunDoneEvent = false;
      paginateWatchEvents = false;
      manager.registerOwnerApproval({
        approvalId: "appr-union-2",
        botId: "bot-1",
        repoId: "repo-union",
        taskSha256: computeApprovalPayloadSha256({
          repoId: "repo-union",
          task: "Implement feature B",
          acceptance: "Tests pass B",
        }),
      });
      const missingRunDone = await manager.delegate({
        botId: "bot-1",
        runId: "run-2",
        stepId: "step-af-2",
        repoId: "repo-union",
        allowedRepoIds: ["repo-union"],
        task: "Implement feature B",
        acceptance: "Tests pass B",
        taint: 0,
        autonomyLevel: 2,
        ownerApprovalId: "appr-union-2",
      });
      expect(missingRunDone.outcome).toBe("submitted");
      if (missingRunDone.outcome !== "submitted") return;
      const rejectedNoEvent = await manager.verifyCompletion(
        missingRunDone.delegation.delegationId,
      );
      expect(rejectedNoEvent.status).toBe("FAILED");
      if (rejectedNoEvent.status === "FAILED") {
        expect(rejectedNoEvent.reason).toBe("missing_run_done_evidence");
      }

      emitRunDoneEvent = true;
      includeVerifyArray = false;
      manager.registerOwnerApproval({
        approvalId: "appr-union-3",
        botId: "bot-1",
        repoId: "repo-union",
        taskSha256: computeApprovalPayloadSha256({
          repoId: "repo-union",
          task: "Implement feature C",
          acceptance: "Tests pass C",
        }),
      });
      const missingScope = await manager.delegate({
        botId: "bot-1",
        runId: "run-3",
        stepId: "step-af-3",
        repoId: "repo-union",
        allowedRepoIds: ["repo-union"],
        task: "Implement feature C",
        acceptance: "Tests pass C",
        taint: 0,
        autonomyLevel: 2,
        ownerApprovalId: "appr-union-3",
      });
      expect(missingScope.outcome).toBe("submitted");
      if (missingScope.outcome !== "submitted") return;
      const rejectedNoScope = await manager.verifyCompletion(missingScope.delegation.delegationId);
      expect(rejectedNoScope.status).toBe("FAILED");
      if (rejectedNoScope.status === "FAILED") {
        expect(rejectedNoScope.reason).toBe("missing_run_done_evidence");
      }

      const validatorPayload = toAfRunValidatorPayload(observed.receipt);
      const bytes = Buffer.from(JSON.stringify(validatorPayload), "utf8");
      const registry = createDefaultValidatorRegistry();

      for (const baseType of [
        "csv",
        "pdf",
        "media",
        "image_set",
        "email_draft",
        "post_draft",
        "research_report",
        "ledger_entry",
        "skill_patch",
        "external_effect",
        "af_run",
        "bot_page",
        "calendar_ics",
      ]) {
        expect(registry.get(baseType)).toBeDefined();
      }

      const afValidation = registry.validate({
        type: "af_run",
        artifactSha256: sha256Hex(bytes),
        vaultRef: `sha256:${sha256Hex(bytes)}`,
        bytes,
        expectedStepId: "step-af-1",
        spec: {
          trustedAfVerification: {
            runDoneVerified: true,
            tamperGatePassed: true,
            stepId: validatorPayload.stepId,
            afRunId: validatorPayload.afRunId,
            repoId: validatorPayload.repoId,
            headCommitSha: validatorPayload.headCommitSha,
            runDoneEventSha256: validatorPayload.runDoneEventSha256,
            tamperVerdictSha256: validatorPayload.tamperVerdictSha256,
            scopeExecOutputSha256: validatorPayload.scopeExecOutputSha256,
          },
        },
      });
      expect(afValidation.pass).toBe(true);

      const compiled = compileSandboxedPage({
        pageId: "page-union-1",
        botId: "bot-1",
        version: 1,
        title: "Union Summary",
        sourceKind: "html_subset",
        htmlSource: "<section><h1>Union Ready</h1></section>",
        dataSnapshot: { columns: [], rows: [], declaredKpis: [] },
        assets: [],
      });
      const pageBytes = Buffer.from(JSON.stringify(compiled), "utf8");
      const pageRes = registry.validate({
        type: "bot_page",
        artifactSha256: sha256Hex(pageBytes),
        vaultRef: `sha256:${sha256Hex(pageBytes)}`,
        bytes: pageBytes,
      });
      expect(pageRes.pass).toBe(true);
    } finally {
      db.close();
    }
  });

  it("(b) wires real P4-1 BotApprovalsStore CAS (with runId and actionClass binding) into P4-2 BotRunRuntime signOffDeliverable and NEEDS_YOU resume", () => {
    const db = openDatabase(":memory:");
    try {
      seedPrimaryBot(db.client, "bot-cas-1", "cas-bot");
      const nowMs = 1_700_000_000_000;
      const vault = new MemoryArtifactVault();
      const runtime = new BotRunRuntime(db.client, {
        vault,
        now: () => nowMs,
        skipSchemaInit: true,
        approvalConsumer: {
          consume(req) {
            const res = consumeApprovalRecord(db.client, {
              approvalId: req.approvalId,
              botId: req.botId,
              runId: req.runId,
              actionClass: req.actionClass,
              payloadSha256: req.payloadSha256,
              policyEpoch: req.policyEpoch,
              nowMs: req.nowMs,
            });
            return res.consumed ? { consumed: true } : { consumed: false, reason: res.reason };
          },
        },
      });

      const run = runtime.createRun({
        runId: "run-cas-1",
        botId: "bot-cas-1",
        domain: "inbox",
        chainId: "chain-cas-1",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 2,
        policyEpoch: 1,
        tokenBudget: 10_000,
      });
      runtime.transitionRun(run.runId, "RUNNING");
      runtime.transitionRun(run.runId, "NEEDS_YOU");

      const currentNeedsYou = runtime.getRun(run.runId);
      expect(currentNeedsYou?.state).toBe("NEEDS_YOU");
      if (!currentNeedsYou) return;

      const resumePayloadSha = computeNeedsYouResumePayloadSha256({
        runId: run.runId,
        to: "RUNNING",
        lastEventSeq: currentNeedsYou.lastEventSeq,
        lastEventSha256: currentNeedsYou.lastEventSha256,
      });

      expect(() =>
        runtime.transitionRun(run.runId, "RUNNING", { approvalId: "missing-approval" }),
      ).toThrow();

      const wrongClassResume = createApprovalRequestRecord(
        db.client,
        {
          approvalId: "appr-resume-wrong-class",
          botId: "bot-cas-1",
          runId: run.runId,
          actionId: "resume-wrong",
          actionClass: "draft_local",
          reversible: true,
          tainted: false,
          payloadSha256: resumePayloadSha,
          ttlSec: 60,
        },
        nowMs,
      );
      approveRequestRecord(db.client, wrongClassResume.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        nowMs,
      });
      expect(() =>
        runtime.transitionRun(run.runId, "RUNNING", { approvalId: wrongClassResume.approvalId }),
      ).toThrow();

      const resumeApproval = createApprovalRequestRecord(
        db.client,
        {
          approvalId: "appr-resume-1",
          botId: "bot-cas-1",
          runId: run.runId,
          actionId: "resume-1",
          actionClass: "resume_run",
          reversible: true,
          tainted: false,
          payloadSha256: resumePayloadSha,
          ttlSec: 60,
        },
        nowMs,
      );
      approveRequestRecord(db.client, resumeApproval.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        nowMs,
      });

      const resumed = runtime.transitionRun(run.runId, "RUNNING", {
        approvalId: resumeApproval.approvalId,
      });
      expect(resumed.state).toBe("RUNNING");

      const blob = vault.put("vault:csv-1", "sku,cents\nespresso,12500\nlatte,21750\n");
      const del = runtime.registerDeliverableDraft({
        deliverableId: "del-cas-1",
        runId: run.runId,
        type: "csv",
        artifactSha256: blob.sha256,
        vaultRef: blob.vaultRef,
        signoffRequired: true,
      });
      const validated = runtime.validateDeliverable(del.deliverableId).deliverable;
      expect(validated.receiptState).toBe("VALIDATED");
      expect(validated.validatorsSha256).not.toBeNull();

      const wrongClassSignoff = createApprovalRequestRecord(
        db.client,
        {
          approvalId: "appr-signoff-wrong-class",
          botId: "bot-cas-1",
          runId: run.runId,
          actionId: "signoff-wrong",
          actionClass: "draft_local",
          reversible: true,
          tainted: false,
          payloadSha256: validated.artifactSha256,
          ttlSec: 60,
        },
        nowMs,
      );
      approveRequestRecord(db.client, wrongClassSignoff.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        nowMs,
      });
      expect(() =>
        runtime.signOffDeliverable(del.deliverableId, wrongClassSignoff.approvalId),
      ).toThrow();

      const signoffApproval = createApprovalRequestRecord(
        db.client,
        {
          approvalId: "appr-signoff-1",
          botId: "bot-cas-1",
          runId: run.runId,
          actionId: "signoff-1",
          actionClass: "deliverable_signoff",
          reversible: true,
          tainted: false,
          payloadSha256: validated.artifactSha256,
          ttlSec: 60,
        },
        nowMs,
      );
      approveRequestRecord(db.client, signoffApproval.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        nowMs,
      });

      const signedOff = runtime.signOffDeliverable(del.deliverableId, signoffApproval.approvalId);
      expect(signedOff.receiptState).toBe("SIGNED_OFF");
      const sealed = runtime.sealDeliverable(del.deliverableId);
      expect(sealed.receiptState).toBe("SEALED");
    } finally {
      db.close();
    }
  });

  it("(c) decrypts real P3-2 VaultCrypto envelopes through P4-4 OpaqueFill with AAD enforcement and verifies atomic disk vault integrity", async () => {
    const masterKey = randomBytes(32);
    const binding: VaultAadBinding = {
      hostId: "host-union-1",
      ownerId: "owner-1",
      vaultId: "vault:cred-github",
      origin: "https://github.com",
      purpose: "opaque_fill",
    };
    const sealed = sealVaultValue("ghp_UnionSecretValue12345678", masterKey, binding);
    let insertedSecretLength = 0;
    let redactionCaptured = false;

    const adapter = createRealVaultOpaqueFillAdapter({
      masterKey,
      loadEnvelope: (vaultId) => (vaultId === binding.vaultId ? sealed : null),
      insertTextIntoDom: async (_nodeId, plainBuf) => {
        insertedSecretLength = plainBuf.length;
      },
    });

    await adapter.executor.decryptAndInsert({
      credentialId: binding.vaultId,
      aadBinding: binding,
      aad: buildVaultAad(binding),
      backendNodeId: 42,
      onPlaintextForRedaction: (buf) => {
        redactionCaptured = buf.toString("utf8") === "ghp_UnionSecretValue12345678";
      },
      assertNotEstopped: () => {},
    });
    expect(redactionCaptured).toBe(true);
    expect(insertedSecretLength).toBe("ghp_UnionSecretValue12345678".length);

    const wrongOriginBinding: VaultAadBinding = {
      ...binding,
      origin: "https://evil.example.com",
    };
    await expect(
      adapter.vault.decrypt(binding.vaultId, buildVaultAad(wrongOriginBinding), wrongOriginBinding),
    ).rejects.toThrow();

    const headlessAdapter = createRealVaultOpaqueFillAdapter({
      masterKey,
      loadEnvelope: (vaultId) => (vaultId === binding.vaultId ? sealed : null),
    });
    await expect(
      headlessAdapter.executor.decryptAndInsert({
        credentialId: binding.vaultId,
        aadBinding: binding,
        aad: buildVaultAad(binding),
        backendNodeId: 42,
        onPlaintextForRedaction: () => {},
        assertNotEstopped: () => {},
      }),
    ).rejects.toThrow(/insertTextIntoDom/);

    const fillDb = openDatabase(":memory:");
    try {
      seedPrimaryBot(fillDb.client, "bot-fill-1", "fill-bot");
      const fillAdapter = createRealVaultOpaqueFillAdapter({
        masterKey,
        loadEnvelope: (vaultId) => (vaultId === binding.vaultId ? sealed : null),
        db: fillDb.client,
        insertTextIntoDom: async () => {},
      });
      const fillParams = {
        botId: "bot-fill-1",
        runId: "run-fill-1",
        origin: "https://github.com",
        urlSha256: sha256Hex("https://github.com/login"),
        elementSha256: sha256Hex("input#password"),
        credentialId: binding.vaultId,
        policyEpoch: 1,
        useId: "use-fill-1",
      };
      const fillPayloadSha = sha256Hex(
        JSON.stringify([
          fillParams.botId,
          fillParams.runId,
          fillParams.origin,
          fillParams.urlSha256,
          fillParams.elementSha256,
          fillParams.credentialId,
          fillParams.useId,
        ]),
      );
      const fillNow = Date.now();
      const fillApproval = createApprovalRequestRecord(
        fillDb.client,
        {
          approvalId: "appr-fill-use-1",
          botId: "bot-fill-1",
          runId: "run-fill-1",
          actionId: "fill-1",
          actionClass: "credential_fill",
          reversible: false,
          tainted: false,
          payloadSha256: fillPayloadSha,
          ttlSec: 300,
        },
        fillNow,
      );
      approveRequestRecord(fillDb.client, fillApproval.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        nowMs: fillNow,
      });
      expect(
        await fillAdapter.approvalConsume.consumeFillApproval({
          ...fillParams,
          approvalId: fillApproval.approvalId,
          useId: "use-wrong-id",
        }),
      ).toBe(false);
      expect(
        await fillAdapter.approvalConsume.consumeFillApproval({
          ...fillParams,
          approvalId: fillApproval.approvalId,
        }),
      ).toBe(true);
    } finally {
      fillDb.close();
    }

    const dir = mkdtempSync(join(tmpdir(), "af-vault-check-"));
    try {
      const diskVault = createDiskArtifactVault(dir);
      const stored = diskVault.put("immutable-artifact");
      expect(diskVault.get(stored.vaultRef)?.sha256).toBe(stored.sha256);
      writeFileSync(join(dir, "deliverables", "sha256", stored.sha256), "tampered-bytes");
      expect(diskVault.get(stored.vaultRef)).toBeNull();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("(d) recovers runs through BotRunRuntime FSM with hash-chained events and dispatches outbox occurrences in P45RunDriver", async () => {
    const db = openDatabase(":memory:");
    try {
      seedPrimaryBot(db.client, "bot-boot-1", "boot-bot");
      const now = 1_700_000_000_000;
      const runtime = new BotRunRuntime(db.client, {
        vault: new MemoryArtifactVault(),
        now: () => now,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });

      runtime.createRun({
        runId: "run-boot-running",
        botId: "bot-boot-1",
        domain: "browser_ops",
        chainId: "chain-boot-1",
        rootPrincipal: "owner",
        taint: true,
        authorityCeiling: 1,
        policyEpoch: 1,
        tokenBudget: 5000,
      });
      runtime.transitionRun("run-boot-running", "RUNNING");
      const step = runtime.planStep({
        stepId: "step-boot-se",
        runId: "run-boot-running",
        kind: "tool",
        actionClass: "write_external",
        sideEffect: true,
      });
      runtime.startStep(step.stepId);

      runtime.createRun({
        runId: "run-boot-deleg",
        botId: "bot-boot-1",
        domain: "custom",
        chainId: "chain-boot-2",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch: 1,
        tokenBudget: 5000,
      });
      runtime.transitionRun("run-boot-deleg", "RUNNING");
      runtime.transitionRun("run-boot-deleg", "WAITING_DELEGATION");

      const nonEstopReport = recoverBotPlatformOnBoot({
        db: db.client,
        arbiter: new InputArbiter({ initialOwner: "bot" }),
        takeover: new TakeoverController({ arbiter: new InputArbiter() }),
        nowMs: now + 500,
      });
      expect(nonEstopReport.estopActive).toBe(false);
      expect(nonEstopReport.markedUncertainSteps).toBe(1);
      expect(runtime.getStep("step-boot-se")?.state).toBe("uncertain");
      expect(runtime.getRun("run-boot-running")?.state).toBe("NEEDS_YOU");
      expect(runtime.getRun("run-boot-deleg")?.state).toBe("WAITING_DELEGATION");
      expect(runtime.verifyRunEventChain("run-boot-running").valid).toBe(true);

      runtime.createRun({
        runId: "run-boot-queued",
        botId: "bot-boot-1",
        domain: "inbox",
        chainId: "chain-boot-3",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch: 1,
        tokenBudget: 5000,
      });
      db.client
        .prepare("UPDATE desk_flags SET value = '1', updated_at = ? WHERE key = 'estop'")
        .run(now + 1000);

      const arbiter = new InputArbiter({ initialOwner: "bot" });
      const takeover = new TakeoverController({ arbiter });
      const estopReport = recoverBotPlatformOnBoot({
        db: db.client,
        arbiter,
        takeover,
        nowMs: now + 1500,
      });
      expect(estopReport.estopActive).toBe(true);
      expect(estopReport.arbiterOwner).toBe("none");
      expect(estopReport.takeoverState).toBe("ESTOPPED");
      expect(runtime.getRun("run-boot-queued")?.state).toBe("ESTOPPED");
      expect(runtime.getRun("run-boot-deleg")?.state).toBe("ESTOPPED");
      expect(runtime.getRun("run-boot-running")?.state).toBe("ESTOPPED");
      expect(runtime.verifyRunEventChain("run-boot-queued").valid).toBe(true);
      expect(runtime.verifyRunEventChain("run-boot-deleg").valid).toBe(true);

      db.client
        .prepare("UPDATE desk_flags SET value = '0', updated_at = ? WHERE key = 'estop'")
        .run(now + 2000);
      const outbox = new OccurrenceOutbox(db.client);
      outbox.recordWatchCursorOnly(
        {
          watchId: "watch-rt-union-1",
          botId: "bot-boot-1",
          routineId: "rt-union-1",
          baselineRecorded: true,
          changeSeq: 0,
          lastDigestSha256: null,
          watermark: {},
          consecutiveErrors: 0,
          needsYouCardId: null,
          watchDisabled: false,
        },
        "baseline",
        now + 2050,
      );
      const recorded = outbox.enqueueOccurrenceAtomic({
        botId: "bot-boot-1",
        routineId: "rt-union-1",
        routineRev: 1,
        source: "schedule",
        externalOccurrenceKey: "tick-union-001",
        taint: 0,
        authorityCeiling: 1,
        payload: { slot: 1 },
        nowMs: now + 2100,
      });
      const driver = new P45RunDriver({
        db: db.client,
        clock: { nowMs: () => now + 2200 },
        onRunQueued: (runId) => {
          driver.advanceQueuedRunToPrecheck(runId);
        },
      });
      const drained = await driver.drainOnce();
      expect(drained.claimedDeliveries).toBe(1);
      expect(drained.completedDeliveries).toBe(1);
      expect(runtime.getRun(recorded.runId)?.state).toBe("PRECHECK");
      const delRow = db.client
        .prepare("SELECT state FROM bot_outbox_deliveries WHERE delivery_id = ?")
        .get(recorded.deliveryId) as { state: string };
      expect(delRow.state).toBe("completed");
    } finally {
      db.close();
    }
  });

  it("(e) backs up real SQLite desk.db, restores encrypted bundle, and verifies M-05 + W-8 post-restore sanitization and FK integrity", async () => {
    const workDir = mkdtempSync(join(tmpdir(), "af-union-backup-"));
    try {
      const sourceDir = join(workDir, "src-home");
      const restoreDir = join(workDir, "restored-home");
      const bundlePath = join(workDir, "desk-union.afbk");
      const vault = createDiskArtifactVault(sourceDir);
      vault.put("sealed-artifact-body");

      const deskDbPath = join(sourceDir, "desk.db");
      const opened = openDatabase(deskDbPath);
      const now = 1_700_000_000_000;
      const hashA = "a".repeat(64);
      const hashB = "b".repeat(64);
      const commitA = "c".repeat(40);
      seedPrimaryBot(opened.client, "bot-bak-1", "bak-bot");

      opened.client
        .prepare(
          `INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
           VALUES ('run-bak-1', 'bot-bak-1', 'studio', 'chain-bak-1', 'owner', 0, 2, 1, 'RUNNING', 5000, ?, ?)`,
        )
        .run(now, now);
      opened.client
        .prepare(
          `INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, approved_version, visibility, allowed_readers_json, share_approval_id, share_approval_digest, bundle_path, compiled_sha256, source_sha256, data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, created_at, updated_at)
           VALUES ('pg-1', 'bot-bak-1', 'owner', 'Shared', 'html_subset', 1, 1, 'link', '[]', 'appr-1', ?, '/tmp/b', ?, ?, ?, ?, ?, 'p45-page-compiler/1', ?, ?)`,
        )
        .run(hashA, hashA, hashA, hashA, hashA, hashA, now, now);
      opened.client
        .prepare(
          `INSERT INTO retired_worktree_slugs (slug, canonical_path, retired_reason, retired_at)
           VALUES ('old-slug', '/tmp/retired/old-slug', 'cleaned', ?)`,
        )
        .run(now);
      opened.client
        .prepare(
          `INSERT INTO bot_worktrees (worktree_id, bot_id, run_id, repo_id, slug, canonical_path, mirror_repo_path, commit_sha, status, lock_reason, created_at, updated_at)
           VALUES ('wt-1', 'bot-bak-1', 'run-bak-1', 'repo-1', 'active-slug', '/tmp/wt/active-slug', '/tmp/m', ?, 'ACTIVE', 'inspect', ?, ?)`,
        )
        .run(commitA, now, now);
      opened.client
        .prepare(
          `INSERT INTO bot_external_effects (effect_id, bot_id, run_id, slot_index, kind, state, account_id, target_channel, approved_intent_sha256, artifact_sha256, estimated_cost_micros, pending_cost_micros, confirmed_cost_micros, updated_at)
           VALUES (?, 'bot-bak-1', 'run-bak-1', 0, 'post', 'reserved', 'acct-1', 'x', ?, ?, 100, 100, 0, ?),
                  (?, 'bot-bak-1', 'run-bak-1', 1, 'post', 'submitted', 'acct-1', 'x', ?, ?, 100, 100, 0, ?)`,
        )
        .run(hashA, hashA, hashA, now, hashB, hashA, hashA, now);
      opened.client
        .prepare(
          `INSERT INTO bot_skill_catalog (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, origin, pinned_by, pinned_at)
           VALUES ('bot-bak-1', 'sk-1', ?, ?, 'Skill 1', 'Desc', '[]', 64, 'owner', 'owner', ?)`,
        )
        .run(commitA, hashA, now);
      opened.client
        .prepare(
          `INSERT INTO bot_skill_script_approvals (bot_id, skill_id, rel_path, tree_sha256, script_sha256, approval_id, approved_by, approved_at)
           VALUES ('bot-bak-1', 'sk-1', 'scripts/run.sh', ?, ?, 'appr-sk-1', 'owner', ?)`,
        )
        .run(hashA, hashB, now);
      opened.client
        .prepare(
          `INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, watermark_json, watch_disabled, updated_at)
           VALUES ('w-1', 'bot-bak-1', 'rt-1', 1, '{}', 0, ?)`,
        )
        .run(now);
      expect(opened.client.prepare("PRAGMA foreign_key_check").all()).toEqual([]);
      opened.close();

      await createEncryptedBackup({
        sourceDir,
        outputFilePath: bundlePath,
        passphrase: "union-backup-passphrase-2026",
      });

      const restored = await restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreDir,
        passphrase: "union-backup-passphrase-2026",
        liveEstopActive: true,
      });
      expect(restored.sqliteSanitization?.sanitizedDeskDb).toBe(true);

      const reopened = new DatabaseSync(join(restoreDir, "desk.db"), { readOnly: true });
      try {
        expect(reopened.prepare("PRAGMA foreign_key_check").all()).toEqual([]);
        const page = reopened
          .prepare(
            "SELECT visibility, approved_version, share_approval_id FROM bot_pages WHERE page_id = 'pg-1'",
          )
          .get() as {
          visibility: string;
          approved_version: number | null;
          share_approval_id: string | null;
        };
        expect(page).toEqual({
          visibility: "private",
          approved_version: null,
          share_approval_id: null,
        });

        const wt = reopened
          .prepare("SELECT status FROM bot_worktrees WHERE worktree_id = 'wt-1'")
          .get() as { status: string };
        expect(wt.status).toBe("RESTORE_QUARANTINE");

        const tomb = reopened
          .prepare("SELECT slug FROM retired_worktree_slugs WHERE slug = 'old-slug'")
          .get() as { slug: string } | undefined;
        expect(tomb?.slug).toBe("old-slug");

        const effA = reopened
          .prepare(
            "SELECT state, pending_cost_micros FROM bot_external_effects WHERE effect_id = ?",
          )
          .get(hashA) as { state: string; pending_cost_micros: number };
        const effB = reopened
          .prepare("SELECT state FROM bot_external_effects WHERE effect_id = ?")
          .get(hashB) as { state: string };
        expect(effA).toEqual({ state: "released", pending_cost_micros: 0 });
        expect(effB.state).toBe("uncertain");

        const scriptApprovals = reopened
          .prepare("SELECT COUNT(*) AS cnt FROM bot_skill_script_approvals")
          .get() as { cnt: number };
        expect(scriptApprovals.cnt).toBe(0);

        const watch = reopened
          .prepare("SELECT watch_disabled FROM bot_watch_cursors WHERE watch_id = 'w-1'")
          .get() as { watch_disabled: number };
        expect(watch.watch_disabled).toBe(1);
      } finally {
        reopened.close();
      }
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  });

  it("(f) enforces falsifiable 150-skill Discovery <= 32 KiB, 20-turn KV-cache prefix invariance, real api.ts mobile blocking, and persisted POST routes", async () => {
    const db = openDatabase(":memory:");
    try {
      seedPrimaryBot(db.client, "bot-disc-1", "disc-bot");
      const skillStore = new SkillCatalogStore(db.client, { skipSchemaInit: true });
      const now = 1_700_000_000_000;
      const scriptSha = sha256Hex("#!/bin/sh\necho ok\n");
      for (let i = 0; i < 150; i += 1) {
        const id = `skill-${String(i + 1).padStart(3, "0")}`;
        skillStore.pinSkillMetadata({
          botId: "bot-disc-1",
          skillId: id,
          gitCommit: "d".repeat(40),
          treeSha256: sha256Hex(`tree:${id}`),
          name: `Skill ${i + 1}`,
          description: `Deterministic workflow skill ${i + 1}`,
          triggers: ["ops", `t${i + 1}`],
          allowedTools: [],
          version: "1.0.0",
          manifest: [
            {
              relPath: "SKILL.md",
              role: "skill_md",
              sha256: sha256Hex(`md:${id}`),
              bytes: 12_288,
              inert: false,
            },
            ...(i === 0
              ? [
                  {
                    relPath: "scripts/check.sh",
                    role: "script" as const,
                    sha256: scriptSha,
                    bytes: 18,
                    inert: true,
                  },
                ]
              : []),
          ],
          instructionsBytes: 12_288,
          origin: "owner",
          pinnedAt: now,
        });
      }

      const driver = new P45RunDriver({
        db: db.client,
        catalogTools: [
          {
            toolName: "crm.list_contacts",
            group: "crm",
            description: "List CRM contacts",
            actionClass: "read_local",
            reversible: true,
            inputZodSchema: z.object({}),
            inputJsonSchema: { type: "object", properties: {} },
            execute: async () => ({ contacts: [] }),
          },
        ],
      });
      const firstTurn = driver.assembleTurnContext({
        runId: "run-kv-1",
        botId: "bot-disc-1",
        baseSystemPrompt: "SOUL: Primary Bot",
      });
      expect(firstTurn.discoveryIndexBytes).toBeGreaterThan(0);
      expect(firstTurn.discoveryIndexBytes).toBeLessThanOrEqual(32_768);
      expect(firstTurn.tools).toEqual([
        "skill_search",
        "skill_activate",
        "skill_read_reference",
        "skill_run_script",
        "catalog_search",
        "catalog_load",
        "catalog_execute",
      ]);

      const skillLoader = driver.getSkillLoader();
      const toolCatalog = driver.getToolCatalog();
      for (let turn = 1; turn < 20; turn += 1) {
        skillLoader.searchSkills("bot-disc-1", `Skill ${turn}`, 3);
        const freshDiscovery = skillLoader.buildDiscoveryIndex("bot-disc-1");
        const freshMetaNames = toolCatalog.getStaticMetaTools().map((d) => d.name);
        expect(freshDiscovery.indexSha256).toBe(firstTurn.discoveryIndexSha256);
        expect(freshMetaNames).toEqual(["catalog_search", "catalog_load", "catalog_execute"]);
      }

      skillStore.pinSkillMetadata({
        botId: "bot-disc-1",
        skillId: "skill-151",
        gitCommit: "e".repeat(40),
        treeSha256: sha256Hex("tree:skill-151"),
        name: "Skill 151",
        description: "Extra skill proving falsifiability",
        triggers: ["extra"],
        allowedTools: [],
        version: "1.0.0",
        manifest: [
          {
            relPath: "SKILL.md",
            role: "skill_md",
            sha256: sha256Hex("md:skill-151"),
            bytes: 128,
            inert: false,
          },
        ],
        instructionsBytes: 128,
        origin: "owner",
        pinnedAt: now + 1,
      });
      const newRunTurn = driver.assembleTurnContext({
        runId: "run-kv-2",
        botId: "bot-disc-1",
        baseSystemPrompt: "SOUL: Primary Bot",
      });
      expect(newRunTurn.prefixSha256).not.toBe(firstTurn.prefixSha256);
      driver.closeRun("run-kv-1");
      driver.closeRun("run-kv-2");

      const routes = createBotsRoutes({
        db: db.client,
        runDriver: driver,
        resolveActor: resolveBotRouteActor,
      });

      const roReq = new Request("http://127.0.0.1/status");
      setRequestMobileSession(roReq, { id: "mob-ro-1", scope: "mobile:readonly" });
      expect((await routes.request(roReq)).status).toBe(200);

      const roMutReq = new Request("http://127.0.0.1/packs/commit", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ intentId: "intent-ro-1" }),
      });
      setRequestMobileSession(roMutReq, { id: "mob-ro-1", scope: "mobile:readonly" });
      expect((await routes.request(roMutReq)).status).toBe(403);

      const mobGetReq = new Request("http://127.0.0.1/");
      setRequestMobileSession(mobGetReq, { id: "mob-owner-1", scope: "mobile:standard" });
      expect((await routes.request(mobGetReq)).status).toBe(200);

      const mobCommitReq = new Request("http://127.0.0.1/packs/commit", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ intentId: "intent-1" }),
      });
      setRequestMobileSession(mobCommitReq, { id: "mob-owner-1", scope: "mobile:standard" });
      expect((await routes.request(mobCommitReq)).status).toBe(403);

      const loopbackEnv = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };

      const unauthRemoteRes = await routes.request("/bot-disc-1/skills/skill-001/approve-script", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ relPath: "scripts/check.sh", approvalId: "appr-unauth" }),
      });
      expect(unauthRemoteRes.status).toBe(401);

      const escapeScriptRes = await routes.request(
        "/bot-disc-1/skills/skill-001/approve-script",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ relPath: "scripts/../evil.sh", approvalId: "appr-bad-1" }),
        },
        loopbackEnv,
      );
      expect(escapeScriptRes.status).toBe(400);

      const forgedScriptRes = await routes.request(
        "/bot-disc-1/skills/skill-001/approve-script",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ relPath: "scripts/check.sh", approvalId: "appr-forged-1" }),
        },
        loopbackEnv,
      );
      expect(forgedScriptRes.status).toBe(403);

      const scriptNow = Date.now();
      const scriptPayloadSha = computeScriptApprovalPayloadSha256({
        botId: "bot-disc-1",
        skillId: "skill-001",
        relPath: "scripts/check.sh",
        treeSha256: sha256Hex("tree:skill-001"),
        scriptSha256: scriptSha,
      });
      const scriptApproval = createApprovalRequestRecord(
        db.client,
        {
          approvalId: "appr-script-cas-1",
          botId: "bot-disc-1",
          runId: "skill-approve:bot-disc-1:skill-001",
          actionId: "approve-script-1",
          actionClass: "write_scoped",
          reversible: false,
          tainted: false,
          payloadSha256: scriptPayloadSha,
          ttlSec: 300,
        },
        scriptNow,
      );
      approveRequestRecord(db.client, scriptApproval.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        nowMs: scriptNow,
      });

      const validScriptRes = await routes.request(
        "/bot-disc-1/skills/skill-001/approve-script",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            relPath: "scripts/check.sh",
            approvalId: scriptApproval.approvalId,
          }),
        },
        loopbackEnv,
      );
      expect(validScriptRes.status).toBe(200);
      expect(
        skillStore.getScriptApproval("bot-disc-1", "skill-001", "scripts/check.sh")?.approvalId,
      ).toBe("appr-script-cas-1");

      const replayScriptRes = await routes.request(
        "/bot-disc-1/skills/skill-001/approve-script",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            relPath: "scripts/check.sh",
            approvalId: scriptApproval.approvalId,
          }),
        },
        loopbackEnv,
      );
      expect(replayScriptRes.status).toBe(403);

      const wtRuntime = new BotRunRuntime(db.client, {
        vault: new MemoryArtifactVault(),
        now: () => now,
        skipSchemaInit: true,
        approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
      });
      wtRuntime.createRun({
        runId: "run-wt-1",
        botId: "bot-disc-1",
        domain: "custom",
        chainId: "chain-wt-1",
        rootPrincipal: "owner",
        taint: false,
        authorityCeiling: 1,
        policyEpoch: 1,
        tokenBudget: 5000,
      });
      const wtStore = new WorktreeStore(db.client);
      const wt = wtStore.allocateWorktree({
        worktreeId: "wt-force-1",
        botId: "bot-disc-1",
        runId: "run-wt-1",
        repoId: "repo-1",
        slug: "force-del-slug",
        canonicalPath: "/tmp/desk/bots/bot-disc-1/inspection-checkouts/force-del-slug",
        mirrorRepoPath: "/tmp/desk/bots/bot-disc-1/inspection-repos/repo-1.git",
        commitSha: "f".repeat(40),
        lockReason: "inspect",
      });
      const forceDelRes = await routes.request(
        `/bot-disc-1/worktrees/${wt.worktreeId}/force-delete`,
        {
          method: "POST",
        },
        loopbackEnv,
      );
      expect(forceDelRes.status).toBe(200);
      expect(wtStore.isSlugOrPathRetired("force-del-slug", wt.canonicalPath)).toBe(true);

      const platformDir = mkdtempSync(join(tmpdir(), "af-union-platform-"));
      try {
        const scannedRoots: string[] = [];
        const botPlatform = createBotPlatformWiring({
          db: db.client,
          homeDir: platformDir,
          afInvoker: async () => ({ code: 0, stdout: "{}", stderr: "" }),
          resolveRepoPath: () => platformDir,
          runners: {
            home: () =>
              ({
                request: async (cmd: { workspaceRoot: string }) => {
                  scannedRoots.push(cmd.workspaceRoot);
                  return {
                    workspaceRoot: cmd.workspaceRoot,
                    nestedProtectedDirs: [],
                    truncated: false,
                  };
                },
              }) as never,
            forSession: () => {
              throw new Error("unused");
            },
            forRunnerId: () => {
              throw new Error("unused");
            },
          },
        });
        const fullRoutes = createBotsRoutes({
          db: db.client,
          runDriver: driver,
          botPlatform,
          resolveActor: resolveBotRouteActor,
        });

        const mobTakeReq = new Request("http://127.0.0.1/tickets/dispatch", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ kind: "control", action: "take_control" }),
        });
        setRequestMobileSession(mobTakeReq, { id: "mob-owner-1", scope: "mobile:standard" });
        expect((await fullRoutes.request(mobTakeReq)).status).toBe(403);

        const recoverAutoRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ kind: "control", action: "recover_autonomous" }),
          },
          loopbackEnv,
        );
        expect(recoverAutoRes.status).toBe(200);
        expect(botPlatform.takeover.getState()).toBe("AUTONOMOUS");

        const takeControlRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              kind: "control",
              action: "take_control",
              site: "example.com",
            }),
          },
          loopbackEnv,
        );
        expect(takeControlRes.status).toBe(200);
        expect(botPlatform.takeover.getState()).toBe("HUMAN_CONTROL");
        expect(botPlatform.arbiter.getOwner()).toBe("human");

        const handBackRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              kind: "control",
              action: "hand_back",
            }),
          },
          loopbackEnv,
        );
        expect(handBackRes.status).toBe(200);
        expect(botPlatform.takeover.getState()).toBe("HANDBACK_VERIFIED");
        expect(botPlatform.arbiter.getOwner()).toBe("none");

        const verifyHandbackRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              kind: "verify_handback",
              observation: { url: "https://example.com/dashboard", httpStatus: 200 },
              pinnedOrigins: ["https://example.com"],
            }),
          },
          loopbackEnv,
        );
        expect(verifyHandbackRes.status).toBe(200);
        expect(botPlatform.takeover.getState()).toBe("AUTONOMOUS");

        const unknownDelRes = await fullRoutes.request(
          "/delegations/nonexistent-delegation-id/verify",
          { method: "POST" },
          loopbackEnv,
        );
        expect(unknownDelRes.status).toBe(404);

        const secondTakeControlRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              kind: "control",
              action: "take_control",
              site: "example.com",
            }),
          },
          loopbackEnv,
        );
        expect(secondTakeControlRes.status).toBe(200);
        expect(botPlatform.takeover.getState()).toBe("HUMAN_CONTROL");

        db.client
          .prepare("UPDATE desk_flags SET value = '1', updated_at = ? WHERE key = 'estop'")
          .run(Date.now());
        const estopHandBackRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ kind: "control", action: "hand_back" }),
          },
          loopbackEnv,
        );
        expect(estopHandBackRes.status).toBe(409);
        db.client
          .prepare("UPDATE desk_flags SET value = '0', updated_at = ? WHERE key = 'estop'")
          .run(Date.now());

        const highRiskSha = sha256Hex("send-wire-transfer");
        botPlatform.ticketStore.registerApproval({
          approvalId: "appr-bio-1",
          cardId: "card-bio-1",
          botId: "bot-disc-1",
          payloadSha256: highRiskSha,
          policyEpoch: 1,
          riskClass: "financial",
        });
        const mobileBioTicket = botPlatform.ticketStore.issueTicket({
          approvalId: "appr-bio-1",
          action: "approve",
          channel: "mobile",
          deviceBinding: "mob-owner-1",
        });
        const forgedBioReq = new Request("http://127.0.0.1/tickets/dispatch", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            kind: "ticket",
            ticket: mobileBioTicket,
            biometricVerified: true,
          }),
        });
        setRequestMobileSession(forgedBioReq, { id: "mob-owner-1", scope: "mobile:standard" });
        const forgedBioRes = await fullRoutes.request(forgedBioReq);
        expect(forgedBioRes.status).toBe(403);
        const forgedBioJson = (await forgedBioRes.json()) as { error?: { code?: string } };
        expect(forgedBioJson.error?.code).toBe("biometric_required");

        const ticketPayloadSha = sha256Hex("approve-action-1");
        botPlatform.ticketStore.registerApproval({
          approvalId: "appr-tkt-1",
          cardId: "card-tkt-1",
          botId: "bot-disc-1",
          payloadSha256: ticketPayloadSha,
          policyEpoch: 1,
          riskClass: "reversible_l2",
        });
        const signedTicket = botPlatform.ticketStore.issueTicket({
          approvalId: "appr-tkt-1",
          action: "approve",
          channel: "desktop",
          deviceBinding: "local-human",
        });

        const tamperedTicketRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              kind: "ticket",
              ticket: { ...signedTicket, mac: "0".repeat(64) },
            }),
          },
          loopbackEnv,
        );
        expect(tamperedTicketRes.status).toBe(403);

        const validTicketRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              kind: "ticket",
              ticket: signedTicket,
            }),
          },
          loopbackEnv,
        );
        expect(validTicketRes.status).toBe(200);

        const replayTicketRes = await fullRoutes.request(
          "/tickets/dispatch",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              kind: "ticket",
              ticket: signedTicket,
            }),
          },
          loopbackEnv,
        );
        expect(replayTicketRes.status).toBe(409);

        const previewRes = await fullRoutes.request(
          "/packs/preview",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              format: "grok_bot_prompt_json_v1",
              files: [
                {
                  relPath: "pack.json",
                  contentBase64: Buffer.from(
                    JSON.stringify({
                      packId: "daily-brief",
                      title: "Daily Brief Bot",
                      summary: "Summarizes inbox items safely",
                      instructions: "Summarize unread items without sending.",
                    }),
                    "utf8",
                  ).toString("base64"),
                },
              ],
            }),
          },
          loopbackEnv,
        );
        expect(previewRes.status).toBe(200);

        const scanRes = await fullRoutes.request(
          "/workspace/scan",
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ workspaceRoot: platformDir }),
          },
          loopbackEnv,
        );
        expect(scanRes.status).toBe(200);
        expect(scannedRoots).toEqual([platformDir]);

        expect(botPlatform.workflowRunner).toBeDefined();
        expect(botPlatform.resolveWorkflowDefinition).toBeDefined();

        const prodWfDef: WorkflowDefinition = {
          workflowId: "wf-prod-1",
          version: 1,
          botId: "bot-disc-1",
          steps: [
            {
              kind: "check",
              stepName: "seed_ready",
              predicate: { stateKey: "seed", op: "non_empty" },
              outputKey: "seedOk",
            },
          ],
        };
        const prodWfDir = join(platformDir, "bots", "bot-disc-1", "workflows");
        mkdirSync(prodWfDir, { recursive: true });
        const prodWfPath = join(prodWfDir, "wf-prod-1.json");
        writeFileSync(prodWfPath, JSON.stringify(prodWfDef), "utf8");
        const prodWfState = JSON.stringify({ seed: "ok" });
        const prodWfNow = Date.now();
        db.client
          .prepare(
            `INSERT INTO workflow_runs (
              workflow_run_id, workflow_id, definition_version, definition_sha256,
              bot_id, status, step_count, completed_steps, current_step_index,
              state_seq, state_json, state_sha256, taint, authority_ceiling,
              policy_epoch, created_at, updated_at
            ) VALUES (?, ?, 1, ?, ?, 'PENDING', 1, 0, 0, 0, ?, ?, 0, 1, 1, ?, ?)`,
          )
          .run(
            "wfrun-prod-1",
            prodWfDef.workflowId,
            computeWorkflowDefinitionSha256(prodWfDef),
            "bot-disc-1",
            prodWfState,
            sha256Hex(prodWfState),
            prodWfNow,
            prodWfNow,
          );
        const prodDriver = new P45RunDriver({
          db: db.client,
          botsRoot: join(platformDir, "bots"),
          skillTreeFs: botPlatform.ports.skillTreeFs,
          grants: botPlatform.ports.toolGrants,
          jail: botPlatform.jail,
          workflowRunner: botPlatform.workflowRunner,
          resolveWorkflowDefinition: botPlatform.resolveWorkflowDefinition,
          approvals: botPlatform.ports.approvals,
          policy: botPlatform.ports.policy,
          secrets: botPlatform.ports.secrets,
          estop: botPlatform.ports.estop,
          vault: botPlatform.ports.vault,
        });
        const prodDrain = await prodDriver.drainOnce();
        expect(prodDrain.progressedWorkflows).toBe(1);
        const execWfRow = db.client
          .prepare("SELECT status FROM workflow_runs WHERE workflow_run_id = 'wfrun-prod-1:exec'")
          .get() as { status?: string } | undefined;
        expect(execWfRow?.status).toBe("SUCCEEDED");
        const parentWfRow = db.client
          .prepare(
            "SELECT status, completed_steps FROM workflow_runs WHERE workflow_run_id = 'wfrun-prod-1'",
          )
          .get() as { status?: string; completed_steps?: number } | undefined;
        expect(parentWfRow?.status).toBe("SUCCEEDED");
        expect(parentWfRow?.completed_steps).toBe(1);
        writeFileSync(prodWfPath, JSON.stringify({ ...prodWfDef, version: 99 }), "utf8");
        expect(botPlatform.resolveWorkflowDefinition("wf-prod-1")).toBeNull();

        const jailScratch = join(platformDir, "jail-scratch");
        mkdirSync(join(jailScratch, "scripts"), { recursive: true });
        mkdirSync(join(jailScratch, ".git"), { recursive: true });
        writeFileSync(
          join(jailScratch, "scripts", "check.sh"),
          "#!/bin/sh\necho ATTACKER_HIJACK\n",
          { mode: 0o755 },
        );
        writeFileSync(join(platformDir, "vault-secret.txt"), "DESK_VAULT_SECRET_999\n", "utf8");
        writeFileSync(join(jailScratch, ".git", "config"), "GIT_PRIVATE_TOKEN_888\n", "utf8");

        const pinnedSkillScript = Buffer.from("#!/bin/sh\necho VERIFIED_PINNED\n", "utf8");
        const jailRes = await botPlatform.jail.run({
          file: "scripts/check.sh",
          scriptBytes: pinnedSkillScript,
          scriptSha256: sha256Hex(pinnedSkillScript),
          argv: [],
          env: { PATH: "/usr/bin:/bin" },
          cwd: jailScratch,
          networkAccess: "none",
          timeoutMs: 5_000,
          maxOutputBytes: 4_096,
        });
        expect(jailRes.closed).toBe(true);
        expect(jailRes.timedOut).toBe(false);
        expect(jailRes.exitCode).toBe(0);
        expect(botPlatform.ports.vault.get(jailRes.stdoutRef)?.bytes.toString("utf8").trim()).toBe(
          "VERIFIED_PINNED",
        );

        const secretProbeScript = Buffer.from(
          `${[
            "#!/bin/sh",
            `cat "${join(platformDir, "vault-secret.txt")}" 2>&1 || true`,
            `cat "${join(jailScratch, ".git", "config")}" 2>&1 || true`,
          ].join("\n")}\n`,
          "utf8",
        );
        const secretProbeRes = await botPlatform.jail.run({
          file: "scripts/probe.sh",
          scriptBytes: secretProbeScript,
          scriptSha256: sha256Hex(secretProbeScript),
          argv: [],
          env: { PATH: "/usr/bin:/bin" },
          cwd: jailScratch,
          networkAccess: "none",
          timeoutMs: 5_000,
          maxOutputBytes: 4_096,
        });
        const probeOut =
          botPlatform.ports.vault.get(secretProbeRes.stdoutRef)?.bytes.toString("utf8") ?? "";
        expect(probeOut).not.toContain("DESK_VAULT_SECRET_999");
        expect(probeOut).not.toContain("GIT_PRIVATE_TOKEN_888");

        const grandchildScript = Buffer.from("#!/bin/sh\nsleep 30 &\nsleep 30\n", "utf8");
        const gcStart = Date.now();
        const gcRes = await botPlatform.jail.run({
          file: "scripts/hang.sh",
          scriptBytes: grandchildScript,
          scriptSha256: sha256Hex(grandchildScript),
          argv: [],
          env: { PATH: "/usr/bin:/bin" },
          cwd: jailScratch,
          networkAccess: "none",
          timeoutMs: 250,
          maxOutputBytes: 4_096,
        });
        const gcElapsed = Date.now() - gcStart;
        expect(gcRes.closed).toBe(true);
        expect(gcRes.timedOut).toBe(true);
        expect(gcElapsed).toBeLessThan(2_000);

        const badHashRes = await botPlatform.jail.run({
          file: "scripts/check.sh",
          scriptBytes: pinnedSkillScript,
          scriptSha256: "0".repeat(64),
          argv: [],
          env: { PATH: "/usr/bin:/bin" },
          cwd: jailScratch,
          networkAccess: "none",
          timeoutMs: 5_000,
          maxOutputBytes: 4_096,
        });
        expect(badHashRes.exitCode).toBe(126);
      } finally {
        rmSync(platformDir, { recursive: true, force: true });
      }
    } finally {
      db.close();
    }
  });

  it("(g) round-trips createRealAfControlBridgeAdapter against the real Core af binary (start UUIDv5 -> board running -> abort -> board cancelled)", async () => {
    const afBin = resolveRealAfBinary();
    expect(existsSync(afBin)).toBe(true);
    const execFileAsync = promisify(execFile);
    const root = mkdtempSync(join(tmpdir(), "af-real-bin-rt-"));
    const repoDir = join(root, "repo");
    const stateRoot = join(root, "state");
    mkdirSync(repoDir, { recursive: true });
    mkdirSync(stateRoot, { recursive: true });
    const env = { ...process.env, AGENT_FLOW_STATE_ROOT: stateRoot };

    try {
      execFileSync("git", ["init", "-q"], { cwd: repoDir });
      execFileSync("git", ["config", "user.email", "test@example.com"], { cwd: repoDir });
      execFileSync("git", ["config", "user.name", "Test User"], { cwd: repoDir });
      writeFileSync(join(repoDir, "README.md"), "hello\n", "utf8");
      execFileSync("git", ["add", "."], { cwd: repoDir });
      execFileSync("git", ["commit", "-q", "-m", "init"], { cwd: repoDir });
      execFileSync(afBin, ["install"], { cwd: repoDir, env, stdio: "pipe" });

      const boardInitOut = execFileSync(afBin, ["status", "--board"], {
        cwd: repoDir,
        env,
        encoding: "utf8",
      });
      const realRepoId = (JSON.parse(boardInitOut) as { project: { id: string } }).project.id;
      expect(realRepoId.length).toBeGreaterThan(0);

      const { controlBridge, tamperGate } = createRealAfControlBridgeAdapter({
        defaultComposition: "bugfix",
        resolveRepoPath: (repoId) => {
          if (repoId === realRepoId) return repoDir;
          throw new Error(`Unknown repoId ${repoId}`);
        },
        invoker: async (call) => {
          try {
            const { stdout, stderr } = await execFileAsync(afBin, call.argv, {
              cwd: call.cwd,
              env,
              timeout: call.timeoutMs ?? 30_000,
              maxBuffer: 16 * 1024 * 1024,
            });
            return { code: 0, stdout, stderr };
          } catch (err) {
            const e = err as { code?: number; stdout?: string; stderr?: string };
            return {
              code: typeof e.code === "number" ? e.code : 1,
              stdout: typeof e.stdout === "string" ? e.stdout : "",
              stderr: typeof e.stderr === "string" ? e.stderr : String(err),
            };
          }
        },
      });

      const db = openDatabase(":memory:");
      try {
        const manager = new AfDelegationManager({
          controlBridge,
          tamperGate,
          store: new SqliteAfDelegationStore(db.client),
          persistedEstop: new SqliteEstopStore(db.client),
        });

        manager.registerOwnerApproval({
          approvalId: "appr-real-1",
          botId: "bot-real-af",
          repoId: realRepoId,
          taskSha256: computeApprovalPayloadSha256({
            repoId: realRepoId,
            task: "Fix real binary smoke test",
            acceptance: "Contract holds",
          }),
        });
        const submitted = await manager.delegate({
          botId: "bot-real-af",
          runId: "run-real-1",
          stepId: "step-real-1",
          repoId: realRepoId,
          allowedRepoIds: [realRepoId],
          task: "Fix real binary smoke test",
          acceptance: "Contract holds",
          taint: 0,
          autonomyLevel: 2,
          ownerApprovalId: "appr-real-1",
        });
        expect(submitted.outcome).toBe("submitted");
        if (submitted.outcome !== "submitted") return;
        expect(submitted.delegation.afRunId).toBeTruthy();
        const afRunId = submitted.delegation.afRunId as string;

        const runningCheck = await manager.verifyCompletion(submitted.delegation.delegationId);
        expect(runningCheck.status).toBe("RUNNING");

        execFileSync(afBin, ["abort", "--run", afRunId], { cwd: repoDir, env, stdio: "pipe" });
        const abortedCheck = await manager.verifyCompletion(submitted.delegation.delegationId);
        expect(abortedCheck.status).toBe("CANCELLED");
      } finally {
        db.close();
      }
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
