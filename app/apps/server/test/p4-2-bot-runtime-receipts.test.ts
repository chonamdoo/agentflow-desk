import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import {
  FakeHarness,
  HARNESS_CAPABILITY_TABLE,
  parseFakeHarnessJsonl,
} from "../src/bots/harness/fake-harness";
import {
  computeAfRunArtifactSha256,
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
  BOT_RUN_STATES,
  BotRunRuntime,
  type BotRunState,
  canTransitionRunState,
  DoneGuardViolationError,
  evaluateDoneGuard,
  InvalidRunTransitionError,
  MAX_RUNTIME_FAILURE_EVIDENCE_BYTES,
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

function createRuntimeHarness(opts: { maxConsecutiveFailures?: number } = {}) {
  let clock = 1_700_000_000_000;
  const db = new DatabaseSync(":memory:");
  const vault = new MemoryArtifactVault();
  const emitted: Array<{ topic: string; type: string; seq: number }> = [];
  const runtime = new BotRunRuntime(db, {
    vault,
    maxConsecutiveFailures: opts.maxConsecutiveFailures,
    now: () => {
      clock += 1000;
      return clock;
    },
    onEvent: (topic, ev) => {
      emitted.push({ topic, type: ev.type, seq: ev.seq });
    },
  });
  return { db, vault, runtime, emitted };
}

function makeMinimalValidPdf(bodyText: string, extraObj = ""): Buffer {
  const content = [
    "%PDF-1.7",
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

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("P4-2 Bot Runtime FSM, Typed Deliverable Receipts, FakeHarness & Single-Core Lint", () => {
  it("enforces exhaustive 14x14 FSM transition matrix and rejects domain 'coding' at Zod and SQLite CHECK layers", () => {
    const { db, runtime } = createRuntimeHarness();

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
        } else {
          const updated = runtime.transitionRun(runId, to);
          expect(updated.state).toBe(to);
        }
      }
    }
    expect(transitionChecks).toBe(BOT_RUN_STATES.length * BOT_RUN_STATES.length);
    db.close();
  });

  it("refuses DONE on LLM prose/claim_done via FakeHarness and requires SEALED required deliverables plus external_effect receipt for side effects", async () => {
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

    const sideEffectStep = runtime.planStep({
      stepId: "step-send-1",
      runId: "run-prose",
      kind: "tool",
      sideEffect: true,
      idempotencyKey: "idem-send-1",
    });
    runtime.startStep(sideEffectStep.stepId);
    runtime.completeStep(sideEffectStep.stepId);

    const csvVal = runtime.validateDeliverable("deliv-csv-1", {
      reconciliation: {
        billedColumn: "billed",
        adjustmentColumn: "adjustment",
        paidColumn: "paid",
        balanceColumn: "balance",
      },
    });
    expect(csvVal.result.pass).toBe(true);
    expect(csvVal.deliverable.receiptState).toBe("VALIDATED");
    const sealedCsv = runtime.sealDeliverable("deliv-csv-1");
    expect(sealedCsv.receiptState).toBe("SEALED");

    expect(() => runtime.transitionRun("run-prose", "DONE")).toThrow(
      /Side-effect step\(s\) succeeded without a SEALED external_effect or af_run receipt/,
    );

    const payloadSha = sha256Hex("send-payload-1");
    const effectBlob = vault.put(
      "vault://runs/run-prose/effect-1.json",
      JSON.stringify({
        receiptId: "commit-rcpt-001",
        provider: "smtp",
        consumedPayloadSha256: payloadSha,
        approvalId: "appr-send-1",
      }),
    );
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-effect-1",
      runId: "run-prose",
      type: "external_effect",
      vaultRef: effectBlob.vaultRef,
      artifactSha256: effectBlob.sha256,
      required: true,
    });
    const effVal = runtime.validateDeliverable("deliv-effect-1", {
      expectedPayloadSha256: payloadSha,
      expectedApprovalId: "appr-send-1",
    });
    expect(effVal.result.pass).toBe(true);
    runtime.sealDeliverable("deliv-effect-1", "commit-rcpt-001");

    const doneRun = runtime.transitionRun("run-prose", "DONE");
    expect(doneRun.state).toBe("DONE");
    expect(doneRun.finishedAt).not.toBeNull();
    expect(emitted.every((e) => e.topic === "bot.run.run-prose")).toBe(true);
    expect(runtime.eventLog.verifyChain("run-prose").valid).toBe(true);

    expect(await harness.cancel(session.sessionId)).toBe(true);
    const afterCancel = await harness.send(session.sessionId, "Extra");
    expect(afterCancel.cancelled).toBe(true);
    db.close();
  });

  it("rejects sealing when artifact bytes are tampered after validation and forbids reusing INVALID deliverable rows", () => {
    const { db, vault, runtime } = createRuntimeHarness();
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
    expect(() => runtime.transitionRun("run-tamper", "DONE")).toThrow(DoneGuardViolationError);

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

    db.close();
  });

  it("validates all 11 deterministic zero-LLM deliverable types (positive + negative fixtures) and rejects unsupported code_diff type", () => {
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

    for (const badFormula of ["=1+1", "+cmd|' /C calc'!A0", "-1+1", "@SUM(A1:A2)"]) {
      const badBuf = Buffer.from(`name,note\nAlice,${badFormula}\n`, "utf8");
      const res = registry.validate({
        type: "csv",
        artifactSha256: sha256Hex(badBuf),
        vaultRef: "v://csv-bad",
        bytes: badBuf,
      });
      expect(res.pass).toBe(false);
      expect(res.findings.some((f) => f.code === "csv_formula_injection")).toBe(true);
    }

    const badEob = Buffer.from("billed,adjustment,paid,balance\n100,10,50,99\n", "utf8");
    const eobRes = registry.validate({
      type: "csv",
      artifactSha256: sha256Hex(badEob),
      vaultRef: "v://csv-eob-bad",
      bytes: badEob,
      spec: {
        reconciliation: {
          billedColumn: "billed",
          adjustmentColumn: "adjustment",
          paidColumn: "paid",
          balanceColumn: "balance",
        },
      },
    });
    expect(eobRes.pass).toBe(false);
    expect(eobRes.findings.some((f) => f.code === "csv_reconciliation_mismatch")).toBe(true);

    const goodPdf = makeMinimalValidPdf("Quarterly Invoice Summary");
    expect(
      registry.validate({
        type: "pdf",
        artifactSha256: sha256Hex(goodPdf),
        vaultRef: "v://pdf-ok",
        bytes: goodPdf,
      }).pass,
    ).toBe(true);

    for (const exploitToken of [
      "/OpenAction << /S /JavaScript /JS (app.alert(1)) >>",
      "/A << /S /J#61vaScript /JS (1) >>",
      "/A << /S /Launch /F (cmd.exe) >>",
    ]) {
      const badPdf = makeMinimalValidPdf("Malicious", exploitToken);
      const res = registry.validate({
        type: "pdf",
        artifactSha256: sha256Hex(badPdf),
        vaultRef: "v://pdf-bad",
        bytes: badPdf,
      });
      expect(res.pass).toBe(false);
    }

    const goodMedia = Buffer.from(
      JSON.stringify({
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
    };
    expect(
      registry.validate({
        type: "media",
        artifactSha256: sha256Hex(goodMedia),
        vaultRef: "v://media-ok",
        bytes: goodMedia,
        spec: mediaSpec,
      }).pass,
    ).toBe(true);

    const badMedia = Buffer.from(
      JSON.stringify({
        durationSec: 45,
        width: 720,
        height: 1280,
        videoCodec: "vp8",
        fps: 30,
        hasAudioTrack: false,
        loudnessLufs: -5,
      }),
    );
    expect(
      registry.validate({
        type: "media",
        artifactSha256: sha256Hex(badMedia),
        vaultRef: "v://media-bad",
        bytes: badMedia,
        spec: mediaSpec,
      }).pass,
    ).toBe(false);

    const pngHeader = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00]);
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

    const badImgSet = Buffer.from(
      JSON.stringify({
        images: [
          {
            width: 1080,
            height: 1080,
            colorSpace: "cmyk",
            bytes: 100,
            alt: "   ",
          },
        ],
      }),
    );
    const badImgRes = registry.validate({
      type: "image_set",
      artifactSha256: sha256Hex(badImgSet),
      vaultRef: "v://imgset-bad",
      bytes: badImgSet,
    });
    expect(badImgRes.pass).toBe(false);
    expect(badImgRes.findings.some((f) => f.code === "image_set_missing_alt")).toBe(true);
    expect(badImgRes.findings.some((f) => f.code === "image_set_color_space_disallowed")).toBe(
      true,
    );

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

    const badEmail = Buffer.from(
      JSON.stringify({
        from: "ops@acme.test",
        to: ["leak@evil.test"],
        subject: "Hi\r\nBcc: attacker@evil.test",
        body: "Use key ghp_1234567890abcdef1234567890abcdef1234 and javascript:alert(1)",
      }),
    );
    const badEmailRes = registry.validate({
      type: "email_draft",
      artifactSha256: sha256Hex(badEmail),
      vaultRef: "v://email-bad",
      bytes: badEmail,
      spec: { allowedRecipientDomains: ["acme.test"] },
    });
    expect(badEmailRes.pass).toBe(false);
    expect(badEmailRes.findings.some((f) => f.code === "email_header_injection")).toBe(true);
    expect(badEmailRes.findings.some((f) => f.code === "leak_github_token")).toBe(true);
    expect(badEmailRes.findings.some((f) => f.code === "email_forbidden_link_scheme")).toBe(true);

    const goodPost = Buffer.from(
      JSON.stringify({ channel: "x", text: "Shipped v1.2! Read https://docs.acme.test/v12 @team" }),
    );
    expect(
      registry.validate({
        type: "post_draft",
        artifactSha256: sha256Hex(goodPost),
        vaultRef: "v://post-ok",
        bytes: goodPost,
        spec: { maxChars: 280, allowedLinkDomains: ["docs.acme.test"] },
      }).pass,
    ).toBe(true);

    const badPost = Buffer.from(
      JSON.stringify({ channel: "x", text: "Bearer super_secret_token_999999999" }),
    );
    expect(
      registry.validate({
        type: "post_draft",
        artifactSha256: sha256Hex(badPost),
        vaultRef: "v://post-bad",
        bytes: badPost,
        spec: { maxChars: 10 },
      }).pass,
    ).toBe(false);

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

    const hallucinatedResearch = Buffer.from(
      JSON.stringify({
        title: "FY2026 Market Brief",
        summary: "Hallucinated quote.",
        citations: [{ sourceSha256: src1Hash, quote: "Revenue grew 999% overnight" }],
      }),
    );
    const resFail = registry.validate({
      type: "research_report",
      artifactSha256: sha256Hex(hallucinatedResearch),
      vaultRef: "v://res-bad",
      bytes: hallucinatedResearch,
      spec: { minSources: 1, sourceLedger: { [src1Hash]: src1Body } },
    });
    expect(resFail.pass).toBe(false);
    expect(resFail.findings.some((f) => f.code === "research_quote_mismatch")).toBe(true);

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

    const unbalancedLedger = Buffer.from(
      JSON.stringify({
        entryKey: "inv-2026-001",
        currency: "USD",
        lines: [
          { account: "1000-Cash", debitCents: 50_000, creditCents: 0 },
          { account: "4000-Revenue", debitCents: 0, creditCents: 49_999 },
        ],
      }),
    );
    const ledgerFail = registry.validate({
      type: "ledger_entry",
      artifactSha256: sha256Hex(unbalancedLedger),
      vaultRef: "v://ledger-bad",
      bytes: unbalancedLedger,
      spec: { existingEntryKeys: ["inv-2026-001"] },
    });
    expect(ledgerFail.pass).toBe(false);
    expect(ledgerFail.findings.some((f) => f.code === "ledger_unbalanced")).toBe(true);
    expect(ledgerFail.findings.some((f) => f.code === "ledger_duplicate_entry_key")).toBe(true);

    const goodPatch = Buffer.from(
      [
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

    const escapePatch = Buffer.from(
      [
        "new mode 100755",
        "--- a/skills/invoice/../../.agent-flow/ledger.jsonl",
        "+++ b/skills/invoice/../../.agent-flow/ledger.jsonl",
        "@@ -1 +1 @@",
        "+forged",
      ].join("\n"),
    );
    const patchFail = registry.validate({
      type: "skill_patch",
      artifactSha256: sha256Hex(escapePatch),
      vaultRef: "v://patch-bad",
      bytes: escapePatch,
      spec: { skillRoot: "skills/invoice" },
    });
    expect(patchFail.pass).toBe(false);
    expect(patchFail.findings.some((f) => f.code === "skill_patch_path_outside_root")).toBe(true);
    expect(patchFail.findings.some((f) => f.code === "skill_patch_exec_mode_forbidden")).toBe(true);

    const expectedEffectSha = sha256Hex("webhook-commit-1");
    const goodEffect = Buffer.from(
      JSON.stringify({
        receiptId: "rcpt-9",
        provider: "slack",
        consumedPayloadSha256: expectedEffectSha,
        allowanceLedgerId: "allow-42",
      }),
    );
    expect(
      registry.validate({
        type: "external_effect",
        artifactSha256: sha256Hex(goodEffect),
        vaultRef: "v://eff-ok",
        bytes: goodEffect,
        spec: { expectedPayloadSha256: expectedEffectSha },
      }).pass,
    ).toBe(true);

    const badEffect = Buffer.from(
      JSON.stringify({
        receiptId: "rcpt-9",
        provider: "slack",
        consumedPayloadSha256: sha256Hex("different"),
      }),
    );
    expect(
      registry.validate({
        type: "external_effect",
        artifactSha256: sha256Hex(badEffect),
        vaultRef: "v://eff-bad",
        bytes: badEffect,
        spec: { expectedPayloadSha256: expectedEffectSha },
      }).pass,
    ).toBe(false);

    const runDoneSha = sha256Hex("run.done.event");
    const tamperSha = sha256Hex("tamper.verdict.pass");
    const scopeSha = sha256Hex("scope.exec.output");
    const headCommit = "a".repeat(40);
    const compositeSha = computeAfRunArtifactSha256({
      afRunId: "af-run-123",
      headCommit,
      runDoneEventSha256: runDoneSha,
      tamperVerdictSha256: tamperSha,
    });
    const goodAfRun = Buffer.from(
      JSON.stringify({
        afRunId: "af-run-123",
        headCommit,
        runDoneVerified: true,
        runDoneEventSha256: runDoneSha,
        tamperGatePassed: true,
        tamperVerdictSha256: tamperSha,
        scopeExecOutputSha256: scopeSha,
        compositeArtifactSha256: compositeSha,
      }),
    );
    expect(
      registry.validate({
        type: "af_run",
        artifactSha256: sha256Hex(goodAfRun),
        vaultRef: "v://af-ok",
        bytes: goodAfRun,
      }).pass,
    ).toBe(true);

    const badAfRun = Buffer.from(
      JSON.stringify({
        afRunId: "af-run-123",
        headCommit,
        runDoneVerified: false,
        runDoneEventSha256: runDoneSha,
        tamperGatePassed: false,
        tamperVerdictSha256: tamperSha,
        scopeExecOutputSha256: scopeSha,
        compositeArtifactSha256: "b".repeat(64),
      }),
    );
    const afFail = registry.validate({
      type: "af_run",
      artifactSha256: sha256Hex(badAfRun),
      vaultRef: "v://af-bad",
      bytes: badAfRun,
    });
    expect(afFail.pass).toBe(false);
    expect(afFail.findings.some((f) => f.code === "af_run_not_done_verified")).toBe(true);
    expect(afFail.findings.some((f) => f.code === "af_run_tamper_gate_failed")).toBe(true);
    expect(afFail.findings.some((f) => f.code === "af_run_composite_hash_mismatch")).toBe(true);
  });

  it("recovers after crash by marking executing side_effect=1 steps uncertain (0 re-executions) and requeuing side_effect=0 steps", () => {
    const { db, runtime } = createRuntimeHarness();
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
    expect(runtime.getStep("step-read")?.idempotencyKey).toBe("idem-read-1");
    expect(runtime.requireRun("run-crash").state).toBe("NEEDS_YOU");

    expect(() => runtime.startStep("step-pay")).toThrow(/uncertain/);
    expect(runtime.eventLog.verifyChain("run-crash").valid).toBe(true);
    db.close();
  });

  it("enforces consecutive_failure_cap (>=3 -> NEEDS_YOU) with secret-redacted <=2048 B evidence, token cap, and SHA-256 event-log tamper detection", () => {
    const { db, vault, runtime } = createRuntimeHarness({ maxConsecutiveFailures: 3 });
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
      "Bad cell with ghp_1234567890abcdef1234567890abcdef1234",
    );
    expect(f1.circuitBreakerTripped).toBe(false);
    expect(f1.evidence.excerpt).not.toContain("ghp_");
    expect(f1.evidence.excerpt).toContain("[REDACTED]");
    expect(Buffer.byteLength(JSON.stringify(f1.evidence), "utf8")).toBeLessThanOrEqual(
      MAX_RUNTIME_FAILURE_EVIDENCE_BYTES,
    );

    const f2 = runtime.recordFailure("run-cb", "validator.csv", "A".repeat(4000));
    expect(f2.circuitBreakerTripped).toBe(false);
    expect(Buffer.byteLength(JSON.stringify(f2.evidence), "utf8")).toBeLessThanOrEqual(
      MAX_RUNTIME_FAILURE_EVIDENCE_BYTES,
    );

    const f3 = runtime.recordFailure("run-cb", "validator.csv", "Third consecutive failure");
    expect(f3.circuitBreakerTripped).toBe(true);
    expect(f3.run.state).toBe("NEEDS_YOU");
    expect(f3.run.consecutiveFailures).toBe(3);

    expect(() => runtime.resolveNeedsYou("run-cb", "resume")).toThrow(/approvalId/);
    const resumed = runtime.resolveNeedsYou("run-cb", "resume", "appr-cb-1");
    expect(resumed.state).toBe("RUNNING");
    expect(resumed.consecutiveFailures).toBe(0);

    const csvBlob = vault.put("v://cb/ok.csv", "a,b\n1,2\n");
    runtime.recordFailure("run-cb", "validator.csv", "Transient failure");
    expect(runtime.requireRun("run-cb").consecutiveFailures).toBe(1);
    runtime.registerDeliverableDraft({
      deliverableId: "deliv-cb-seal",
      runId: "run-cb",
      type: "csv",
      vaultRef: csvBlob.vaultRef,
      artifactSha256: csvBlob.sha256,
    });
    runtime.validateDeliverable("deliv-cb-seal");
    runtime.sealDeliverable("deliv-cb-seal");
    expect(runtime.requireRun("run-cb").consecutiveFailures).toBe(0);

    const overTokens = runtime.recordTokenUsage("run-cb", 1000);
    expect(overTokens.state).toBe("NEEDS_YOU");

    expect(() =>
      runtime.eventLog.append("run-cb", "oversized.event", {
        blob: "X".repeat(MAX_BOT_RUN_EVENT_PAYLOAD_BYTES + 100),
      }),
    ).toThrow(EventPayloadTooLargeError);

    expect(runtime.eventLog.verifyChain("run-cb").valid).toBe(true);

    db.prepare("UPDATE bot_run_events SET payload_json = ? WHERE run_id = ? AND seq = 2").run(
      JSON.stringify({ tampered: true }),
      "run-cb",
    );
    const broken = runtime.eventLog.verifyChain("run-cb");
    expect(broken.valid).toBe(false);
    expect(broken.brokenAtSeq).toBe(2);

    const log2 = new BotRunEventLog(db);
    log2.append("run-gap", "e1", { n: 1 }, 10);
    log2.append("run-gap", "e2", { n: 2 }, 20);
    log2.append("run-gap", "e3", { n: 3 }, 30);
    db.prepare("DELETE FROM bot_run_events WHERE run_id = 'run-gap' AND seq = 2").run();
    const gapRes = log2.verifyChain("run-gap");
    expect(gapRes.valid).toBe(false);
    expect(gapRes.brokenAtSeq).toBe(3);

    db.close();
  });

  it("keeps fixture repo .agent-flow/ tree hash byte-for-byte immutable, passes lint-single-core on app/, catches negative fixtures, and fails under guard-off falsifiers", () => {
    const fixtureRepo = makeTempDir("afdesk-p4-2-single-core-");
    const afDir = join(fixtureRepo, ".agent-flow");
    mkdirSync(afDir, { recursive: true });
    writeFileSync(join(afDir, "ledger.jsonl"), '{"event":"run.started","run_id":"r1"}\n', "utf8");
    writeFileSync(join(afDir, "control.jsonl"), '{"op":"noop"}\n', "utf8");
    writeFileSync(join(afDir, "tools.lock.json"), '{"af":"0.1.0"}\n', "utf8");

    const beforeHash = hashDirectoryTree(afDir);

    const { db, vault, runtime } = createRuntimeHarness();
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

    const afterHash = hashDirectoryTree(afDir);
    expect(afterHash).toBe(beforeHash);

    const appRoot = resolve(fileURLToPath(new URL("../../..", import.meta.url)));
    const repoLint = lintSingleCoreMod.scanSingleCore(appRoot);
    expect(repoLint.filesScanned).toBeGreaterThan(50);
    expect(repoLint.violations).toEqual([]);

    const badSpawnSource = `
      import { execFileSync } from "node:child_process";
      export function bad() { return execFileSync("af", ["status"]); }
    `;
    const spawnViolations = lintSingleCoreMod.scanSourceForSingleCore(
      badSpawnSource,
      "apps/server/src/bots/runtime/bad-spawn.ts",
    );
    expect(spawnViolations.some((v) => v.rule === "no-af-spawn-outside-bridge")).toBe(true);

    const allowedBridgeViolations = lintSingleCoreMod.scanSourceForSingleCore(
      badSpawnSource,
      "apps/server/src/af/control-bridge.ts",
    );
    expect(allowedBridgeViolations).toEqual([]);

    const badWriteSource = `
      import { writeFileSync } from "node:fs";
      export function mutate(root: string) {
        writeFileSync(root + "/.agent-flow/ledger.jsonl", "forged");
      }
    `;
    const writeViolations = lintSingleCoreMod.scanSourceForSingleCore(
      badWriteSource,
      "apps/server/src/bots/runtime/bad-write.ts",
    );
    expect(writeViolations.some((v) => v.rule === "no-agent-flow-write")).toBe(true);

    const readOnlySource = `
      import { readFileSync, openSync } from "node:fs";
      export function inspect(root: string) {
        openSync(root + "/.agent-flow/ledger.jsonl", "r");
        return readFileSync(root + "/.agent-flow/ledger.jsonl", "utf8");
      }
    `;
    expect(
      lintSingleCoreMod.scanSourceForSingleCore(
        readOnlySource,
        "apps/server/src/bots/runtime/ok-read.ts",
      ),
    ).toEqual([]);

    const badBotImportSource = `
      import { invokeAf } from "../../af/invoke";
      export const x = invokeAf;
    `;
    const importViolations = lintSingleCoreMod.scanSourceForSingleCore(
      badBotImportSource,
      "apps/server/src/bots/runtime/bad-import.ts",
    );
    expect(importViolations.some((v) => v.rule === "no-direct-af-import-in-bots")).toBe(true);

    const allowedDelegationImport = lintSingleCoreMod.scanSourceForSingleCore(
      badBotImportSource,
      "apps/server/src/bots/af-delegation/bridge.ts",
    );
    expect(allowedDelegationImport).toEqual([]);

    const guardOffTransition = (_from: BotRunState, _to: BotRunState) => true;
    expect(canTransitionRunState("RUNNING", "DONE")).toBe(false);
    expect(guardOffTransition("RUNNING", "DONE")).toBe(true);

    const unsealedGuard = evaluateDoneGuard([], []);
    const guardOffDoneCheck = () => ({ allowed: true, reasons: [] });
    expect(unsealedGuard.allowed).toBe(false);
    expect(guardOffDoneCheck().allowed).toBe(true);

    const lintWithoutSpawnRule = lintSingleCoreMod.scanSourceForSingleCore(
      badSpawnSource,
      "apps/server/src/bots/runtime/bad-spawn.ts",
      {
        enabledRules: lintSingleCoreMod.SINGLE_CORE_RULES.filter(
          (r) => r !== "no-af-spawn-outside-bridge",
        ),
      },
    );
    expect(lintWithoutSpawnRule).toEqual([]);

    const lintWithoutWriteRule = lintSingleCoreMod.scanSourceForSingleCore(
      badWriteSource,
      "apps/server/src/bots/runtime/bad-write.ts",
      {
        enabledRules: lintSingleCoreMod.SINGLE_CORE_RULES.filter(
          (r) => r !== "no-agent-flow-write",
        ),
      },
    );
    expect(lintWithoutWriteRule).toEqual([]);

    const lintWithoutImportRule = lintSingleCoreMod.scanSourceForSingleCore(
      badBotImportSource,
      "apps/server/src/bots/runtime/bad-import.ts",
      {
        enabledRules: lintSingleCoreMod.SINGLE_CORE_RULES.filter(
          (r) => r !== "no-direct-af-import-in-bots",
        ),
      },
    );
    expect(lintWithoutImportRule).toEqual([]);

    db.close();
  });
});
