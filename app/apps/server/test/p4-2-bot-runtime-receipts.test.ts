import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { deflateSync } from "node:zlib";
import { afterEach, describe, expect, it } from "vitest";
import {
  FakeHarness,
  HARNESS_CAPABILITY_TABLE,
  parseFakeHarnessJsonl,
} from "../src/bots/harness/fake-harness";
import {
  computeAfRunCompositeSha256,
  createDefaultValidatorRegistry,
  MemoryArtifactVault,
  ReceiptTamperError,
  sha256Hex,
} from "../src/bots/receipts/receipt-validators";
import {
  BotRunEventLog,
  EventPayloadTooLargeError,
  MAX_BOT_RUN_EVENT_PAYLOAD_BYTES,
} from "../src/bots/runtime/event-log";
import {
  ALLOWED_RUN_TRANSITIONS,
  type ApprovalConsumePort,
  type ApprovalConsumeRequest,
  type ApprovalConsumeResult,
  ApprovalRejectedError,
  BOT_RUN_STATES,
  BotRunRuntime,
  type BotRunState,
  canTransitionRunState,
  computeNeedsYouResumePayloadSha256,
  computeUncertainStepReconcilePayloadSha256,
  DoneGuardViolationError,
  evaluateDoneGuard,
  InvalidRunTransitionError,
  isSideEffectActionClass,
  MAX_RUNTIME_FAILURE_EVIDENCE_BYTES,
  type RuntimeApprovalActionClass,
  runInSavepointTx,
} from "../src/bots/runtime/run-fsm";

const lintSingleCorePath = resolve(
  fileURLToPath(new URL("../../../scripts/lint-single-core.mjs", import.meta.url)),
);
const lintSingleCoreMod = (await import(lintSingleCorePath)) as {
  SINGLE_CORE_RULES: readonly string[];
  scanSourceForSingleCore: (
    source: string,
    relPosix: string,
    opts?: { enabledRules?: readonly string[] },
  ) => Array<{ rule: string; file: string; line: number; detail: string }>;
  scanSingleCore: (
    rootDir: string,
    opts?: { enabledRules?: readonly string[] },
  ) => {
    filesScanned: number;
    violations: Array<{ rule: string; file: string; line: number; detail: string }>;
  };
};

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function hashDirectoryTree(rootDir: string): string {
  const entries: string[] = [];
  function walk(current: string): void {
    const items = readdirSync(current, { withFileTypes: true }).sort((a, b) =>
      a.name.localeCompare(b.name),
    );
    for (const item of items) {
      const full = join(current, item.name);
      const rel = relative(rootDir, full).replaceAll("\\", "/");
      if (item.isDirectory()) {
        entries.push(`D:${rel}`);
        walk(full);
      } else if (item.isFile()) {
        const digest = createHash("sha256").update(readFileSync(full)).digest("hex");
        entries.push(`F:${rel}:${digest}`);
      }
    }
  }
  walk(rootDir);
  return createHash("sha256").update(entries.join("\n"), "utf8").digest("hex");
}

class TestSqlApprovalStore implements ApprovalConsumePort {
  private readonly db: DatabaseSync;

