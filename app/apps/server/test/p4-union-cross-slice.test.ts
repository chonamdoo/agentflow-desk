import { createHash, randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { describe, expect, it } from "vitest";
import {
  AfDelegationManager,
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
import { SkillCatalogStore } from "../src/bots/scenarios/skill-catalog-store";
import { openDatabase } from "../src/db/client";
import { createBotsRoutes } from "../src/routes/bots";
import { buildVaultAad, sealVaultValue, type VaultAadBinding } from "../src/security/vault-crypto";

function sha256Hex(value: Buffer | string): string {
  return createHash("sha256").update(value).digest("hex");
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
  it("(a) round-trips real AfDelegationManager through P4-2 receipt-validators and verifies non-destructive W-7 registry composition", async () => {
    const headCommit = "1".repeat(40);
    const scopeSha = "2".repeat(64);
    const diffSnapshot = "diff --git a/src/ok.ts b/src/ok.ts\n+export const unionOk = true;\n";
    const { controlBridge, tamperGate } = createRealAfControlBridgeAdapter({
      resolveRepoPath: () => process.cwd(),
      invoker: {
        af: async (call) => {
          if (call.argv[0] === "start") {
            return { code: 0, stdout: JSON.stringify({ run_id: "af-union-run-1" }), stderr: "" };
          }
          if (call.argv[0] === "status" && call.argv.includes("--summary")) {
            return {
              code: 0,
              stdout: JSON.stringify({
                state: "done",
                repo_id: "repo-union",
                head_commit: headCommit,
                diff_snapshot: diffSnapshot,
                diff_summary: "1 file changed",
                scope_exec_output_sha256: scopeSha,
              }),
              stderr: "",
            };
          }
          return {
            code: 0,
            stdout: JSON.stringify([{ event: "run.done", commit: headCommit }]),
            stderr: "",
          };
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
      });
      expect(submitted.outcome).toBe("submitted");
      if (submitted.outcome !== "submitted") return;

      const observed = await manager.verifyCompletion(submitted.delegation.delegationId);
      expect(observed.status).toBe("DONE_VERIFIED");
      if (observed.status !== "DONE_VERIFIED") return;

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

  it("(b) wires real P4-1 BotApprovalsStore CAS into P4-2 BotRunRuntime signOffDeliverable and NEEDS_YOU resume", () => {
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

      const resumeApproval = createApprovalRequestRecord(
        db.client,
        {
          approvalId: "appr-resume-1",
          botId: "bot-cas-1",
          runId: run.runId,
          actionId: "resume-1",
          actionClass: "draft_local",
          reversible: true,
          tainted: false,
          payloadSha256: resumePayloadSha,
          policyEpoch: 1,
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

      const signoffApproval = createApprovalRequestRecord(
        db.client,
        {
          approvalId: "appr-signoff-1",
          botId: "bot-cas-1",
          runId: run.runId,
          actionId: "signoff-1",
          actionClass: "draft_local",
          reversible: true,
          tainted: false,
          payloadSha256: validated.artifactSha256,
          policyEpoch: 1,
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

  it("(c) decrypts real P3-2 VaultCrypto envelopes through the P4-4 OpaqueFill single-process adapter with AAD enforcement", async () => {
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
  });

  it("(d) enforces boot recovery of persisted desk_flags.estop, InputArbiter none, and TakeoverController BLOCKED_RECOVERY", () => {
    const db = openDatabase(":memory:");
    try {
      seedPrimaryBot(db.client, "bot-boot-1", "boot-bot");
      const now = 1_700_000_000_000;
      db.client
        .prepare("UPDATE desk_flags SET value = '1', updated_at = ? WHERE key = 'estop'")
        .run(now);
      db.client
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling,
            policy_epoch, state, token_budget, created_at, updated_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "run-boot-1",
          "bot-boot-1",
          "browser_ops",
          "chain-boot-1",
          "owner",
          1,
          1,
          1,
          "RUNNING",
          5000,
          now,
          now,
        );

      const arbiter = new InputArbiter({ initialOwner: "bot" });
      const takeover = new TakeoverController({ arbiter });
      const report = recoverBotPlatformOnBoot({
        db: db.client,
        arbiter,
        takeover,
        nowMs: now + 1000,
      });

      expect(report.estopActive).toBe(true);
      expect(report.recoveredRuns).toBe(1);
      expect(report.arbiterOwner).toBe("none");
      expect(report.takeoverState).toBe("BLOCKED_RECOVERY");

      const row = db.client
        .prepare("SELECT state, taint FROM bot_runs WHERE run_id = 'run-boot-1'")
        .get() as { state: string; taint: number };
      expect(row).toEqual({ state: "ESTOPPED", taint: 1 });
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
          `INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, watermark_json, paused, updated_at)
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
          .prepare("SELECT paused FROM bot_watch_cursors WHERE watch_id = 'w-1'")
          .get() as { paused: number };
        expect(watch.paused).toBe(1);
      } finally {
        reopened.close();
      }
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  });

  it("(f) enforces 150-skill Discovery <= 32 KiB and 20-turn KV-cache prefix invariance across P45RunDriver + mobile route blocking", async () => {
    const db = openDatabase(":memory:");
    try {
      seedPrimaryBot(db.client, "bot-disc-1", "disc-bot");
      const skillStore = new SkillCatalogStore(db.client, { skipSchemaInit: true });
      const now = 1_700_000_000_000;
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
          ],
          instructionsBytes: 12_288,
          origin: "owner",
          pinnedAt: now,
        });
      }

      const driver = new P45RunDriver({ db: db.client });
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

      for (let turn = 1; turn < 20; turn += 1) {
        const ctx = driver.assembleTurnContext({
          runId: "run-kv-1",
          botId: "bot-disc-1",
          baseSystemPrompt: "SOUL: Primary Bot",
        });
        expect(ctx.prefixSha256).toBe(firstTurn.prefixSha256);
      }
      driver.closeRun("run-kv-1");

      const mobileRoutes = createBotsRoutes({
        db: db.client,
        runDriver: driver,
        resolveActor: () => ({ kind: "mobile_owner", id: "mobile-1" }),
      });
      const mobileCommitRes = await mobileRoutes.request("/packs/commit", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ intentId: "intent-1" }),
      });
      expect(mobileCommitRes.status).toBe(403);

      const desktopRoutes = createBotsRoutes({
        db: db.client,
        runDriver: driver,
        resolveActor: () => ({ kind: "desktop_owner", id: "desktop-1" }),
      });
      const desktopBotsRes = await desktopRoutes.request("/");
      expect(desktopBotsRes.status).toBe(200);
      const desktopBotsJson = (await desktopBotsRes.json()) as { bots: Array<{ botId: string }> };
      expect(desktopBotsJson.bots.some((b) => b.botId === "bot-disc-1")).toBe(true);
    } finally {
      db.close();
    }
  });
});
