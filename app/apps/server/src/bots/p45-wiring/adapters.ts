import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type {
  P45ActionClass,
  P45ArtifactVault,
  P45ArtifactVaultBlob,
} from "@codeden/contracts/bots";
import { evaluateTestTamperGate } from "../../security/test-tamper-gate";
import {
  type SealedVaultEnvelope,
  unsealVaultValue,
  type VaultAadBinding,
} from "../../security/vault-crypto";
import type {
  AfFreshStatusRead,
  AfSubmitResult,
  ControlBridgePort,
  TamperGatePort,
} from "../af-delegation/af-delegation";
import type { InputArbiter } from "../computer/input-arbiter";
import type {
  ApprovalConsumePort,
  OpaqueFillExecutorPort,
  VaultPort,
} from "../computer/opaque-fill";
import type { TakeoverController } from "../computer/takeover-fsm";
import { consumeApprovalRecord } from "../core/bot-approvals-store";
import { BotStore } from "../core/bot-store";
import { decide as evaluateBotPolicy } from "../policy/policy-engine";
import {
  type ArtifactVault,
  type ArtifactVaultBlob,
  detectSecretLeaks,
} from "../receipts/receipt-validators";
import {
  type ApprovalsPort,
  defaultP45SecretScanner,
  type EstopPort,
  type PolicyDecisionRequest,
  type PolicyPort,
  type SecretScanPort,
} from "../scenarios/scenario-ports";

const SHA256_RE = /^[0-9a-f]{64}$/;

export function createDiskArtifactVault(homeDir: string): ArtifactVault &
  P45ArtifactVault & {
    put(content: Buffer | string): ArtifactVaultBlob;
  } {
  const baseDir = resolve(homeDir, "deliverables", "sha256");
  mkdirSync(baseDir, { recursive: true });

  const filePathFor = (vaultRef: string): string | null => {
    const clean = vaultRef.trim().replace(/^sha256:/, "");
    if (!SHA256_RE.test(clean)) return null;
    return join(baseDir, clean);
  };

  const put = (content: Buffer | string): ArtifactVaultBlob => {
    const bytes = Buffer.isBuffer(content) ? Buffer.from(content) : Buffer.from(content, "utf8");
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    const target = join(baseDir, sha256);
    if (!existsSync(target)) {
      writeFileSync(target, bytes);
    }
    return { vaultRef: `sha256:${sha256}`, bytes: Buffer.from(bytes), sha256 };
  };

  const get = (vaultRef: string): (ArtifactVaultBlob & P45ArtifactVaultBlob) | null => {
    const target = filePathFor(vaultRef);
    if (!target || !existsSync(target)) return null;
    const bytes = readFileSync(target);
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    return { vaultRef, bytes, sha256 };
  };

  return { put, get };
}

export function createRealVaultOpaqueFillAdapter(opts: {
  readonly masterKey: Buffer;
  readonly loadEnvelope: (vaultId: string) => SealedVaultEnvelope | null;
  readonly db?: DatabaseSync;
  readonly insertTextIntoDom?: (backendNodeId: number, plaintext: Buffer) => Promise<void>;
}): {
  readonly vault: VaultPort;
  readonly executor: OpaqueFillExecutorPort;
  readonly approvalConsume: ApprovalConsumePort;
} {
  const vault: VaultPort = {
    async decrypt(_credentialId, _aad, binding) {
      const envelope = opts.loadEnvelope(binding.vaultId);
      if (!envelope) {
        throw new Error(`Vault envelope not found: ${binding.vaultId}`);
      }
      const aadBinding: VaultAadBinding = {
        hostId: binding.hostId,
        ownerId: binding.ownerId,
        vaultId: binding.vaultId,
        origin: binding.origin,
        purpose: binding.purpose,
      };
      const plaintext = unsealVaultValue(envelope, opts.masterKey, aadBinding);
      return Buffer.from(plaintext, "utf8");
    },
  };

  const executor: OpaqueFillExecutorPort = {
    async decryptAndInsert(params) {
      params.assertNotEstopped();
      const plainBuf = await vault.decrypt(params.credentialId, params.aad, params.aadBinding);
      try {
        params.onPlaintextForRedaction(Buffer.from(plainBuf));
        params.assertNotEstopped();
        if (opts.insertTextIntoDom) {
          await opts.insertTextIntoDom(params.backendNodeId, plainBuf);
        }
      } finally {
        plainBuf.fill(0);
      }
    },
  };

  const approvalConsume: ApprovalConsumePort = {
    async consumeFillApproval(params) {
      if (!opts.db || !params.approvalId) return false;
      const payloadSha256 = createHash("sha256")
        .update(
          JSON.stringify([
            params.botId,
            params.runId,
            params.origin,
            params.urlSha256,
            params.elementSha256,
            params.credentialId,
          ]),
          "utf8",
        )
        .digest("hex");
      const res = consumeApprovalRecord(opts.db, {
        approvalId: params.approvalId,
        botId: params.botId,
        payloadSha256,
        policyEpoch: params.policyEpoch,
        nowMs: Date.now(),
      });
      return res.consumed;
    },
  };

  return { vault, executor, approvalConsume };
}