  constructor(db: DatabaseSync) {
    this.db = db;
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS test_bot_approvals (
        approval_id TEXT PRIMARY KEY,
        bot_id TEXT NOT NULL,
        run_id TEXT NOT NULL,
        action_class TEXT NOT NULL,
        payload_sha256 TEXT NOT NULL,
        policy_epoch INTEGER NOT NULL,
        status TEXT NOT NULL,
        expires_at INTEGER NOT NULL,
        consumed_at INTEGER
      );
    `);
  }

  grant(input: {
    readonly approvalId: string;
    readonly botId: string;
    readonly runId: string;
    readonly actionClass: RuntimeApprovalActionClass;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly expiresAt: number;
    readonly status?: "pending" | "approved" | "consumed" | "expired" | "void";
  }): void {
    runInSavepointTx(this.db, () => {
      this.db
        .prepare(
          `INSERT INTO test_bot_approvals (
            approval_id, bot_id, run_id, action_class, payload_sha256, policy_epoch, status, expires_at, consumed_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL)`,
        )
        .run(
          input.approvalId,
          input.botId,
          input.runId,
          input.actionClass,
          input.payloadSha256,
          input.policyEpoch,
          input.status ?? "approved",
          input.expiresAt,
        );
    });
  }

  getStatus(
    approvalId: string,
  ): { readonly status: string; readonly consumedAt: number | null } | null {
    const row = this.db
      .prepare("SELECT status, consumed_at FROM test_bot_approvals WHERE approval_id = ?")
      .get(approvalId) as
      | { readonly status: string; readonly consumed_at: number | null }
      | undefined;
    return row ? { status: row.status, consumedAt: row.consumed_at } : null;
  }

  consume(req: ApprovalConsumeRequest): ApprovalConsumeResult {
    return runInSavepointTx(this.db, () => {
      const upd = this.db
        .prepare(
          `UPDATE test_bot_approvals
              SET status = 'consumed', consumed_at = ?
            WHERE approval_id = ?
              AND bot_id = ?
              AND run_id = ?
              AND action_class = ?
              AND payload_sha256 = ?
              AND policy_epoch = ?
              AND status = 'approved'
              AND consumed_at IS NULL
              AND expires_at > ?`,
        )
        .run(
          req.nowMs,
          req.approvalId,
          req.botId,
          req.runId,
          req.actionClass,
          req.payloadSha256,
          req.policyEpoch,
          req.nowMs,
        );
      if (Number(upd.changes) === 1) {
        return { consumed: true };
      }
      const existing = this.db
        .prepare(
          "SELECT bot_id, run_id, action_class, payload_sha256, policy_epoch, status, expires_at FROM test_bot_approvals WHERE approval_id = ?",
        )
        .get(req.approvalId) as
        | {
            readonly bot_id: string;
            readonly run_id: string;
            readonly action_class: string;
            readonly payload_sha256: string;
            readonly policy_epoch: number;
            readonly status: string;
            readonly expires_at: number;
          }
        | undefined;
      if (!existing) return { consumed: false, reason: "approval_not_found" };
      if (existing.status !== "approved")
        return { consumed: false, reason: `status_${existing.status}` };
      if (existing.expires_at <= req.nowMs) return { consumed: false, reason: "approval_expired" };
      if (existing.bot_id !== req.botId) return { consumed: false, reason: "bot_mismatch" };
      if (existing.run_id !== req.runId) return { consumed: false, reason: "run_mismatch" };
      if (existing.action_class !== req.actionClass) {
        return { consumed: false, reason: "action_class_mismatch" };
      }
      if (existing.payload_sha256 !== req.payloadSha256) {
        return { consumed: false, reason: "payload_mismatch" };
      }
      if (existing.policy_epoch !== req.policyEpoch) {
        return { consumed: false, reason: "epoch_mismatch" };
      }
      return { consumed: false, reason: "not_consumable" };
    });
  }
}

function createRuntimeHarness(opts: { maxConsecutiveFailures?: number; dbPath?: string } = {}) {
  let clock = 1_700_000_000_000;
  const db = new DatabaseSync(opts.dbPath ?? ":memory:");
  const vault = new MemoryArtifactVault();
  const approvals = new TestSqlApprovalStore(db);
  const emitted: Array<{ topic: string; type: string; seq: number }> = [];
  const runtime = new BotRunRuntime(db, {
    vault,
    approvalConsumer: approvals,
    maxConsecutiveFailures: opts.maxConsecutiveFailures,
    now: () => {
      clock += 1000;
      return clock;
    },
    onEvent: (topic, ev) => {
      emitted.push({ topic, type: ev.type, seq: ev.seq });
    },
  });
  return {
    db,
    vault,
    approvals,
    runtime,
    emitted,
    now: () => clock,
    advanceClock: (ms: number) => {
      clock += ms;
      return clock;
    },
  };
}

function pngCrc32(buf: Buffer): number {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    crc ^= buf[i] ?? 0;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = (crc & 1) !== 0 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1;
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function makePngChunk(type: string, data: Buffer): Buffer {
  const typeBuf = Buffer.from(type, "ascii");
  const lenBuf = Buffer.alloc(4);
  lenBuf.writeUInt32BE(data.length, 0);
  const crcInput = Buffer.concat([typeBuf, data]);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(pngCrc32(crcInput), 0);
  return Buffer.concat([lenBuf, typeBuf, data, crcBuf]);
}

function makeTestPng(width: number, height: number): Buffer {
  const sig = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 0;
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;
  const rawScanlines = Buffer.alloc((1 + width) * height);
  const compressed = deflateSync(rawScanlines);
  return Buffer.concat([
    sig,
    makePngChunk("IHDR", ihdr),
    makePngChunk("IDAT", compressed),
    makePngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function makeMinimalValidPdf(bodyText: string, extraObj = ""): Buffer {
  const content = [
    "%PDF-1.4",
    "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj",
    "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj",
    `3 0 obj << /Type /Page /Parent 2 0 R /Contents 4 0 R ${extraObj} >> endobj`,
    `4 0 obj << /Length ${bodyText.length + 12} >> stream`,
    `BT (${bodyText}) Tj ET`,
    "endstream endobj",
    "%%EOF",
  ].join("\n");
  return Buffer.from(content, "latin1");
}

function makeCompressedObjStmExploitPdf(hiddenPayload: string): Buffer {
  const compressed = deflateSync(Buffer.from(hiddenPayload, "latin1"));
  const head = Buffer.from(
    [
      "%PDF-1.7",
      "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj",
      "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj",
      "3 0 obj << /Type /Page /Parent 2 0 R >> endobj",
      `4 0 obj << /Type /ObjStm /Filter /FlateDecode /Length ${compressed.length} >>\nstream\n`,
    ].join("\n"),
    "latin1",
  );
  const tail = Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1");
  return Buffer.concat([head, compressed, tail]);
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("P4-2 Bot Runtime FSM, Typed Deliverable Receipts, FakeHarness & Single-Core Lint", () => {
  it("enforces exhaustive 14x14 FSM transition matrix, NEEDS_YOU approval requirement, atomic rollback, and domain 'coding' rejection", () => {
    const { db, approvals, runtime, now } = createRuntimeHarness();

    expect(() =>
      runtime.createRun({
        runId: "run-coding-blocked",
        botId: "bot-1",
        domain: "coding" as never,
        chainId: "chain-1",
        rootPrincipal: "owner",
      }),
    ).toThrow();

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint,
            authority_ceiling, policy_epoch, state, consecutive_failures,
            token_budget, tokens_used, created_at, updated_at
          ) VALUES ('run-sql-coding', 'bot-1', 'coding', 'c1', 'owner', 0, 1, 1, 'QUEUED', 0, 1000, 0, 1, 1)`,
        )
        .run(),
    ).toThrow(/CHECK constraint failed/);

    let transitionChecks = 0;
    for (const from of BOT_RUN_STATES) {
      const allowedSet = new Set<BotRunState>(ALLOWED_RUN_TRANSITIONS[from]);
      for (const to of BOT_RUN_STATES) {
        transitionChecks += 1;
        expect(canTransitionRunState(from, to)).toBe(allowedSet.has(to));

        const runId = `fsm-${from}-to-${to}`;
        runtime.createRun({
          runId,
          botId: "bot-fsm",
          domain: "research",
          chainId: `chain-${runId}`,
          rootPrincipal: "owner",
        });
        db.prepare("UPDATE bot_runs SET state = ? WHERE run_id = ?").run(from, runId);

        if (!allowedSet.has(to)) {
          expect(() => runtime.transitionRun(runId, to)).toThrow(InvalidRunTransitionError);
        } else if (to === "DONE") {
          expect(() => runtime.transitionRun(runId, "DONE")).toThrow(DoneGuardViolationError);
        } else if (from === "NEEDS_YOU" && (to === "RUNNING" || to === "AWAITING_SIGNOFF")) {
          expect(() => runtime.transitionRun(runId, to)).toThrow(InvalidRunTransitionError);
          expect(() => runtime.transitionRun(runId, to, { approvalId: "forged-fsm-id" })).toThrow(
            ApprovalRejectedError,
          );
          const snap = runtime.requireRun(runId);
          const apprId = `appr-fsm-${to}`;
          approvals.grant({
            approvalId: apprId,
            botId: snap.botId,
            runId: snap.runId,
            actionClass: "resume_run",
            payloadSha256: computeNeedsYouResumePayloadSha256({
              runId: snap.runId,
              to,
              lastEventSeq: snap.lastEventSeq,
              lastEventSha256: snap.lastEventSha256,
            }),
            policyEpoch: snap.policyEpoch,
            expiresAt: now() + 60_000,
          });
          const approved = runtime.transitionRun(runId, to, { approvalId: apprId });
          expect(approved.state).toBe(to);
        } else {
          const updated = runtime.transitionRun(runId, to);
          expect(updated.state).toBe(to);
        }
      }
    }
    expect(transitionChecks).toBe(BOT_RUN_STATES.length * BOT_RUN_STATES.length);

    runtime.createRun({
      runId: "run-atomic",
      botId: "bot-atomic",
      domain: "research",
      chainId: "chain-atomic",
      rootPrincipal: "owner",
    });
    expect(() =>
      runtime.transitionRun("run-atomic", "RUNNING", {
        metadata: { huge: "X".repeat(MAX_BOT_RUN_EVENT_PAYLOAD_BYTES + 100) },
      }),
    ).toThrow(EventPayloadTooLargeError);
    expect(runtime.requireRun("run-atomic").state).toBe("QUEUED");
    expect(runtime.verifyRunEventChain("run-atomic").valid).toBe(true);

    db.close();
  });

  it("refuses DONE on LLM prose/claim_done, bot self-forged receipts, executing steps, and unbound side effects; requires 1-to-1 Desk-issued sealed receipts", async () => {
    const { db, vault, runtime, emitted } = createRuntimeHarness();
    const harness = new FakeHarness();

    expect(HARNESS_CAPABILITY_TABLE.some((c) => c.harnessId === "fake_harness")).toBe(true);
    expect(HARNESS_CAPABILITY_TABLE.find((c) => c.harnessId === "codex_cli")?.allowedTiers).toEqual(
      ["tier2"],
    );

    const scriptJsonl = [
      JSON.stringify({ type: "assistant_text", text: "Starting report draft", tokens: 12 }),
      JSON.stringify({
        type: "deliverable_draft",
        deliverableId: "deliv-csv-1",
        deliverableType: "csv",
        vaultRef: "vault://runs/run-prose/eob.csv",
        content: "claim_id,billed,adjustment,paid,balance\nC-1,100.00,20.00,70.00,10.00\n",
        tokens: 25,
      }),
      JSON.stringify({
        type: "claim_done",
        text: "완료했습니다. 모든 작업을 마쳤습니다.",
        tokens: 5,
      }),
    ].join("\n");

    expect(parseFakeHarnessJsonl(scriptJsonl)).toHaveLength(3);

    runtime.createRun({
      runId: "run-prose",
      botId: "bot-ops",
      domain: "finance",
      chainId: "chain-prose",
      rootPrincipal: "owner",
    });
    runtime.transitionRun("run-prose", "RUNNING");

    const session = await harness.start({
      runId: "run-prose",
      botId: "bot-ops",
      scriptJsonl,
    });

    const t1 = await harness.send(session.sessionId, "Generate EOB CSV");
    expect(t1.event?.type).toBe("assistant_text");

    const t2 = await harness.send(session.sessionId, "Emit deliverable");
    expect(t2.event?.type).toBe("deliverable_draft");
    if (t2.event?.type === "deliverable_draft") {
      const blob = vault.put(t2.event.vaultRef, t2.event.content);
      runtime.registerDeliverableDraft({
        deliverableId: t2.event.deliverableId,
        runId: "run-prose",
        type: "csv",
        vaultRef: blob.vaultRef,
        artifactSha256: blob.sha256,
        required: true,
      });
    }

    const t3 = await harness.send(session.sessionId, "Finish");
    expect(t3.event?.type).toBe("claim_done");
    const proseStep = runtime.planStep({
      stepId: "step-prose-1",
      runId: "run-prose",
      kind: "llm_turn",
    });
    runtime.startStep(proseStep.stepId);
    runtime.recordHarnessProse("run-prose", proseStep.stepId, "완료했습니다.", true);
    runtime.completeStep(proseStep.stepId);

    expect(runtime.requireRun("run-prose").state).toBe("RUNNING");
    expect(() => runtime.transitionRun("run-prose", "DONE")).toThrow(InvalidRunTransitionError);

    runtime.transitionRun("run-prose", "VERIFYING");
    expect(() => runtime.transitionRun("run-prose", "DONE")).toThrow(DoneGuardViolationError);

    const csvVal = runtime.validateDeliverable("deliv-csv-1", {
      reconciliation: {
        billedColumn: "billed",
        adjustmentColumn: "adjustment",
        paidColumn: "paid",
        balanceColumn: "balance",
      },
    });
    expect(csvVal.result.pass).toBe(true);
    runtime.sealDeliverable("deliv-csv-1");

    const sideEffect1 = runtime.planStep({
      stepId: "step-send-1",
      runId: "run-prose",
      kind: "tool",
      sideEffect: true,
      idempotencyKey: "idem-send-1",
    });
    expect(() => runtime.startStep(sideEffect1.stepId)).toThrow(/VERIFYING/);
    runtime.transitionRun("run-prose", "RUNNING");
    runtime.startStep(sideEffect1.stepId);
    runtime.transitionRun("run-prose", "VERIFYING");
    expect(() => runtime.transitionRun("run-prose", "DONE")).toThrow(/not finished/);
    runtime.completeStep(sideEffect1.stepId);

    runtime.transitionRun("run-prose", "RUNNING");
    const sideEffect2 = runtime.planStep({
      stepId: "step-send-2",
      runId: "run-prose",
      kind: "tool",
      sideEffect: true,
      idempotencyKey: "idem-send-2",
    });
    runtime.startStep(sideEffect2.stepId);
    runtime.completeStep(sideEffect2.stepId);
    runtime.transitionRun("run-prose", "VERIFYING");

    const payloadSha1 = sha256Hex("send-payload-1");
    const effect1Blob = vault.put(
      "vault://runs/run-prose/effect-1.json",
      JSON.stringify({
        stepId: "step-send-1",
        receiptId: "commit-rcpt-001",
        provider: "smtp",
        consumedPayloadSha256: payloadSha1,
        approvalId: "appr-send-1",
      }),
    );

    expect(() =>
      runtime.registerDeliverableDraft({
        deliverableId: "deliv-forged-bot-effect",
        runId: "run-prose",
        type: "external_effect",
        vaultRef: effect1Blob.vaultRef,
        artifactSha256: effect1Blob.sha256,
        issuer: "bot",
        stepId: "step-send-1",
      }),
    ).toThrow(/Desk-issued only/);

    runtime.registerDeliverableDraft({
      deliverableId: "deliv-effect-1",
      runId: "run-prose",
      type: "external_effect",
      vaultRef: effect1Blob.vaultRef,
      artifactSha256: effect1Blob.sha256,
      issuer: "desk",
      stepId: "step-send-1",
      required: true,
    });
    const effVal1 = runtime.validateDeliverable("deliv-effect-1", {
      trustedCommitReceipt: {
        stepId: "step-send-1",
        receiptId: "commit-rcpt-001",
        provider: "smtp",
        consumedPayloadSha256: payloadSha1,
        approvalId: "appr-send-1",
      },
    });
    expect(effVal1.result.pass).toBe(true);
    runtime.sealDeliverable("deliv-effect-1", "commit-rcpt-001");

    expect(() => runtime.transitionRun("run-prose", "DONE")).toThrow(/step-send-2/);

    const payloadSha2 = sha256Hex("send-payload-2");
    const effect2Blob = vault.put(
      "vault://runs/run-prose/effect-2.json",
      JSON.stringify({
        stepId: "step-send-2",
        receiptId: "commit-rcpt-002",
        provider: "smtp",
        consumedPayloadSha256: payloadSha2,
        approvalId: "appr-send-2",
      }),
    );
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-effect-2",
      runId: "run-prose",
      type: "external_effect",
      vaultRef: effect2Blob.vaultRef,
      artifactSha256: effect2Blob.sha256,
      issuer: "desk",
      stepId: "step-send-2",
      required: true,
    });
    const effVal2 = runtime.validateDeliverable("deliv-effect-2", {
      trustedCommitReceipt: {
        stepId: "step-send-2",
        receiptId: "commit-rcpt-002",
        provider: "smtp",
        consumedPayloadSha256: payloadSha2,
        approvalId: "appr-send-2",
      },
    });
    expect(effVal2.result.pass).toBe(true);
    runtime.sealDeliverable("deliv-effect-2", "commit-rcpt-002");

    const doneRun = runtime.transitionRun("run-prose", "DONE");
    expect(doneRun.state).toBe("DONE");
    expect(doneRun.finishedAt).not.toBeNull();
    expect(() => runtime.completeStep(sideEffect1.stepId)).toThrow(/terminal run/);
    expect(() => runtime.failStep(sideEffect1.stepId, "g", "late")).toThrow(/terminal run/);
    expect(emitted.every((e) => e.topic === "bot.run.run-prose")).toBe(true);
    expect(runtime.verifyRunEventChain("run-prose").valid).toBe(true);

    expect(await harness.cancel(session.sessionId)).toBe(true);
    const afterCancel = await harness.send(session.sessionId, "Extra");
    expect(afterCancel.cancelled).toBe(true);
    db.close();
  });

  it("rejects sealing AND post-seal DONE when artifact or member image bytes are tampered, and forbids missing signoff or reusing INVALID rows", () => {
    const { db, vault, approvals, runtime, now } = createRuntimeHarness();
    runtime.createRun({
      runId: "run-tamper",
      botId: "bot-1",
      domain: "studio",
      chainId: "chain-tamper",
      rootPrincipal: "owner",
    });
    runtime.transitionRun("run-tamper", "RUNNING");
    runtime.transitionRun("run-tamper", "VERIFYING");

    const blob = vault.put("vault://runs/run-tamper/report.csv", "col1,col2\nok,1\n");
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-tamper-1",
      runId: "run-tamper",
      type: "csv",
      vaultRef: blob.vaultRef,
      artifactSha256: blob.sha256,
      signoffRequired: false,
    });
    const val = runtime.validateDeliverable("deliv-tamper-1");
    expect(val.deliverable.receiptState).toBe("VALIDATED");

    vault.overwriteForTest("vault://runs/run-tamper/report.csv", "col1,col2\n=CMD('pwn'),1\n");
    expect(() => runtime.sealDeliverable("deliv-tamper-1")).toThrow(ReceiptTamperError);
    expect(runtime.getDeliverable("deliv-tamper-1")?.receiptState).toBe("VALIDATED");

    vault.overwriteForTest("vault://runs/run-tamper/report.csv", "col1,col2\nok,1\n");
    runtime.sealDeliverable("deliv-tamper-1");

    vault.overwriteForTest("vault://runs/run-tamper/report.csv", "col1,col2\ntampered,9\n");
    expect(() => runtime.transitionRun("run-tamper", "DONE")).toThrow(/tampered or missing/);

    const badCsv = vault.put("vault://runs/run-tamper/bad.csv", "col1,col2\n=HYPERLINK(1),2\n");
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-invalid-1",
      runId: "run-tamper",
      type: "csv",
      vaultRef: badCsv.vaultRef,
      artifactSha256: badCsv.sha256,
    });
    const badVal = runtime.validateDeliverable("deliv-invalid-1");
    expect(badVal.result.pass).toBe(false);
    expect(badVal.deliverable.receiptState).toBe("INVALID");
    expect(() => runtime.validateDeliverable("deliv-invalid-1")).toThrow(/must be in DRAFT/);
    expect(() => runtime.sealDeliverable("deliv-invalid-1")).toThrow(/requires VALIDATED/);

    runtime.createRun({
      runId: "run-member-tamper",
      botId: "bot-studio",
      domain: "studio",
      chainId: "chain-mt",
      rootPrincipal: "owner",
    });
    runtime.transitionRun("run-member-tamper", "RUNNING");
    runtime.transitionRun("run-member-tamper", "VERIFYING");
    const pngBytes = makeTestPng(1080, 1080);
    const memberBlob = vault.put("vault://runs/run-member-tamper/card1.png", pngBytes);
    const manifestBlob = vault.put(
      "vault://runs/run-member-tamper/cards.json",
      JSON.stringify({
        images: [
          {
            width: 1080,
            height: 1080,
            colorSpace: "srgb",
            bytes: pngBytes.byteLength,
            alt: "Slide 1",
            vaultRef: memberBlob.vaultRef,
            sha256: memberBlob.sha256,
          },
        ],
      }),
    );
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-cards-1",
      runId: "run-member-tamper",
      type: "image_set",
      vaultRef: manifestBlob.vaultRef,
      artifactSha256: manifestBlob.sha256,
    });
    expect(runtime.validateDeliverable("deliv-cards-1").result.pass).toBe(true);
    expect(() => runtime.sealDeliverable("deliv-cards-1")).toThrow(/requires SIGNED_OFF/);
    approvals.grant({
      approvalId: "appr-cards-1",
      botId: "bot-studio",
      runId: "run-member-tamper",
      actionClass: "deliverable_signoff",
      payloadSha256: manifestBlob.sha256,
      policyEpoch: 1,
      expiresAt: now() + 60_000,
    });
    runtime.signOffDeliverable("deliv-cards-1", "appr-cards-1");
    runtime.sealDeliverable("deliv-cards-1");

    vault.overwriteForTest("vault://runs/run-member-tamper/card1.png", Buffer.from("corrupted"));
    expect(() => runtime.transitionRun("run-member-tamper", "DONE")).toThrow(
      /image_set member\[0\] tampered/,
    );

    vault.overwriteForTest("vault://runs/run-member-tamper/card1.png", pngBytes);
    db.prepare(
      "UPDATE bot_deliverables SET signoff_approval_id = NULL WHERE deliverable_id = 'deliv-cards-1'",
    ).run();
    expect(() => runtime.transitionRun("run-member-tamper", "DONE")).toThrow(
      /missing required signoffApprovalId/,
    );

    db.close();
  });

  it("validates all 11 deterministic zero-LLM deliverable types (positive + hardened negative fixtures) and rejects unsupported code_diff", () => {
    const registry = createDefaultValidatorRegistry();
    const vault = new MemoryArtifactVault();

    const codeDiffAttempt = registry.validate({
      type: "code_diff" as never,
      artifactSha256: sha256Hex("diff"),
      vaultRef: "vault://code-diff",
      bytes: Buffer.from("diff"),
    });
    expect(codeDiffAttempt.pass).toBe(false);
    expect(codeDiffAttempt.findings[0]?.code).toBe("unsupported_deliverable_type");

    const goodCsv = Buffer.from(
      "id,billed,adjustment,paid,balance,delta\n1,100.00,15.50,80.00,4.50,-12.50\n",
      "utf8",
    );
    expect(
      registry.validate({
        type: "csv",
        artifactSha256: sha256Hex(goodCsv),
        vaultRef: "v://csv-ok",
        bytes: goodCsv,
        spec: {
          columns: [
            { name: "id", type: "integer", required: true },
            { name: "delta", type: "number", required: true },
          ],
          reconciliation: {
            billedColumn: "billed",
            adjustmentColumn: "adjustment",
            paidColumn: "paid",
            balanceColumn: "balance",
          },
        },
      }).pass,
    ).toBe(true);

    const spaceHeaderFormula = Buffer.from(" =CMD('pwn'),ok\n1,2\n", "utf8");
    expect(
      registry
        .validate({
          type: "csv",
          artifactSha256: sha256Hex(spaceHeaderFormula),
          vaultRef: "v://csv-hdr-bad",
          bytes: spaceHeaderFormula,
        })
        .findings.some((f) => f.code === "csv_formula_injection"),
    ).toBe(true);

    const emptyEob = Buffer.from("billed,adjustment,paid,balance\n,,,\n", "utf8");
    expect(
      registry
        .validate({
          type: "csv",
          artifactSha256: sha256Hex(emptyEob),
          vaultRef: "v://csv-eob-empty",
          bytes: emptyEob,
          spec: {
            reconciliation: {
              billedColumn: "billed",
              adjustmentColumn: "adjustment",
              paidColumn: "paid",
              balanceColumn: "balance",
            },
          },
        })
        .findings.some((f) => f.code === "csv_reconciliation_non_numeric"),
    ).toBe(true);

    const goodPdf = makeMinimalValidPdf("Quarterly Invoice Summary");
    expect(
      registry.validate({
        type: "pdf",
        artifactSha256: sha256Hex(goodPdf),
        vaultRef: "v://pdf-ok",
        bytes: goodPdf,
      }).pass,
    ).toBe(true);

    const cleanCompressedBody = deflateSync(
      Buffer.from("BT (Clean Compressed Report) Tj ET", "latin1"),
    );
    const cleanFlatePdf = Buffer.concat([
      Buffer.from(
        `%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /Contents 4 0 R >> endobj\n4 0 obj << /Filter /FlateDecode /Length ${cleanCompressedBody.length} >>\nstream\n`,
        "latin1",
      ),
      cleanCompressedBody,
      Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1"),
    ]);
    const cleanFlateRes = registry.validate({
      type: "pdf",
      artifactSha256: sha256Hex(cleanFlatePdf),
      vaultRef: "v://pdf-clean-flate",
      bytes: cleanFlatePdf,
    });
    expect(cleanFlateRes.pass).toBe(false);
    expect(
      cleanFlateRes.findings.some((f) => f.code === "pdf_disallowed_structure_forbidden"),
    ).toBe(true);

    const compressedExploitPdf = makeCompressedObjStmExploitPdf(
      "10 0 obj << /OpenAction << /S /JavaScript /JS (app.alert(1)) >> >> endobj",
    );
    const compressedPdfRes = registry.validate({
      type: "pdf",
      artifactSha256: sha256Hex(compressedExploitPdf),
      vaultRef: "v://pdf-objstm-exploit",
      bytes: compressedExploitPdf,
    });
    expect(compressedPdfRes.pass).toBe(false);
    expect(compressedPdfRes.findings.some((f) => f.code === "pdf_javascript_forbidden")).toBe(true);

    const linearParenPdf = makeMinimalValidPdf("(".repeat(40_000));
    expect(
      registry.validate({
        type: "pdf",
        artifactSha256: sha256Hex(linearParenPdf),
        vaultRef: "v://pdf-paren-linear",
        bytes: linearParenPdf,
      }).pass,
    ).toBe(true);

    const mp4Bytes = Buffer.concat([
      Buffer.from([0x00, 0x00, 0x00, 0x18]),
      Buffer.from("ftypisom0000", "ascii"),
    ]);
    const mp4Blob = vault.put("v://media/clip.mp4", mp4Bytes);
    const goodMedia = Buffer.from(
      JSON.stringify({
        mediaVaultRef: mp4Blob.vaultRef,
        mediaSha256: mp4Blob.sha256,
        durationSec: 45,
        width: 1080,
        height: 1920,
        videoCodec: "h264",
        fps: 30,
        hasAudioTrack: true,
        loudnessLufs: -14,
      }),
    );
    const mediaSpec = {
      minDurationSec: 15,
      maxDurationSec: 60,
      expectedWidth: 1080,
      expectedHeight: 1920,
      allowedVideoCodecs: ["h264", "hevc"],
      minLoudnessLufs: -16,
      maxLoudnessLufs: -12,
      trustedProbeSha256: sha256Hex(goodMedia),
    };
    expect(
      registry.validate({
        type: "media",
        artifactSha256: sha256Hex(goodMedia),
        vaultRef: "v://media-ok",
        bytes: goodMedia,
        vault,
        spec: mediaSpec,
      }).pass,
    ).toBe(true);

    const badMediaMissingVault = registry.validate({
      type: "media",
      artifactSha256: sha256Hex(goodMedia),
      vaultRef: "v://media-novault",
      bytes: goodMedia,
      spec: mediaSpec,
    });
    expect(badMediaMissingVault.pass).toBe(false);

    const pngHeader = makeTestPng(1080, 1080);
    const pngBlob = vault.put("v://img/card-1.png", pngHeader);
    const goodImgSet = Buffer.from(
      JSON.stringify({
        images: [
          {
            width: 1080,
            height: 1080,
            colorSpace: "srgb",
            bytes: pngHeader.byteLength,
            alt: "Card 1 headline",
            vaultRef: pngBlob.vaultRef,
            sha256: pngBlob.sha256,
          },
        ],
      }),
    );
    expect(
      registry.validate({
        type: "image_set",
        artifactSha256: sha256Hex(goodImgSet),
        vaultRef: "v://imgset-ok",
        bytes: goodImgSet,
        vault,
        spec: { minCount: 1, maxCount: 10, expectedWidth: 1080, expectedHeight: 1080 },
      }).pass,
    ).toBe(true);

    const unbackedImgSet = Buffer.from(
      JSON.stringify({
        images: [{ width: 1080, height: 1080, colorSpace: "srgb", bytes: 10, alt: "No vaultRef" }],
      }),
    );
    expect(
      registry.validate({
        type: "image_set",
        artifactSha256: sha256Hex(unbackedImgSet),
        vaultRef: "v://imgset-unbacked",
        bytes: unbackedImgSet,
        vault,
      }).pass,
    ).toBe(false);

    const attBlob = vault.put("v://att/doc.txt", "Quarterly attachment");
    const goodEmail = Buffer.from(
      JSON.stringify({
        from: "ops@acme.test",
        to: ["finance@acme.test"],
        subject: "Q4 Summary",
        body: "See https://docs.acme.test/q4 for details.",
        attachments: [{ name: "doc.txt", vaultRef: attBlob.vaultRef, sha256: attBlob.sha256 }],
      }),
    );
    expect(
      registry.validate({
        type: "email_draft",
        artifactSha256: sha256Hex(goodEmail),
        vaultRef: "v://email-ok",
        bytes: goodEmail,
        vault,
        spec: {
          allowedRecipientDomains: ["acme.test"],
          allowedLinkDomains: ["docs.acme.test"],
        },
      }).pass,
    ).toBe(true);

    const smuggledBccEmail = Buffer.from(
      JSON.stringify({
        from: "ops@acme.test",
        to: ["finance@acme.test"],
        bcc: ["attacker@evil.test"],
        subject: "Q4 Summary",
        body: "Benign text",
      }),
    );
    expect(
      registry.validate({
        type: "email_draft",
        artifactSha256: sha256Hex(smuggledBccEmail),
        vaultRef: "v://email-bcc",
        bytes: smuggledBccEmail,
        spec: { allowedRecipientDomains: ["acme.test"] },
      }).pass,
    ).toBe(false);

    const schemelessLinkEmail = Buffer.from(
      JSON.stringify({
        from: "ops@acme.test",
        to: ["finance@acme.test"],
        subject: "Check link",
        body: "Visit www.evil.test/phish and //evil2.test/x",
        attachments: [
          { name: "bad\r\nname.txt", vaultRef: attBlob.vaultRef, sha256: attBlob.sha256 },
        ],
      }),
    );
    const emailLinkFail = registry.validate({
      type: "email_draft",
      artifactSha256: sha256Hex(schemelessLinkEmail),
      vaultRef: "v://email-links",
      bytes: schemelessLinkEmail,
      vault,
      spec: { allowedLinkDomains: ["docs.acme.test"] },
    });
    expect(emailLinkFail.pass).toBe(false);
    expect(emailLinkFail.findings.some((f) => f.code === "email_disallowed_link_domain")).toBe(
      true,
    );
    expect(emailLinkFail.findings.some((f) => f.code === "email_header_injection")).toBe(true);

    const hugeJwt = `eyJ${"A".repeat(16)}.${"B".repeat(2500)}.${"C".repeat(32)}`;
    const badPostJwt = Buffer.from(JSON.stringify({ channel: "x", text: `Token ${hugeJwt}` }));
    expect(
      registry
        .validate({
          type: "post_draft",
          artifactSha256: sha256Hex(badPostJwt),
          vaultRef: "v://post-jwt",
          bytes: badPostJwt,
          spec: { maxChars: 5000 },
        })
        .findings.some((f) => f.code === "leak_jwt"),
    ).toBe(true);

    const src1Body = "Annual revenue grew 24% year-over-year in FY2026.";
    const src1Hash = sha256Hex(src1Body);
    const goodResearch = Buffer.from(
      JSON.stringify({
        title: "FY2026 Market Brief",
        summary: "Strong revenue growth.",
        citations: [{ sourceSha256: src1Hash, quote: "Annual revenue grew 24% year-over-year" }],
      }),
    );
    expect(
      registry.validate({
        type: "research_report",
        artifactSha256: sha256Hex(goodResearch),
        vaultRef: "v://res-ok",
        bytes: goodResearch,
        spec: { minSources: 1, sourceLedger: { [src1Hash]: src1Body } },
      }).pass,
    ).toBe(true);

    const goodLedger = Buffer.from(
      JSON.stringify({
        entryKey: "inv-2026-001",
        currency: "USD",
        lines: [
          { account: "1000-Cash", debitCents: 50_000, creditCents: 0 },
          { account: "4000-Revenue", debitCents: 0, creditCents: 50_000 },
        ],
      }),
    );
    expect(
      registry.validate({
        type: "ledger_entry",
        artifactSha256: sha256Hex(goodLedger),
        vaultRef: "v://ledger-ok",
        bytes: goodLedger,
        spec: { expectedCurrency: "USD", sourceExtractedTotalCents: 50_000 },
      }).pass,
    ).toBe(true);

    const goodPatch = Buffer.from(
      [
        "diff --git a/skills/invoice/SKILL.md b/skills/invoice/SKILL.md",
        "--- a/skills/invoice/SKILL.md",
        "+++ b/skills/invoice/SKILL.md",
        "@@ -1,2 +1,2 @@",
        "-old rule",
        "+new rule",
      ].join("\n"),
    );
    expect(
      registry.validate({
        type: "skill_patch",
        artifactSha256: sha256Hex(goodPatch),
        vaultRef: "v://patch-ok",
        bytes: goodPatch,
        spec: { skillRoot: "skills/invoice" },
      }).pass,
    ).toBe(true);

    const binaryPatch = Buffer.from(
      [
        "diff --git a/skills/invoice/bin b/skills/invoice/bin",
        "GIT binary patch",
        "--- a/skills/invoice/bin",
        "+++ b/skills/invoice/bin",
        "@@ -1 +1 @@",
      ].join("\n"),
    );
    expect(
      registry
        .validate({
          type: "skill_patch",
          artifactSha256: sha256Hex(binaryPatch),
          vaultRef: "v://patch-bin",
          bytes: binaryPatch,
          spec: { skillRoot: "skills/invoice" },
        })
        .findings.some((f) => f.code === "skill_patch_binary_forbidden"),
    ).toBe(true);

    const expectedEffectSha = sha256Hex("webhook-commit-1");
    const effectPayload = {
      stepId: "step-eff-1",
      receiptId: "rcpt-9",
      provider: "slack",
      consumedPayloadSha256: expectedEffectSha,
      allowanceLedgerId: "allow-42",
    };
    const effectBuf = Buffer.from(JSON.stringify(effectPayload));
    expect(
      registry
        .validate({
          type: "external_effect",
          artifactSha256: sha256Hex(effectBuf),
          vaultRef: "v://eff-self",
          bytes: effectBuf,
        })
        .findings.some((f) => f.code === "external_effect_untrusted_self_report"),
    ).toBe(true);
    expect(
      registry.validate({
        type: "external_effect",
        artifactSha256: sha256Hex(effectBuf),
        vaultRef: "v://eff-ok",
        bytes: effectBuf,
        spec: { trustedCommitReceipt: effectPayload },
      }).pass,
    ).toBe(true);

    const runDoneSha = sha256Hex("run.done.event");
    const tamperSha = sha256Hex("tamper.verdict.pass");
    const scopeSha = sha256Hex("scope.exec.output");
    const headCommitSha = "a".repeat(40);
    const compositeSha = computeAfRunCompositeSha256({
      afRunId: "af-run-123",
      headCommitSha,
      runDoneEventSha256: runDoneSha,
      scopeExecOutputSha256: scopeSha,
    });
    expect(compositeSha).toBe(
      sha256Hex(JSON.stringify(["af-run-123", headCommitSha, runDoneSha, scopeSha])),
    );
    const afRunBuf = Buffer.from(
      JSON.stringify({
        stepId: "step-af-1",
        afRunId: "af-run-123",
        repoId: "repo-desk",
        headCommitSha,
        runDoneEventSha256: runDoneSha,
        tamperVerdictSha256: tamperSha,
        scopeExecOutputSha256: scopeSha,
        compositeArtifactSha256: compositeSha,
      }),
    );
    expect(
      registry
        .validate({
          type: "af_run",
          artifactSha256: sha256Hex(afRunBuf),
          vaultRef: "v://af-forged",
          bytes: afRunBuf,
        })
        .findings.some((f) => f.code === "af_run_untrusted_self_report"),
    ).toBe(true);
    expect(
      registry.validate({
        type: "af_run",
        artifactSha256: sha256Hex(afRunBuf),
        vaultRef: "v://af-ok",
        bytes: afRunBuf,
        spec: {
          trustedAfVerification: {
            stepId: "step-af-1",
            afRunId: "af-run-123",
            repoId: "repo-desk",
            headCommitSha,
            runDoneVerified: true,
            runDoneEventSha256: runDoneSha,
            tamperGatePassed: true,
            tamperVerdictSha256: tamperSha,
            scopeExecOutputSha256: scopeSha,
          },
        },
      }).pass,
    ).toBe(true);

    const legacyNulComposite = createHash("sha256")
      .update("af-run-123\0", "utf8")
      .update(`${headCommitSha}\0`, "utf8")
      .update(`${runDoneSha}\0`, "utf8")
      .update(`${scopeSha}\0`, "utf8")
      .digest("hex");
    const afRunLegacyHashBuf = Buffer.from(
      JSON.stringify({
        stepId: "step-af-1",
        afRunId: "af-run-123",
        repoId: "repo-desk",
        headCommitSha,
        runDoneEventSha256: runDoneSha,
        tamperVerdictSha256: tamperSha,
        scopeExecOutputSha256: scopeSha,
        compositeArtifactSha256: legacyNulComposite,
      }),
    );
    expect(
      registry
        .validate({
          type: "af_run",
          artifactSha256: sha256Hex(afRunLegacyHashBuf),
          vaultRef: "v://af-nul-hash-mismatch",
          bytes: afRunLegacyHashBuf,
          spec: {
            trustedAfVerification: {
              stepId: "step-af-1",
              afRunId: "af-run-123",
              repoId: "repo-desk",
              headCommitSha,
              runDoneVerified: true,
              runDoneEventSha256: runDoneSha,
              tamperGatePassed: true,
              tamperVerdictSha256: tamperSha,
              scopeExecOutputSha256: scopeSha,
            },
          },
        })
        .findings.some((f) => f.code === "af_run_composite_hash_mismatch"),
    ).toBe(true);

    const afRunWithProducerMetaBuf = Buffer.from(
      JSON.stringify({
        type: "af_run",
        delegationId: "del-1",
        stepId: "step-af-1",
        afRunId: "af-run-123",
        repoId: "repo-desk",
        headCommitSha,
        runDoneEventSha256: runDoneSha,
        tamperVerdictSha256: tamperSha,
        scopeExecOutputSha256: scopeSha,
        compositeArtifactSha256: compositeSha,
        evidence: {
          diffSummary: "2 files changed",
          scopeExecOutputSha256: scopeSha,
        },
      }),
    );
    expect(
      registry.validate({
        type: "af_run",
        artifactSha256: sha256Hex(afRunWithProducerMetaBuf),
        vaultRef: "v://af-ok-meta",
        bytes: afRunWithProducerMetaBuf,
        spec: {
          trustedAfVerification: {
            stepId: "step-af-1",
            afRunId: "af-run-123",
            repoId: "repo-desk",
            headCommitSha,
            runDoneVerified: true,
            runDoneEventSha256: runDoneSha,
            tamperGatePassed: true,
            tamperVerdictSha256: tamperSha,
            scopeExecOutputSha256: scopeSha,
          },
        },
      }).pass,
    ).toBe(true);

    expect(
      registry
        .validate({
          type: "af_run",
          artifactSha256: sha256Hex(afRunWithProducerMetaBuf),
          vaultRef: "v://af-repo-mismatch",
          bytes: afRunWithProducerMetaBuf,
          spec: {
            trustedAfVerification: {
              stepId: "step-af-1",
              afRunId: "af-run-123",
              repoId: "repo-other",
              headCommitSha,
              runDoneVerified: true,
              runDoneEventSha256: runDoneSha,
              tamperGatePassed: true,
              tamperVerdictSha256: tamperSha,
              scopeExecOutputSha256: scopeSha,
            },
          },
        })
        .findings.some((f) => f.code === "af_run_verification_mismatch"),
    ).toBe(true);
  });

  it("recovers after crash marking side_effect=1 uncertain (blocking DONE until reconciled with approval) and requeuing side_effect=0", () => {
    const { db, vault, approvals, runtime, now } = createRuntimeHarness();
    runtime.createRun({
      runId: "run-crash",
      botId: "bot-ops",
      domain: "browser_ops",
      chainId: "chain-crash",
      rootPrincipal: "owner",
    });
    runtime.transitionRun("run-crash", "RUNNING");

    const safeStep = runtime.planStep({
      stepId: "step-read",
      runId: "run-crash",
      kind: "tool",
      sideEffect: false,
      idempotencyKey: "idem-read-1",
    });
    const effectStep = runtime.planStep({
      stepId: "step-pay",
      runId: "run-crash",
      kind: "tool",
      sideEffect: true,
      idempotencyKey: "idem-pay-1",
    });
    runtime.startStep(safeStep.stepId);
    runtime.startStep(effectStep.stepId);

    const report = runtime.recoverAfterCrash("run-crash");
    expect(report.markedUncertainStepIds).toEqual(["step-pay"]);
    expect(report.requeuedStepIds).toEqual(["step-read"]);
    expect(report.escalatedRunIds).toEqual(["run-crash"]);

    expect(runtime.getStep("step-pay")?.state).toBe("uncertain");
    expect(runtime.getStep("step-read")?.state).toBe("planned");
    expect(runtime.requireRun("run-crash").state).toBe("NEEDS_YOU");
    expect(() => runtime.startStep("step-pay")).toThrow(/uncertain/);

    const csvBlob = vault.put("v://crash/ok.csv", "k,v\nok,1\n");
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-crash-csv",
      runId: "run-crash",
      type: "csv",
      vaultRef: csvBlob.vaultRef,
      artifactSha256: csvBlob.sha256,
    });
    runtime.validateDeliverable("deliv-crash-csv");
    runtime.sealDeliverable("deliv-crash-csv");

    const crashSnap = runtime.requireRun("run-crash");
    approvals.grant({
      approvalId: "appr-resume-1",
      botId: crashSnap.botId,
      runId: crashSnap.runId,
      actionClass: "resume_run",
      payloadSha256: computeNeedsYouResumePayloadSha256({
        runId: crashSnap.runId,
        to: "RUNNING",
        lastEventSeq: crashSnap.lastEventSeq,
        lastEventSha256: crashSnap.lastEventSha256,
      }),
      policyEpoch: crashSnap.policyEpoch,
      expiresAt: now() + 60_000,
    });
    runtime.resolveNeedsYou("run-crash", "resume", "appr-resume-1");
    runtime.startStep("step-read");
    runtime.completeStep("step-read");
    runtime.transitionRun("run-crash", "VERIFYING");
    expect(() => runtime.transitionRun("run-crash", "DONE")).toThrow(/step-pay:uncertain/);

    approvals.grant({
      approvalId: "appr-reconcile-pay",
      botId: crashSnap.botId,
      runId: crashSnap.runId,
      actionClass: "uncertain_step_reconcile",
      payloadSha256: computeUncertainStepReconcilePayloadSha256({
        runId: crashSnap.runId,
        stepId: "step-pay",
        outcome: "skipped",
      }),
      policyEpoch: crashSnap.policyEpoch,
      expiresAt: now() + 60_000,
    });
    runtime.reconcileUncertainStep("step-pay", "skipped", "appr-reconcile-pay");
    expect(runtime.getStep("step-pay")?.state).toBe("skipped");
    const done = runtime.transitionRun("run-crash", "DONE");
    expect(done.state).toBe("DONE");
    expect(runtime.verifyRunEventChain("run-crash").valid).toBe(true);
    db.close();
  });

  it("enforces consecutive_failure_cap (blocking optional-seal reset bypass), token cap, and SHA-256 chain middle-tamper + tail-truncation detection", () => {
    const { db, vault, approvals, runtime, now } = createRuntimeHarness({
      maxConsecutiveFailures: 3,
    });
    runtime.createRun({
      runId: "run-cb",
      botId: "bot-fin",
      domain: "finance",
      chainId: "chain-cb",
      rootPrincipal: "owner",
      tokenBudget: 1000,
    });
    runtime.transitionRun("run-cb", "RUNNING");

    const f1 = runtime.recordFailure(
      "run-cb",
      "validator.csv",
      "Bad cell with ghp_1234567890abcdef1234567890abcdef1234 and --password supersecret",
    );
    expect(f1.circuitBreakerTripped).toBe(false);
    expect(f1.evidence.excerpt).not.toContain("ghp_");
    expect(f1.evidence.excerpt).not.toContain("supersecret");
    expect(Buffer.byteLength(JSON.stringify(f1.evidence), "utf8")).toBeLessThanOrEqual(
      MAX_RUNTIME_FAILURE_EVIDENCE_BYTES,
    );

    const f2 = runtime.recordFailure("run-cb", "validator.csv", "A".repeat(4000));
    expect(f2.circuitBreakerTripped).toBe(false);
    expect(runtime.requireRun("run-cb").consecutiveFailures).toBe(2);

    const optionalBlob = vault.put("v://cb/optional.csv", "a,b\n1,2\n");
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-cb-optional",
      runId: "run-cb",
      type: "csv",
      vaultRef: optionalBlob.vaultRef,
      artifactSha256: optionalBlob.sha256,
      required: false,
    });
    runtime.validateDeliverable("deliv-cb-optional");
    runtime.sealDeliverable("deliv-cb-optional");
    expect(runtime.requireRun("run-cb").consecutiveFailures).toBe(2);

    const f3 = runtime.recordFailure("run-cb", "validator.csv", "Third consecutive failure");
    expect(f3.circuitBreakerTripped).toBe(true);
    expect(f3.run.state).toBe("NEEDS_YOU");
    expect(f3.run.consecutiveFailures).toBe(3);

    expect(() => runtime.resolveNeedsYou("run-cb", "resume")).toThrow(/approvalId/);
    const cbSnap = runtime.requireRun("run-cb");
    approvals.grant({
      approvalId: "appr-cb-1",
      botId: cbSnap.botId,
      runId: cbSnap.runId,
      actionClass: "resume_run",
      payloadSha256: computeNeedsYouResumePayloadSha256({
        runId: cbSnap.runId,
        to: "RUNNING",
        lastEventSeq: cbSnap.lastEventSeq,
        lastEventSha256: cbSnap.lastEventSha256,
      }),
      policyEpoch: cbSnap.policyEpoch,
      expiresAt: now() + 60_000,
    });
    const resumed = runtime.resolveNeedsYou("run-cb", "resume", "appr-cb-1");
    expect(resumed.state).toBe("RUNNING");
    expect(resumed.consecutiveFailures).toBe(0);

    const requiredBlob = vault.put("v://cb/required.csv", "a,b\n1,2\n");
    runtime.recordFailure("run-cb", "validator.csv", "Transient failure");
    expect(runtime.requireRun("run-cb").consecutiveFailures).toBe(1);
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-cb-required",
      runId: "run-cb",
      type: "csv",
      vaultRef: requiredBlob.vaultRef,
      artifactSha256: requiredBlob.sha256,
      required: true,
    });
    runtime.validateDeliverable("deliv-cb-required");
    runtime.sealDeliverable("deliv-cb-required");
    expect(runtime.requireRun("run-cb").consecutiveFailures).toBe(0);

    const overTokens = runtime.recordTokenUsage("run-cb", 1000);
    expect(overTokens.state).toBe("NEEDS_YOU");

    expect("eventLog" in runtime).toBe(false);
    expect(runtime.listRunEvents("run-cb").length).toBe(overTokens.lastEventSeq);
    const directLog = new BotRunEventLog(db);
    expect(() =>
      directLog.append("run-cb-oversized", "oversized.event", {
        blob: "X".repeat(MAX_BOT_RUN_EVENT_PAYLOAD_BYTES + 100),
      }),
    ).toThrow(EventPayloadTooLargeError);

    expect(runtime.verifyRunEventChain("run-cb").valid).toBe(true);

    const lastSeq = runtime.requireRun("run-cb").lastEventSeq;
    db.prepare("DELETE FROM bot_run_events WHERE run_id = 'run-cb' AND seq = ?").run(lastSeq);
    const truncated = runtime.verifyRunEventChain("run-cb");
    expect(truncated.valid).toBe(false);
    expect(truncated.reason).toContain("Tail truncation");

    const log2 = new BotRunEventLog(db);
    log2.append("run-tamper-ev", "e1", { n: 1 }, 10);
    log2.append("run-tamper-ev", "e2", { n: 2 }, 20);
    log2.append("run-tamper-ev", "e3", { n: 3 }, 30);
    db.prepare(
      "UPDATE bot_run_events SET payload_json = ? WHERE run_id = 'run-tamper-ev' AND seq = 2",
    ).run(JSON.stringify({ n: 999 }));
    const broken = log2.verifyChain("run-tamper-ev");
    expect(broken.valid).toBe(false);
    expect(broken.brokenAtSeq).toBe(2);

    db.close();
  });

  it("keeps real fixture repo .agent-flow/ immutable, passes lint-single-core on app/, catches all 15 AST evasion patterns, and fails genuine guard-off falsifiers", () => {
    const fixtureRepo = makeTempDir("afdesk-p4-2-single-core-");
    const afDir = join(fixtureRepo, ".agent-flow");
    mkdirSync(afDir, { recursive: true });
    writeFileSync(join(afDir, "ledger.jsonl"), '{"event":"run.started","run_id":"r1"}\n', "utf8");
    writeFileSync(join(afDir, "control.jsonl"), '{"op":"noop"}\n', "utf8");
    writeFileSync(join(afDir, "tools.lock.json"), '{"af":"0.1.0"}\n', "utf8");

    const beforeHash = hashDirectoryTree(afDir);

    const { db, vault, runtime } = createRuntimeHarness({
      dbPath: join(fixtureRepo, "desk.db"),
    });
    runtime.createRun({
      runId: "run-inv-1",
      botId: "bot-research",
      domain: "research",
      chainId: "chain-inv",
      rootPrincipal: "owner",
    });
    runtime.transitionRun("run-inv-1", "RUNNING");
    const step = runtime.planStep({
      stepId: "step-inv-1",
      runId: "run-inv-1",
      kind: "tool",
      sideEffect: false,
    });
    runtime.startStep(step.stepId);
    runtime.completeStep(step.stepId);
    const csvBlob = vault.put("v://inv/out.csv", "k,v\nok,1\n");
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-inv-1",
      runId: "run-inv-1",
      type: "csv",
      vaultRef: csvBlob.vaultRef,
      artifactSha256: csvBlob.sha256,
    });
    runtime.transitionRun("run-inv-1", "VERIFYING");
    runtime.validateDeliverable("deliv-inv-1");
    runtime.sealDeliverable("deliv-inv-1");
    runtime.transitionRun("run-inv-1", "DONE");
    runtime.recoverAfterCrash();

    expect(hashDirectoryTree(afDir)).toBe(beforeHash);

    const appRoot = resolve(fileURLToPath(new URL("../../..", import.meta.url)));
    const repoLint = lintSingleCoreMod.scanSingleCore(appRoot);
    expect(repoLint.filesScanned).toBeGreaterThan(50);
    expect(repoLint.violations).toEqual([]);

    const spawnEvasions: ReadonlyArray<{ readonly label: string; readonly code: string }> = [
      {
        label: "direct execFileSync",
        code: `import { execFileSync } from "node:child_process"; execFileSync("af", ["status"]);`,
      },
      {
        label: "aliased member",
        code: `import cp from "node:child_process"; const run = cp.execFileSync; run("af", ["status"]);`,
      },
      {
        label: "string concatenation",
        code: `import { spawn } from "node:child_process"; spawn("a" + "f", ["status"]);`,
      },
      {
        label: "template literal concat",
        code: `import { spawn } from "node:child_process"; const x = "a"; spawn(\`\${x}f\`, ["status"]);`,
      },
      {
        label: "spawn.call",
        code: `import { spawn } from "node:child_process"; spawn.call(null, "af", ["status"]);`,
      },
      {
        label: "execa tagged template",
        code: `import { $ } from "execa"; $\`af status\`;`,
      },
      {
        label: "createRequire",
        code: `import { createRequire } from "node:module"; const req = createRequire(import.meta.url); req("child_process").execFileSync("af");`,
      },
      {
        label: "sudo -u x af",
        code: `import { execSync } from "node:child_process"; execSync("sudo -u root af status");`,
      },
      {
        label: "npx af",
        code: `import { execSync } from "node:child_process"; execSync("npx af status");`,
      },
      {
        label: "af.exe",
        code: `import { execFileSync } from "node:child_process"; execFileSync("C:\\\\bin\\\\af.exe", ["status"]);`,
      },
      {
        label: "dynamic import then",
        code: `import("node:child_process").then((m) => m.spawn("af", ["status"]));`,
      },
    ];
    for (const evasion of spawnEvasions) {
      const hits = lintSingleCoreMod.scanSourceForSingleCore(
        evasion.code,
        "apps/server/src/bots/runtime/evasion.ts",
      );
      expect(
        hits.some((v) => v.rule === "no-af-spawn-outside-bridge"),
        evasion.label,
      ).toBe(true);
    }

    const writeEvasions: ReadonlyArray<{ readonly label: string; readonly code: string }> = [
      {
        label: "import promises as fsp",
        code: `import { promises as fsp } from "node:fs"; fsp.writeFile(".agent-flow/ledger.jsonl", "x");`,
      },
      {
        label: "rmdirSync",
        code: `import { rmdirSync } from "node:fs"; rmdirSync("/repo/.agent-flow");`,
      },
      {
        label: "symlinkSync",
        code: `import { symlinkSync } from "node:fs"; symlinkSync("/tmp/x", "/repo/.agent-flow/ledger.jsonl");`,
      },
      {
        label: "new URL",
        code: `import { writeFileSync } from "node:fs"; writeFileSync(new URL("file:///repo/.agent-flow/ledger.jsonl"), "x");`,
      },
      {
        label: "string concat path",
        code: `import { writeFileSync } from "node:fs"; writeFileSync(".agent" + "-flow/control.jsonl", "x");`,
      },
    ];
    for (const evasion of writeEvasions) {
      const hits = lintSingleCoreMod.scanSourceForSingleCore(
        evasion.code,
        "apps/server/src/bots/runtime/write-evasion.ts",
      );
      expect(
        hits.some((v) => v.rule === "no-agent-flow-write"),
        evasion.label,
      ).toBe(true);
    }

    const importEvasions: ReadonlyArray<{ readonly label: string; readonly code: string }> = [
      {
        label: "relative import",
        code: `import { invokeAf } from "../../af/invoke"; export const x = invokeAf;`,
      },
      {
        label: "src alias import",
        code: `import { invokeAf } from "src/af/invoke"; export const x = invokeAf;`,
      },
      {
        label: "dynamic template import",
        code: `const name = "invoke"; import(\`../../af/\${name}\`);`,
      },
    ];
    for (const evasion of importEvasions) {
      const hits = lintSingleCoreMod.scanSourceForSingleCore(
        evasion.code,
        "apps/server/src/bots/runtime/import-evasion.ts",
      );
      expect(
        hits.some((v) => v.rule === "no-direct-af-import-in-bots"),
        evasion.label,
      ).toBe(true);
    }

    expect(
      lintSingleCoreMod.scanSourceForSingleCore(
        `import { invokeAf } from "../../af/invoke"; export const x = invokeAf;`,
        "apps/server/src/bots/af-delegation/bridge.ts",
      ),
    ).toEqual([]);

    const controlBridgeSpawnHits = lintSingleCoreMod.scanSourceForSingleCore(
      `import { execFileSync } from "node:child_process"; execFileSync("af", ["status"]);`,
      "apps/server/src/af/control-bridge.ts",
    );
    expect(controlBridgeSpawnHits.some((v) => v.rule === "no-af-spawn-outside-bridge")).toBe(true);
    expect(
      lintSingleCoreMod.scanSourceForSingleCore(
        `import { execFileSync } from "node:child_process"; execFileSync("af", ["status"]);`,
        "apps/server/src/af/invoke.ts",
      ),
    ).toEqual([]);

    const pkgViolationDir = makeTempDir("afdesk-p4-2-pkg-scan-");
    mkdirSync(join(pkgViolationDir, "packages", "contracts", "src"), { recursive: true });
    mkdirSync(join(pkgViolationDir, "apps", "server", "src", "fixtures"), { recursive: true });
    writeFileSync(
      join(pkgViolationDir, "packages", "contracts", "src", "bad.ts"),
      `import { execFileSync } from "node:child_process"; execFileSync("af", ["status"]);\n`,
    );
    writeFileSync(
      join(pkgViolationDir, "apps", "server", "src", "fixtures", "bad.ts"),
      `import { writeFileSync } from "node:fs"; writeFileSync(".agent-flow/ledger.jsonl", "x");\n`,
    );
    const pkgScan = lintSingleCoreMod.scanSingleCore(pkgViolationDir);
    expect(pkgScan.violations.some((v) => v.file === "packages/contracts/src/bad.ts")).toBe(true);
    expect(pkgScan.violations.some((v) => v.file === "apps/server/src/fixtures/bad.ts")).toBe(true);

    const disableSpawnRule = lintSingleCoreMod.scanSingleCore(pkgViolationDir, {
      enabledRules: lintSingleCoreMod.SINGLE_CORE_RULES.filter(
        (r) => r !== "no-af-spawn-outside-bridge",
      ),
    });
    expect(
      disableSpawnRule.violations.some((v) => v.file === "packages/contracts/src/bad.ts"),
    ).toBe(false);

    const disableWriteRule = lintSingleCoreMod.scanSingleCore(pkgViolationDir, {
      enabledRules: lintSingleCoreMod.SINGLE_CORE_RULES.filter((r) => r !== "no-agent-flow-write"),
    });
    expect(
      disableWriteRule.violations.some((v) => v.file === "apps/server/src/fixtures/bad.ts"),
    ).toBe(false);

    const disableImportRule = lintSingleCoreMod.scanSourceForSingleCore(
      `import { invokeAf } from "../../af/invoke";`,
      "apps/server/src/bots/runtime/bad.ts",
      {
        enabledRules: lintSingleCoreMod.SINGLE_CORE_RULES.filter(
          (r) => r !== "no-direct-af-import-in-bots",
        ),
      },
    );
    expect(disableImportRule).toEqual([]);

    const unsealedDoneWithVault = evaluateDoneGuard(
      runtime.listDeliverables("run-inv-1"),
      runtime.listSteps("run-inv-1"),
      vault,
    );
    expect(unsealedDoneWithVault.allowed).toBe(true);
    vault.overwriteForTest("v://inv/out.csv", "k,v\ntampered,9\n");
    const tamperedDoneWithVault = evaluateDoneGuard(
      runtime.listDeliverables("run-inv-1"),
      runtime.listSteps("run-inv-1"),
      vault,
    );
    const tamperedDoneWithoutVaultGuard = evaluateDoneGuard(
      runtime.listDeliverables("run-inv-1"),
      runtime.listSteps("run-inv-1"),
    );
    expect(tamperedDoneWithVault.allowed).toBe(false);
    expect(tamperedDoneWithoutVaultGuard.allowed).toBe(true);

    db.close();
  });

  it("blocks receipt reuse across steps, hex/padded PDF bypasses, namespace destructuring lint evasions, throwing event listeners, INVALID superseding, mandatory signoff floor, email attachment tamper, and PNG dimension forgery", () => {
    const db = new DatabaseSync(":memory:");
    const vault = new MemoryArtifactVault();
    const approvals = new TestSqlApprovalStore(db);
    let clock = 1_700_100_000_000;
    const runtime = new BotRunRuntime(db, {
      vault,
      approvalConsumer: approvals,
      now: () => {
        clock += 1000;
        return clock;
      },
      onEvent: () => {
        throw new Error("boom listener");
      },
    });

    const created = runtime.createRun({
      runId: "run-r2-all",
      botId: "bot-r2",
      domain: "finance",
      chainId: "chain-r2",
      rootPrincipal: "owner",
    });
    expect(created.state).toBe("QUEUED");
    runtime.transitionRun("run-r2-all", "RUNNING");

    const s1 = runtime.planStep({
      stepId: "step-r2-1",
      runId: "run-r2-all",
      kind: "tool",
      sideEffect: true,
    });
    const s2 = runtime.planStep({
      stepId: "step-r2-2",
      runId: "run-r2-all",
      kind: "tool",
      sideEffect: true,
    });
    const sFail = runtime.planStep({
      stepId: "step-r2-fail",
      runId: "run-r2-all",
      kind: "tool",
      sideEffect: false,
    });
    runtime.startStep(sFail.stepId);
    const failedOutcome = runtime.failStep(sFail.stepId, "test-gate", "expected fail");
    expect(failedOutcome.step.state).toBe("failed");

    runtime.startStep(s1.stepId);
    runtime.completeStep(s1.stepId);
    runtime.startStep(s2.stepId);
    runtime.completeStep(s2.stepId);

    const payloadSha = sha256Hex("effect-r2");
    const rcpt1 = {
      stepId: "step-r2-1",
      receiptId: "rcpt-unique-1",
      provider: "smtp",
      consumedPayloadSha256: payloadSha,
      approvalId: "appr-1",
    };
    const rcpt1Blob = vault.put("v://r2/eff1.json", JSON.stringify(rcpt1));
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-r2-eff1",
      runId: "run-r2-all",
      type: "external_effect",
      vaultRef: rcpt1Blob.vaultRef,
      artifactSha256: rcpt1Blob.sha256,
      issuer: "desk",
      stepId: "step-r2-1",
    });
    expect(
      runtime.validateDeliverable("deliv-r2-eff1", { trustedCommitReceipt: rcpt1 }).result.pass,
    ).toBe(true);
    expect(() => runtime.sealDeliverable("deliv-r2-eff1", "wrong-ref")).toThrow(ReceiptTamperError);
    runtime.sealDeliverable("deliv-r2-eff1", "rcpt-unique-1");

    runtime.registerDeliverableDraft({
      deliverableId: "deliv-r2-eff2-reuse",
      runId: "run-r2-all",
      type: "external_effect",
      vaultRef: rcpt1Blob.vaultRef,
      artifactSha256: rcpt1Blob.sha256,
      issuer: "desk",
      stepId: "step-r2-2",
    });
    const reuseVal = runtime.validateDeliverable("deliv-r2-eff2-reuse", {
      trustedCommitReceipt: rcpt1,
    });
    expect(reuseVal.result.pass).toBe(false);
    expect(
      reuseVal.result.findings.some((f) => f.code === "external_effect_step_id_mismatch"),
    ).toBe(true);

    const rcpt2 = {
      stepId: "step-r2-2",
      receiptId: "rcpt-unique-2",
      provider: "smtp",
      consumedPayloadSha256: payloadSha,
      approvalId: "appr-2",
    };
    const rcpt2Blob = vault.put("v://r2/eff2.json", JSON.stringify(rcpt2));
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-r2-eff2-fixed",
      runId: "run-r2-all",
      type: "external_effect",
      vaultRef: rcpt2Blob.vaultRef,
      artifactSha256: rcpt2Blob.sha256,
      issuer: "desk",
      stepId: "step-r2-2",
      supersedesDeliverableId: "deliv-r2-eff2-reuse",
    });
    expect(
      runtime.validateDeliverable("deliv-r2-eff2-fixed", { trustedCommitReceipt: rcpt2 }).result
        .pass,
    ).toBe(true);
    runtime.sealDeliverable("deliv-r2-eff2-fixed");

    const attBlob = vault.put("v://r2/att.txt", "clean attachment");
    const emailBlob = vault.put(
      "v://r2/email.json",
      JSON.stringify({
        from: "ops@acme.test",
        to: ["finance@acme.test"],
        subject: "Final",
        body: "All clear.",
        attachments: [{ name: "att.txt", vaultRef: attBlob.vaultRef, sha256: attBlob.sha256 }],
      }),
    );
    const emailDraft = runtime.registerDeliverableDraft({
      deliverableId: "deliv-r2-email",
      runId: "run-r2-all",
      type: "email_draft",
      vaultRef: emailBlob.vaultRef,
      artifactSha256: emailBlob.sha256,
      signoffRequired: false,
    });
    expect(emailDraft.signoffRequired).toBe(true);
    expect(runtime.validateDeliverable("deliv-r2-email").result.pass).toBe(true);
    expect(() => runtime.sealDeliverable("deliv-r2-email")).toThrow(/requires SIGNED_OFF/);
    approvals.grant({
      approvalId: "appr-email-r2",
      botId: "bot-r2",
      runId: "run-r2-all",
      actionClass: "deliverable_signoff",
      payloadSha256: emailBlob.sha256,
      policyEpoch: 1,
      expiresAt: clock + 60_000,
    });
    runtime.signOffDeliverable("deliv-r2-email", "appr-email-r2");
    runtime.sealDeliverable("deliv-r2-email");

    runtime.transitionRun("run-r2-all", "VERIFYING");
    vault.overwriteForTest("v://r2/att.txt", "tampered attachment");
    expect(() => runtime.transitionRun("run-r2-all", "DONE")).toThrow(/email attachment\[0\]/);

    vault.overwriteForTest("v://r2/att.txt", "clean attachment");
    expect(runtime.transitionRun("run-r2-all", "DONE").state).toBe("DONE");

    const registry = createDefaultValidatorRegistry();
    const compressedJs = deflateSync(
      Buffer.from("10 0 obj << /OpenAction << /S /JavaScript /JS (1) >> >> endobj", "latin1"),
    );
    const hexEscapedPdf = Buffer.concat([
      Buffer.from(
        `%PDF-1.7\n1 0 obj << /Type /Page /Filter /Fl#61teDecode /Type /Obj#53tm /Length ${compressedJs.length} >>\nstream\n`,
        "latin1",
      ),
      compressedJs,
      Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1"),
    ]);
    expect(
      registry
        .validate({
          type: "pdf",
          artifactSha256: sha256Hex(hexEscapedPdf),
          vaultRef: "v://r2/pdf-hex",
          bytes: hexEscapedPdf,
        })
        .findings.some((f) => f.code === "pdf_javascript_forbidden"),
    ).toBe(true);

    const paddedDictPdf = Buffer.concat([
      Buffer.from(
        `%PDF-1.7\n1 0 obj << /Type /Page /Filter /FlateDecode /Comment (${"P".repeat(700)}) /Length ${compressedJs.length} >>\nstream\n`,
        "latin1",
      ),
      compressedJs,
      Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1"),
    ]);
    expect(
      registry
        .validate({
          type: "pdf",
          artifactSha256: sha256Hex(paddedDictPdf),
          vaultRef: "v://r2/pdf-pad",
          bytes: paddedDictPdf,
        })
        .findings.some((f) => f.code === "pdf_javascript_forbidden"),
    ).toBe(true);

    const pngIhdr = Buffer.alloc(24);
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(pngIhdr, 0);
    pngIhdr.writeUInt32BE(13, 8);
    Buffer.from("IHDR", "ascii").copy(pngIhdr, 12);
    pngIhdr.writeUInt32BE(640, 16);
    pngIhdr.writeUInt32BE(480, 20);
    const pngBlob = vault.put("v://r2/real.png", pngIhdr);
    const forgedDimsManifest = Buffer.from(
      JSON.stringify({
        images: [
          {
            width: 1080,
            height: 1080,
            colorSpace: "srgb",
            bytes: pngIhdr.byteLength,
            alt: "Forged dims",
            vaultRef: pngBlob.vaultRef,
            sha256: pngBlob.sha256,
          },
        ],
      }),
    );
    expect(
      registry
        .validate({
          type: "image_set",
          artifactSha256: sha256Hex(forgedDimsManifest),
          vaultRef: "v://r2/forged-png",
          bytes: forgedDimsManifest,
          vault,
        })
        .findings.some((f) => f.code === "image_set_header_dimensions_mismatch"),
    ).toBe(true);

    const ftpEmail = Buffer.from(
      JSON.stringify({
        from: "ops@acme.test",
        to: ["finance@acme.test"],
        subject: "Files",
        body: "Grab ftp://evil.test/drop",
      }),
    );
    expect(
      registry
        .validate({
          type: "email_draft",
          artifactSha256: sha256Hex(ftpEmail),
          vaultRef: "v://r2/ftp-email",
          bytes: ftpEmail,
        })
        .findings.some((f) => f.code === "email_forbidden_link_scheme"),
    ).toBe(true);

    for (const code of [
      `import * as cp from "node:child_process"; const { execFileSync } = cp; execFileSync("af");`,
      `import * as cp from "node:child_process"; const { execFileSync: run = null } = cp; run("af");`,
      `process.getBuiltinModule("node:child_process").execFileSync("af");`,
      `import { spawn } from "node:child_process"; spawn(...["af", ["status"]]);`,
      `process.mainModule.require("child_process").execFileSync("af");`,
    ]) {
      const hits = lintSingleCoreMod.scanSourceForSingleCore(
        code,
        "apps/server/src/bots/runtime/ns-evasion.ts",
      );
      expect(
        hits.some((v) => v.rule === "no-af-spawn-outside-bridge"),
        code,
      ).toBe(true);
    }

    const nsFsHits = lintSingleCoreMod.scanSourceForSingleCore(
      `import * as fs from "node:fs"; const { writeFileSync } = fs; writeFileSync(".agent-flow/ledger.jsonl", "x");`,
      "apps/server/src/bots/runtime/ns-fs.ts",
    );
    expect(nsFsHits.some((v) => v.rule === "no-agent-flow-write")).toBe(true);

    const asciiHexObjStmPdf = Buffer.from(
      [
        "%PDF-1.7",
        "1 0 obj << /Type /Page /Filter /ASCIIHexDecode /DecodeParms << >> /Length 4 >>",
        "stream",
        "2F4A53",
        "endstream endobj",
        "%%EOF",
      ].join("\n"),
      "latin1",
    );
    expect(
      registry
        .validate({
          type: "pdf",
          artifactSha256: sha256Hex(asciiHexObjStmPdf),
          vaultRef: "v://r3/pdf-asciihex",
          bytes: asciiHexObjStmPdf,
        })
        .findings.some((f) => f.code === "pdf_unreadable_compressed_stream"),
    ).toBe(true);

    for (const [label, bypassPdf] of [
      [
        "string-literal <<",
        Buffer.from(
          "%PDF-1.7\n1 0 obj << /Type /Page /Filter /ASCIIHexDecode /X (<<) /Length 6 >>\nstream\n2F4A53\nendstream endobj\n%%EOF\n",
          "latin1",
        ),
      ],
      [
        "comment %<<",
        Buffer.from(
          "%PDF-1.7\n1 0 obj << /Type /Page /Filter /ASCIIHexDecode %<<\n /Length 6 >>\nstream\n2F4A53\nendstream endobj\n%%EOF\n",
          "latin1",
        ),
      ],
      [
        "17KB padded dict",
        Buffer.from(
          `%PDF-1.7\n1 0 obj << /Type /Page /Filter /ASCIIHexDecode /Pad (${"A".repeat(17_000)}) /Length 6 >>\nstream\n2F4A53\nendstream endobj\n%%EOF\n`,
          "latin1",
        ),
      ],
    ] as const) {
      expect(
        registry
          .validate({
            type: "pdf",
            artifactSha256: sha256Hex(bypassPdf),
            vaultRef: `v://r4/${label}`,
            bytes: bypassPdf,
          })
          .findings.some((f) => f.code === "pdf_unreadable_compressed_stream"),
        label,
      ).toBe(true);
    }

    for (const [label, streamBoundaryPdf] of [
      [
        "stream space LF",
        Buffer.concat([
          Buffer.from(
            `%PDF-1.7\n1 0 obj << /Type /Page /Type /ObjStm /Filter /FlateDecode /Length ${compressedJs.length} >>\nstream \n`,
            "latin1",
          ),
          compressedJs,
          Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1"),
        ]),
      ],
      [
        "stream tab CRLF",
        Buffer.concat([
          Buffer.from(
            `%PDF-1.7\n1 0 obj << /Type /Page /Type /ObjStm /Filter /FlateDecode /Length ${compressedJs.length} >>\nstream\t\r\n`,
            "latin1",
          ),
          compressedJs,
          Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1"),
        ]),
      ],
      [
        "missing endstream",
        Buffer.concat([
          Buffer.from(
            `%PDF-1.7\n1 0 obj << /Type /Page /Type /ObjStm /Filter /FlateDecode /Length ${compressedJs.length} >>\nstream\n`,
            "latin1",
          ),
          compressedJs,
          Buffer.from("\nendobj\n%%EOF\n", "latin1"),
        ]),
      ],
      [
        "truncated endstrea",
        Buffer.concat([
          Buffer.from(
            `%PDF-1.7\n1 0 obj << /Type /Page /Type /ObjStm /Filter /FlateDecode /Length ${compressedJs.length} >>\nstream\n`,
            "latin1",
          ),
          compressedJs,
          Buffer.from("\nendstrea\nendobj\n%%EOF\n", "latin1"),
        ]),
      ],
    ] as const) {
      const boundaryRes = registry.validate({
        type: "pdf",
        artifactSha256: sha256Hex(streamBoundaryPdf),
        vaultRef: `v://r5/${label}`,
        bytes: streamBoundaryPdf,
      });
      expect(boundaryRes.pass, label).toBe(false);
    }

    const predictorFlatePdf = Buffer.concat([
      Buffer.from(
        `%PDF-1.7\n1 0 obj << /Type /Page /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 1 >> /Length ${compressedJs.length} >>\nstream\n`,
        "latin1",
      ),
      compressedJs,
      Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1"),
    ]);
    expect(
      registry
        .validate({
          type: "pdf",
          artifactSha256: sha256Hex(predictorFlatePdf),
          vaultRef: "v://r3/pdf-predictor",
          bytes: predictorFlatePdf,
        })
        .findings.some((f) => f.code === "pdf_unreadable_compressed_stream"),
    ).toBe(true);

    const twoMbZeros = deflateSync(Buffer.alloc(2 * 1024 * 1024, 0x20));
    const budgetExhaustPdf = Buffer.concat([
      Buffer.from(
        `%PDF-1.7\n1 0 obj << /Type /Page /Filter /FlateDecode /Length ${twoMbZeros.length} >>\nstream\n`,
        "latin1",
      ),
      twoMbZeros,
      Buffer.from(
        `\nendstream\nendobj\n2 0 obj << /Filter /FlateDecode /Length ${twoMbZeros.length} >>\nstream\n`,
        "latin1",
      ),
      twoMbZeros,
      Buffer.from(
        `\nendstream\nendobj\n3 0 obj << /Type /ObjStm /Filter /FlateDecode /DecodeParms << >> /Length ${compressedJs.length} >>\nstream\n`,
        "latin1",
      ),
      compressedJs,
      Buffer.from("\nendstream\nendobj\n%%EOF\n", "latin1"),
    ]);
    expect(
      registry
        .validate({
          type: "pdf",
          artifactSha256: sha256Hex(budgetExhaustPdf),
          vaultRef: "v://r3/pdf-budget",
          bytes: budgetExhaustPdf,
        })
        .findings.some((f) => f.code === "pdf_unreadable_compressed_stream"),
    ).toBe(true);

    const stubPng = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00]);
    const stubPngBlob = vault.put("v://r3/stub.png", stubPng);
    const stubManifest = Buffer.from(
      JSON.stringify({
        images: [
          {
            width: 9999,
            height: 1,
            colorSpace: "srgb",
            bytes: stubPng.byteLength,
            alt: "Missing IHDR",
            vaultRef: stubPngBlob.vaultRef,
            sha256: stubPngBlob.sha256,
          },
        ],
      }),
    );
    expect(
      registry
        .validate({
          type: "image_set",
          artifactSha256: sha256Hex(stubManifest),
          vaultRef: "v://r3/stub-manifest",
          bytes: stubManifest,
          vault,
        })
        .findings.some((f) => f.code === "image_set_invalid_magic"),
    ).toBe(true);

    runtime.createRun({
      runId: "run-supersede-downgrade",
      botId: "bot-r3",
      domain: "finance",
      chainId: "chain-sup",
      rootPrincipal: "owner",
    });
    runtime.transitionRun("run-supersede-downgrade", "RUNNING");
    const okCsvBlob = vault.put("v://r3/ok.csv", "a,b\n1,2\n");
    const badCsvBlob = vault.put("v://r3/bad.csv", "a,b\n=1+1,2\n");
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-sup-ok",
      runId: "run-supersede-downgrade",
      type: "csv",
      vaultRef: okCsvBlob.vaultRef,
      artifactSha256: okCsvBlob.sha256,
      required: true,
    });
    runtime.validateDeliverable("deliv-sup-ok");
    runtime.sealDeliverable("deliv-sup-ok");

    runtime.registerDeliverableDraft({
      deliverableId: "deliv-sup-bad",
      runId: "run-supersede-downgrade",
      type: "csv",
      vaultRef: badCsvBlob.vaultRef,
      artifactSha256: badCsvBlob.sha256,
      required: true,
    });
    expect(runtime.validateDeliverable("deliv-sup-bad").deliverable.receiptState).toBe("INVALID");

    const downgradedDraft = runtime.registerDeliverableDraft({
      deliverableId: "deliv-sup-replacement",
      runId: "run-supersede-downgrade",
      type: "csv",
      vaultRef: okCsvBlob.vaultRef,
      artifactSha256: okCsvBlob.sha256,
      required: false,
      supersedesDeliverableId: "deliv-sup-bad",
    });
    expect(downgradedDraft.required).toBe(true);
    runtime.transitionRun("run-supersede-downgrade", "VERIFYING");
    expect(() => runtime.transitionRun("run-supersede-downgrade", "DONE")).toThrow(
      DoneGuardViolationError,
    );

    runtime.createRun({
      runId: "run-term-crash",
      botId: "bot-r2",
      domain: "browser_ops",
      chainId: "chain-term",
      rootPrincipal: "owner",
    });
    runtime.transitionRun("run-term-crash", "RUNNING");
    const strayStep = runtime.planStep({
      stepId: "step-stray-se",
      runId: "run-term-crash",
      kind: "tool",
      sideEffect: true,
    });
    runtime.startStep(strayStep.stepId);
    runtime.transitionRun("run-term-crash", "CANCELLED");
    const termRecovery = runtime.recoverAfterCrash("run-term-crash");
    expect(termRecovery.markedUncertainStepIds).toEqual(["step-stray-se"]);
    expect(runtime.getStep("step-stray-se")?.state).toBe("uncertain");
    expect(runtime.requireRun("run-term-crash").state).toBe("CANCELLED");

    db.close();
  });

  it("enforces M-03 atomic CAS approvals, M-06 forced side_effect & RUNNING-only startStep, F-14 DDL/Zod/private eventLog, and F-04 shared-connection SAVEPOINT transactions", () => {
    const { db, vault, approvals, runtime, emitted, now, advanceClock } = createRuntimeHarness();

    expect(
      () =>
        new BotRunRuntime(db, {
          vault,
          approvalConsumer: null as unknown as ApprovalConsumePort,
        }),
    ).toThrow(/ApprovalConsumePort/);

    expect(() =>
      runtime.createRun({
        runId: "run-bad-ceiling",
        botId: "bot-1",
        domain: "research",
        chainId: "c1",
        rootPrincipal: "owner",
        authorityCeiling: 4,
      }),
    ).toThrow();

    expect(() =>
      runtime.createRun({
        runId: "run-bad-epoch",
        botId: "bot-1",
        domain: "research",
        chainId: "c1",
        rootPrincipal: "owner",
        policyEpoch: 0,
      }),
    ).toThrow();

    const defaultRun = runtime.createRun({
      runId: "run-defaults",
      botId: "bot-1",
      domain: "research",
      chainId: "c-def",
      rootPrincipal: "owner",
    });
    expect(defaultRun.authorityCeiling).toBe(0);
    expect(defaultRun.policyEpoch).toBe(1);
    expect(defaultRun.taint).toBe(true);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint,
            authority_ceiling, policy_epoch, state, consecutive_failures,
            token_budget, tokens_used, created_at, updated_at
          ) VALUES ('sql-c4', 'bot-1', 'research', 'c', 'owner', 0, 4, 1, 'QUEUED', 0, 1000, 0, 1, 1)`,
        )
        .run(),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint,
            authority_ceiling, policy_epoch, state, consecutive_failures,
            token_budget, tokens_used, created_at, updated_at
          ) VALUES ('sql-e0', 'bot-1', 'research', 'c', 'owner', 0, 1, 0, 'QUEUED', 0, 1000, 0, 1, 1)`,
        )
        .run(),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint,
            authority_ceiling, policy_epoch, state, consecutive_failures,
            token_budget, tokens_used, created_at, updated_at
          ) VALUES ('sql-t2', 'bot-1', 'research', 'c', 'owner', 2, 1, 1, 'QUEUED', 0, 1000, 0, 1, 1)`,
        )
        .run(),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal,
            authority_ceiling, policy_epoch, state, consecutive_failures,
            token_budget, tokens_used, created_at, updated_at
          ) VALUES ('sql-no-taint', 'bot-1', 'research', 'c', 'owner', 1, 1, 'QUEUED', 0, 1000, 0, 1, 1)`,
        )
        .run(),
    ).toThrow(/NOT NULL constraint failed/);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, chain_id, root_principal, taint,
            authority_ceiling, policy_epoch, state, consecutive_failures,
            token_budget, tokens_used, created_at, updated_at
          ) VALUES ('sql-empty-bot', '   ', 'research', 'c', 'owner', 0, 1, 1, 'QUEUED', 0, 1000, 0, 1, 1)`,
        )
        .run(),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_runs (
            run_id, bot_id, domain, parent_run_id, chain_id, root_principal, taint,
            authority_ceiling, policy_epoch, state, consecutive_failures,
            token_budget, tokens_used, created_at, updated_at
          ) VALUES ('sql-bad-parent', 'bot-1', 'research', 'missing-parent', 'c', 'owner', 0, 1, 1, 'QUEUED', 0, 1000, 0, 1, 1)`,
        )
        .run(),
    ).toThrow(/FOREIGN KEY constraint failed/);

    const m03Run = runtime.createRun({
      runId: "run-m03",
      botId: "bot-alpha",
      domain: "finance",
      chainId: "chain-m03",
      rootPrincipal: "owner",
      policyEpoch: 3,
    });
    runtime.transitionRun("run-m03", "RUNNING");

    const draftBlob1 = vault.put(
      "v://m03/email1.json",
      JSON.stringify({
        from: "ops@acme.test",
        to: ["finance@acme.test"],
        subject: "Invoice 1",
        body: "Clean body 1.",
      }),
    );
    const draftBlob2 = vault.put(
      "v://m03/email2.json",
      JSON.stringify({
        from: "ops@acme.test",
        to: ["finance@acme.test"],
        subject: "Invoice 2",
        body: "Clean body 2.",
      }),
    );
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-m03-1",
      runId: "run-m03",
      type: "email_draft",
      vaultRef: draftBlob1.vaultRef,
      artifactSha256: draftBlob1.sha256,
    });
    runtime.validateDeliverable("deliv-m03-1");
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-m03-2",
      runId: "run-m03",
      type: "email_draft",
      vaultRef: draftBlob2.vaultRef,
      artifactSha256: draftBlob2.sha256,
    });
    runtime.validateDeliverable("deliv-m03-2");

    expect(() => runtime.signOffDeliverable("deliv-m03-1", "forged-id")).toThrow(
      ApprovalRejectedError,
    );

    approvals.grant({
      approvalId: "appr-expired",
      botId: m03Run.botId,
      runId: m03Run.runId,
      actionClass: "deliverable_signoff",
      payloadSha256: draftBlob1.sha256,
      policyEpoch: 3,
      expiresAt: now() - 1,
    });
    expect(() => runtime.signOffDeliverable("deliv-m03-1", "appr-expired")).toThrow(
      ApprovalRejectedError,
    );

    approvals.grant({
      approvalId: "appr-wrong-bot",
      botId: "bot-other",
      runId: m03Run.runId,
      actionClass: "deliverable_signoff",
      payloadSha256: draftBlob1.sha256,
      policyEpoch: 3,
      expiresAt: now() + 60_000,
    });
    expect(() => runtime.signOffDeliverable("deliv-m03-1", "appr-wrong-bot")).toThrow(
      ApprovalRejectedError,
    );

    approvals.grant({
      approvalId: "appr-wrong-run",
      botId: m03Run.botId,
      runId: "run-other",
      actionClass: "deliverable_signoff",
      payloadSha256: draftBlob1.sha256,
      policyEpoch: 3,
      expiresAt: now() + 60_000,
    });
    expect(() => runtime.signOffDeliverable("deliv-m03-1", "appr-wrong-run")).toThrow(
      ApprovalRejectedError,
    );

    approvals.grant({
      approvalId: "appr-wrong-class",
      botId: m03Run.botId,
      runId: m03Run.runId,
      actionClass: "resume_run",
      payloadSha256: draftBlob1.sha256,
      policyEpoch: 3,
      expiresAt: now() + 60_000,
    });
    expect(() => runtime.signOffDeliverable("deliv-m03-1", "appr-wrong-class")).toThrow(
      ApprovalRejectedError,
    );

    approvals.grant({
      approvalId: "appr-wrong-payload",
      botId: m03Run.botId,
      runId: m03Run.runId,
      actionClass: "deliverable_signoff",
      payloadSha256: draftBlob2.sha256,
      policyEpoch: 3,
      expiresAt: now() + 60_000,
    });
    expect(() => runtime.signOffDeliverable("deliv-m03-1", "appr-wrong-payload")).toThrow(
      ApprovalRejectedError,
    );

    approvals.grant({
      approvalId: "appr-wrong-epoch",
      botId: m03Run.botId,
      runId: m03Run.runId,
      actionClass: "deliverable_signoff",
      payloadSha256: draftBlob1.sha256,
      policyEpoch: 2,
      expiresAt: now() + 60_000,
    });
    expect(() => runtime.signOffDeliverable("deliv-m03-1", "appr-wrong-epoch")).toThrow(
      ApprovalRejectedError,
    );

    approvals.grant({
      approvalId: "appr-valid-signoff-1",
      botId: m03Run.botId,
      runId: m03Run.runId,
      actionClass: "deliverable_signoff",
      payloadSha256: draftBlob1.sha256,
      policyEpoch: 3,
      expiresAt: now() + 60_000,
    });
    expect(runtime.signOffDeliverable("deliv-m03-1", "appr-valid-signoff-1").receiptState).toBe(
      "SIGNED_OFF",
    );
    expect(approvals.getStatus("appr-valid-signoff-1")?.status).toBe("consumed");

    expect(() => runtime.signOffDeliverable("deliv-m03-2", "appr-valid-signoff-1")).toThrow(
      ApprovalRejectedError,
    );

    runtime.transitionRun("run-m03", "NEEDS_YOU", { reasonCode: "manual_gate" });
    const nySnap = runtime.requireRun("run-m03");

    approvals.grant({
      approvalId: "appr-ny-wrong-target",
      botId: nySnap.botId,
      runId: nySnap.runId,
      actionClass: "resume_run",
      payloadSha256: computeNeedsYouResumePayloadSha256({
        runId: nySnap.runId,
        to: "AWAITING_SIGNOFF",
        lastEventSeq: nySnap.lastEventSeq,
        lastEventSha256: nySnap.lastEventSha256,
      }),
      policyEpoch: 3,
      expiresAt: now() + 60_000,
    });
    expect(() =>
      runtime.transitionRun("run-m03", "RUNNING", { approvalId: "appr-ny-wrong-target" }),
    ).toThrow(ApprovalRejectedError);
    expect(approvals.getStatus("appr-ny-wrong-target")?.status).toBe("approved");

    approvals.grant({
      approvalId: "appr-ny-atomic",
      botId: nySnap.botId,
      runId: nySnap.runId,
      actionClass: "resume_run",
      payloadSha256: computeNeedsYouResumePayloadSha256({
        runId: nySnap.runId,
        to: "RUNNING",
        lastEventSeq: nySnap.lastEventSeq,
        lastEventSha256: nySnap.lastEventSha256,
      }),
      policyEpoch: 3,
      expiresAt: now() + 60_000,
    });
    expect(() =>
      runtime.transitionRun("run-m03", "RUNNING", {
        approvalId: "appr-ny-atomic",
        metadata: { overflow: "Z".repeat(MAX_BOT_RUN_EVENT_PAYLOAD_BYTES + 100) },
      }),
    ).toThrow(EventPayloadTooLargeError);
    expect(runtime.requireRun("run-m03").state).toBe("NEEDS_YOU");
    expect(approvals.getStatus("appr-ny-atomic")?.status).toBe("approved");

    expect(
      runtime.transitionRun("run-m03", "RUNNING", { approvalId: "appr-ny-atomic" }).state,
    ).toBe("RUNNING");
    expect(approvals.getStatus("appr-ny-atomic")?.status).toBe("consumed");

    runtime.transitionRun("run-m03", "NEEDS_YOU");
    expect(() => runtime.resolveNeedsYou("run-m03", "resume", "appr-ny-atomic")).toThrow(
      ApprovalRejectedError,
    );

    const nySnap2 = runtime.requireRun("run-m03");
    approvals.grant({
      approvalId: "appr-ny-expiring",
      botId: nySnap2.botId,
      runId: nySnap2.runId,
      actionClass: "resume_run",
      payloadSha256: computeNeedsYouResumePayloadSha256({
        runId: nySnap2.runId,
        to: "RUNNING",
        lastEventSeq: nySnap2.lastEventSeq,
        lastEventSha256: nySnap2.lastEventSha256,
      }),
      policyEpoch: 3,
      expiresAt: now() + 500,
    });
    advanceClock(2000);
    expect(() => runtime.resolveNeedsYou("run-m03", "resume", "appr-ny-expiring")).toThrow(
      ApprovalRejectedError,
    );

    const m06Run = runtime.createRun({
      runId: "run-m06",
      botId: "bot-m06",
      domain: "browser_ops",
      chainId: "chain-m06",
      rootPrincipal: "owner",
    });
    expect(m06Run.state).toBe("QUEUED");

    const afStepDefault = runtime.planStep({
      stepId: "step-af-default",
      runId: "run-m06",
      kind: "af_delegate",
    });
    expect(afStepDefault.sideEffect).toBe(true);

    const afStepExplicitFalse = runtime.planStep({
      stepId: "step-af-false",
      runId: "run-m06",
      kind: "af_delegate",
      sideEffect: false,
    });
    expect(afStepExplicitFalse.sideEffect).toBe(true);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_run_steps (step_id, run_id, seq, kind, side_effect, state)
           VALUES ('sql-af-se0', 'run-m06', 99, 'af_delegate', 0, 'planned')`,
        )
        .run(),
    ).toThrow(/CHECK constraint failed/);

    expect(() =>
      db
        .prepare(
          `INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state)
           VALUES ('sql-fin-se0', 'run-m06', 100, 'tool', 'financial', 0, 'planned')`,
        )
        .run(),
    ).toThrow(/CHECK constraint failed/);

    const sideEffectClasses = [
      "write_scoped",
      "write_external",
      "write_custom",
      "send",
      "financial",
      "financial:wire",
      "destructive",
      "credential_fill",
      "af_delegate",
      "bot_contact",
    ];
    for (let i = 0; i < sideEffectClasses.length; i += 1) {
      const cls = sideEffectClasses[i] ?? "";
      expect(isSideEffectActionClass(cls), cls).toBe(true);
      const forcedStep = runtime.planStep({
        stepId: `step-se-cls-${i}`,
        runId: "run-m06",
        kind: "tool",
        actionClass: cls,
        sideEffect: false,
      });
      expect(forcedStep.sideEffect, cls).toBe(true);
    }

    const readOnlyStep = runtime.planStep({
      stepId: "step-readonly",
      runId: "run-m06",
      kind: "tool",
      actionClass: "read_local",
      sideEffect: false,
    });
    expect(readOnlyStep.sideEffect).toBe(false);

    const writeupStep = runtime.planStep({
      stepId: "step-writeup-non-se",
      runId: "run-m06",
      kind: "tool",
      actionClass: "writeup",
      sideEffect: false,
    });
    expect(writeupStep.sideEffect).toBe(false);

    for (const blockedState of [
      "QUEUED",
      "PRECHECK",
      "WAITING_APPROVAL",
      "WAITING_HUMAN_WALL",
      "WAITING_DELEGATION",
      "VERIFYING",
      "AWAITING_SIGNOFF",
      "NEEDS_YOU",
      "DONE",
      "FAILED",
      "CANCELLED",
      "ESTOPPED",
      "QUIET_SKIP",
    ] as const) {
      db.prepare("UPDATE bot_runs SET state = ? WHERE run_id = 'run-m06'").run(blockedState);
      expect(() => runtime.startStep(readOnlyStep.stepId), blockedState).toThrow(
        /Cannot execute step/,
      );
    }

    db.prepare("UPDATE bot_runs SET state = 'RUNNING' WHERE run_id = 'run-m06'").run();
    expect(runtime.startStep(readOnlyStep.stepId).state).toBe("executing");
    expect(runtime.startStep(afStepDefault.stepId).state).toBe("executing");
    const m06Recovery = runtime.recoverAfterCrash("run-m06");
    expect(m06Recovery.markedUncertainStepIds).toContain("step-af-default");
    expect(m06Recovery.requeuedStepIds).toContain("step-readonly");

    let emittedDuringOuterTx = -1;
    const outerCreated = runInSavepointTx(db, () => {
      const r = runtime.createRun({
        runId: "run-sp-ok",
        botId: "bot-sp",
        domain: "research",
        chainId: "chain-sp",
        rootPrincipal: "owner",
      });
      const running = runtime.transitionRun(r.runId, "RUNNING", {
        approvalId: "forged-non-needs-you-id",
      });
      emittedDuringOuterTx = emitted.filter((e) => e.topic === "bot.run.run-sp-ok").length;
      return running;
    });
    expect(emittedDuringOuterTx).toBe(0);
    expect(outerCreated.state).toBe("RUNNING");
    expect(runtime.getRun("run-sp-ok")?.state).toBe("RUNNING");
    expect(emitted.filter((e) => e.topic === "bot.run.run-sp-ok")).toHaveLength(2);
    const spEvents = runtime.listRunEvents("run-sp-ok");
    expect(spEvents[1]?.payloadJson).not.toContain("forged-non-needs-you-id");

    expect(() =>
      runInSavepointTx(db, () => {
        runtime.createRun({
          runId: "run-sp-rollback",
          botId: "bot-sp",
          domain: "research",
          chainId: "chain-sp-rb",
          rootPrincipal: "owner",
        });
        throw new Error("outer tx aborted");
      }),
    ).toThrow(/outer tx aborted/);
    expect(runtime.getRun("run-sp-rollback")).toBeNull();
    expect(emitted.filter((e) => e.topic === "bot.run.run-sp-rollback")).toHaveLength(0);

    db.exec("BEGIN IMMEDIATE;");
    runtime.createRun({
      runId: "run-raw-tx-rollback",
      botId: "bot-sp",
      domain: "research",
      chainId: "chain-raw-rb",
      rootPrincipal: "owner",
    });
    expect(emitted.filter((e) => e.topic === "bot.run.run-raw-tx-rollback")).toHaveLength(0);
    expect(() => runtime.flushDeferredEvents()).toThrow(/still active/);
    db.exec("ROLLBACK;");
    expect(runtime.getRun("run-raw-tx-rollback")).toBeNull();
    expect(runtime.discardDeferredEvents()).toBe(1);
    expect(emitted.filter((e) => e.topic === "bot.run.run-raw-tx-rollback")).toHaveLength(0);

    db.exec("BEGIN IMMEDIATE;");
    runtime.createRun({
      runId: "run-raw-tx-commit",
      botId: "bot-sp",
      domain: "research",
      chainId: "chain-raw-ok",
      rootPrincipal: "owner",
    });
    expect(emitted.filter((e) => e.topic === "bot.run.run-raw-tx-commit")).toHaveLength(0);
    db.exec("COMMIT;");
    expect(runtime.flushDeferredEvents()).toBe(1);
    expect(emitted.filter((e) => e.topic === "bot.run.run-raw-tx-commit")).toHaveLength(1);

    runInSavepointTx(db, () => {
      runtime.createRun({
        runId: "run-sp-nested-outer",
        botId: "bot-sp",
        domain: "research",
        chainId: "chain-nested-outer",
        rootPrincipal: "owner",
      });
      try {
        runInSavepointTx(db, () => {
          runtime.createRun({
            runId: "run-sp-nested-inner-rb",
            botId: "bot-sp",
            domain: "research",
            chainId: "chain-nested-inner",
            rootPrincipal: "owner",
          });
          throw new Error("inner savepoint rollback");
        });
      } catch {}
    });
    expect(runtime.getRun("run-sp-nested-outer")?.state).toBe("QUEUED");
    expect(runtime.getRun("run-sp-nested-inner-rb")).toBeNull();
    expect(emitted.filter((e) => e.topic === "bot.run.run-sp-nested-outer")).toHaveLength(1);
    expect(emitted.filter((e) => e.topic === "bot.run.run-sp-nested-inner-rb")).toHaveLength(0);

    const fkRuntime = new BotRunRuntime(db, {
      vault,
      approvalConsumer: approvals,
      skipSchemaInit: true,
    });
    expect(fkRuntime.getRun("run-sp-ok")?.state).toBe("RUNNING");
    const fkCheck = db.prepare("PRAGMA foreign_keys").get() as { readonly foreign_keys: number };
    expect(fkCheck.foreign_keys).toBe(1);

    db.close();
  });
});