function parseJsonObjectSafe(raw: string): Record<string, unknown> | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

export interface AfCommandBridgeCall {
  readonly kind: "read" | "write";
  readonly argv: string[];
  readonly cwd: string;
  readonly timeoutMs?: number;
}

export interface AfCommandBridgeResult {
  readonly code: number | null;
  readonly stdout: string;
  readonly stderr: string;
}

export interface AfCommandBridge {
  readonly af: (call: AfCommandBridgeCall) => Promise<AfCommandBridgeResult>;
}

export function createRealAfControlBridgeAdapter(opts: {
  readonly invoker: AfCommandBridge;
  readonly resolveRepoPath: (repoId: string) => string;
}): {
  readonly controlBridge: ControlBridgePort;
  readonly tamperGate: TamperGatePort;
} {
  const invokeAf = async (
    kind: "read" | "write",
    argv: readonly string[],
    cwd: string,
  ): Promise<AfCommandBridgeResult> =>
    opts.invoker.af({ kind, argv: [...argv], cwd, timeoutMs: 30_000 });

  const controlBridge: ControlBridgePort = {
    async submitRun(input): Promise<AfSubmitResult> {
      const cwd = opts.resolveRepoPath(input.repoId);
      const res = await invokeAf(
        "write",
        [
          "start",
          "--json",
          "--project",
          input.repoId,
          "--request-id",
          input.requestId,
          "--task",
          input.task,
          "--acceptance",
          input.acceptance,
        ],
        cwd,
      );
      if (res.code !== 0) {
        throw new Error(`af start failed (exit=${String(res.code)}): ${res.stderr.trim()}`);
      }
      const parsed = parseJsonObjectSafe(res.stdout);
      const afRunId =
        typeof parsed?.run_id === "string"
          ? parsed.run_id
          : typeof parsed?.runId === "string"
            ? parsed.runId
            : "";
      if (!afRunId) {
        throw new Error("af start did not return a run_id");
      }
      return { afRunId };
    },

    async readRunStatus(afRunId: string): Promise<AfFreshStatusRead> {
      const summaryRes = await invokeAf(
        "read",
        ["status", "--summary", "--json", "--run", afRunId],
        process.cwd(),
      );
      if (summaryRes.code !== 0) {
        throw new Error(`af status --summary failed (exit=${String(summaryRes.code)})`);
      }
      const eventsRes = await invokeAf(
        "read",
        ["status", "--events", "--json", "--run", afRunId],
        process.cwd(),
      );
      if (eventsRes.code !== 0) {
        throw new Error(`af status --events failed (exit=${String(eventsRes.code)})`);
      }
      const summary = parseJsonObjectSafe(summaryRes.stdout) ?? {};
      const stateRaw = typeof summary.state === "string" ? summary.state : "running";
      const state: AfFreshStatusRead["state"] =
        stateRaw === "done" ||
        stateRaw === "failed" ||
        stateRaw === "needs_you" ||
        stateRaw === "cancelled"
          ? stateRaw
          : "running";
      const runDoneEventSha256 = createHash("sha256")
        .update(eventsRes.stdout, "utf8")
        .digest("hex");
      const headCommitSha =
        typeof summary.head_commit === "string"
          ? summary.head_commit
          : typeof summary.headCommitSha === "string"
            ? summary.headCommitSha
            : undefined;
      return {
        afRunId,
        repoId: typeof summary.repo_id === "string" ? summary.repo_id : "",
        fresh: true,
        state,
        headCommitSha,
        runDoneEventSha256,
        diffSnapshot: typeof summary.diff_snapshot === "string" ? summary.diff_snapshot : "",
        evidence: {
          diffSummary: typeof summary.diff_summary === "string" ? summary.diff_summary : "",
          scopeExecOutputSha256:
            typeof summary.scope_exec_output_sha256 === "string"
              ? summary.scope_exec_output_sha256
              : createHash("sha256").update(summaryRes.stdout, "utf8").digest("hex"),
        },
      };
    },
  };

  const tamperGate: TamperGatePort = {
    async evaluate(input) {
      const verdict = evaluateTestTamperGate({
        unifiedDiff: input.diffSnapshot,
        baseCommit: input.baseCommit,
        headCommit: input.headCommit,
      });
      return {
        passed: verdict.passed,
        baseCommit: verdict.baseCommit ?? "0".repeat(40),
        headCommit: verdict.headCommit ?? input.headCommit,
        ruleVersion: verdict.ruleVersion,
        resultSha256: verdict.resultSha256,
        reasons: verdict.violations.map((v) => `${v.ruleId}:${v.file}`),
      };
    },
  };

  return { controlBridge, tamperGate };
}

export function createP45PortAdapters(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
}): {
  readonly approvals: ApprovalsPort;
  readonly policy: PolicyPort;
  readonly secrets: SecretScanPort;
  readonly estop: EstopPort;
  readonly vault: ReturnType<typeof createDiskArtifactVault>;
} {
  const botStore = new BotStore(opts.db);
  const vault = createDiskArtifactVault(opts.homeDir);

  const approvals: ApprovalsPort = {
    consume(req) {
      const res = consumeApprovalRecord(opts.db, {
        approvalId: req.approvalId,
        botId: req.botId,
        payloadSha256: req.payloadSha256,
        policyEpoch: req.policyEpoch,
        nowMs: req.nowMs,
      });
      return res.consumed ? { ok: true } : { ok: false, code: res.reason };
    },
  };

  const policy: PolicyPort = {
    decide(req: PolicyDecisionRequest) {
      try {
        const snapshot = botStore.buildPolicySnapshot(req.botId);
        const decision = evaluateBotPolicy(
          {
            actionId: `${req.runId}:${req.actionClass}`,
            botId: req.botId,
            runId: req.runId,
            chainId: req.runId,
            tool: req.target,
            class: req.actionClass as P45ActionClass,
            reversible: req.actionClass === "read_local" || req.actionClass === "draft_local",
            target: { kind: "path", value: req.target },
            payloadSha256: req.payloadSha256,
            taint: req.taint === 1,
            policyEpoch: snapshot.policyEpoch,
          },
          snapshot,
        );
        if (decision.kind === "allow") {
          return { verdict: "allow", policyEpoch: snapshot.policyEpoch };
        }
        if (decision.kind === "ask") {
          return {
            verdict: "ask",
            policyEpoch: snapshot.policyEpoch,
            reason: decision.rule,
          };
        }
        return {
          verdict: "deny",
          policyEpoch: snapshot.policyEpoch,
          reason: decision.rule,
        };
      } catch (err) {
        return {
          verdict: "deny",
          policyEpoch: req.policyEpoch,
          reason: err instanceof Error ? err.message : "policy_snapshot_unavailable",
        };
      }
    },
  };

  const secrets: SecretScanPort = {
    scan(text: string) {
      const p45 = defaultP45SecretScanner.scan(text);
      const p42 = detectSecretLeaks(text);
      if (p45.clean && p42.length === 0) {
        return { clean: true, hits: [] };
      }
      return {
        clean: false,
        hits: [
          ...p45.hits,
          ...p42.map((finding) => ({ kind: finding.code, offset: 0, length: 0 })),
        ],
      };
    },
    redact(text: string) {
      return defaultP45SecretScanner.redact
        ? defaultP45SecretScanner.redact(text)
        : { redacted: text, hitCount: 0 };
    },
  };

  const estop: EstopPort = {
    isEstopped(): boolean {
      try {
        const row = opts.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
          | { value?: string }
          | undefined;
        return row?.value === "1";
      } catch {
        return true;
      }
    },
  };

  return { approvals, policy, secrets, estop, vault };
}

export function recoverBotPlatformOnBoot(opts: {
  readonly db: DatabaseSync;
  readonly arbiter?: InputArbiter;
  readonly takeover?: TakeoverController;
  readonly nowMs?: number;
}): {
  readonly estopActive: boolean;
  readonly recoveredRuns: number;
  readonly arbiterOwner: string | null;
  readonly takeoverState: string | null;
} {
  const now = opts.nowMs ?? Date.now();
  const estopRow = opts.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
    | { value?: string }
    | undefined;
  const estopActive = estopRow?.value === "1";

  let recoveredRuns = 0;
  try {
    const res = opts.db
      .prepare(
        "UPDATE bot_runs SET state = ?, updated_at = ? WHERE state IN ('RUNNING', 'PRECHECK', 'VERIFYING', 'WAITING_DELEGATION')",
      )
      .run(estopActive ? "ESTOPPED" : "NEEDS_YOU", now);
    recoveredRuns = Number(res.changes);
  } catch {}

  let arbiterOwner: string | null = null;
  if (opts.arbiter) {
    opts.arbiter.setOwner("none");
    arbiterOwner = opts.arbiter.getOwner();
  }
  const takeoverState = opts.takeover ? opts.takeover.getState() : null;

  return { estopActive, recoveredRuns, arbiterOwner, takeoverState };
}
