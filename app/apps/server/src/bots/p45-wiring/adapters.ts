import { execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, extname, join, relative, resolve, sep } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type { RunnerCommandResult } from "@codeden/contracts";
import {
  type P45ActionClass,
  type P45ArtifactVault,
  type P45ArtifactVaultBlob,
  type WorkflowDefinition,
  WorkflowDefinitionSchema,
} from "@codeden/contracts/bots";
import { evaluateTestTamperGate } from "../../security/test-tamper-gate";
import {
  type SealedVaultEnvelope,
  unsealVaultValue,
  type VaultAadBinding,
} from "../../security/vault-crypto";
import type { RunnerRouter } from "../../services/runner-port";
import {
  AfDelegationManager,
  type AfFreshStatusRead,
  type AfSubmitResult,
  type ControlBridgePort,
  SqliteAfDelegationStore,
  type TamperGatePort,
} from "../af-delegation/af-delegation";
import { CredentialBroker } from "../box/credential-broker";
import { SqliteEstopStore } from "../box/harness-gate";
import { InputArbiter } from "../computer/input-arbiter";
import type {
  ApprovalConsumePort,
  OpaqueFillExecutorPort,
  VaultPort,
} from "../computer/opaque-fill";
import { TakeoverController } from "../computer/takeover-fsm";
import { consumeApprovalRecord } from "../core/bot-approvals-store";
import { BotStore } from "../core/bot-store";
import { ActionTicketStore } from "../omnichannel/omnichannel-tickets";
import { decide as evaluateBotPolicy } from "../policy/policy-engine";
import {
  type ArtifactVault,
  type ArtifactVaultBlob,
  detectSecretLeaks,
} from "../receipts/receipt-validators";
import { BotRunRuntime, runInSavepointTx } from "../runtime/run-fsm";
import { BUILTIN_SCENARIO_PACKS } from "../scenarios/builtin-packs";
import {
  type ApprovalsPort,
  defaultP45SecretScanner,
  type EstopPort,
  type JailSpawnPort,
  type PolicyDecisionRequest,
  type PolicyPort,
  type SecretScanPort,
  type SkillTreeFsPort,
} from "../scenarios/scenario-ports";
import { ScenarioStore } from "../scenarios/scenario-store";
import { createFsSkillTreeReader } from "../scenarios/skill-tree-verify";
import { HandoffDispatch } from "../workflows/handoff-dispatch";
import {
  computeWorkflowDefinitionSha256,
  type WorkflowExecutionOutcome,
  WorkflowRunner,
} from "../workflows/workflow-runner";
import { WorkflowStore } from "../workflows/workflow-store";
import { syncParentWorkflowRunRow, type WorkflowHandoffDispatchEvent } from "./run-driver";

const SHA256_RE = /^[0-9a-f]{64}$/;

export function createDiskArtifactVault(homeDir: string): ArtifactVault &
  P45ArtifactVault & {
    put(content: Buffer | string): ArtifactVaultBlob;
  } {
  const baseDir = resolve(homeDir, "deliverables", "sha256");
  mkdirSync(baseDir, { recursive: true });

  const parseExpectedSha = (vaultRef: string): string | null => {
    const clean = vaultRef
      .trim()
      .replace(/^sha256:/, "")
      .toLowerCase();
    return SHA256_RE.test(clean) ? clean : null;
  };

  const put = (content: Buffer | string): ArtifactVaultBlob => {
    const bytes = Buffer.isBuffer(content) ? Buffer.from(content) : Buffer.from(content, "utf8");
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    const target = join(baseDir, sha256);
    if (!existsSync(target)) {
      const tmpPath = join(baseDir, `.tmp-${sha256}-${randomUUID()}`);
      try {
        writeFileSync(tmpPath, bytes, { mode: 0o600 });
        renameSync(tmpPath, target);
      } catch (err) {
        try {
          rmSync(tmpPath, { force: true });
        } catch {}
        throw err;
      }
    }
    return { vaultRef: `sha256:${sha256}`, bytes: Buffer.from(bytes), sha256 };
  };

  const get = (vaultRef: string): (ArtifactVaultBlob & P45ArtifactVaultBlob) | null => {
    const expectedSha = parseExpectedSha(vaultRef);
    if (!expectedSha) return null;
    const target = join(baseDir, expectedSha);
    if (!existsSync(target)) return null;
    const bytes = readFileSync(target);
    const sha256 = createHash("sha256").update(bytes).digest("hex");
    if (sha256 !== expectedSha) return null;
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
      if (!opts.insertTextIntoDom) {
        throw new Error("Opaque fill requires an active insertTextIntoDom executor");
      }
      const plainBuf = await vault.decrypt(params.credentialId, params.aad, params.aadBinding);
      try {
        params.onPlaintextForRedaction(Buffer.from(plainBuf));
        params.assertNotEstopped();
        await opts.insertTextIntoDom(params.backendNodeId, plainBuf);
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
            params.useId,
          ]),
          "utf8",
        )
        .digest("hex");
      const res = consumeApprovalRecord(opts.db, {
        approvalId: params.approvalId,
        botId: params.botId,
        runId: params.runId,
        actionClass: "credential_fill",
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

const AFTER_SEQ_RE = /--after-seq\s+(\d+)/;
const HEX_40_RE = /^[0-9a-f]{40}$/;
const ORIGIN_SEG_RE = /^[A-Za-z0-9_-]{1,64}$/;
const MAX_WATCH_EVENT_PAGES = 50;

function parseAfStartRunId(rawOutput: string): string {
  const extract = (obj: Record<string, unknown> | null): string => {
    if (!obj) return "";
    if (typeof obj.run === "string" && obj.run.length > 0) return obj.run;
    if (typeof obj.run_id === "string" && obj.run_id.length > 0) return obj.run_id;
    if (typeof obj.runId === "string" && obj.runId.length > 0) return obj.runId;
    return "";
  };
  const whole = extract(parseJsonObjectSafe(rawOutput));
  if (whole) return whole;
  for (const line of rawOutput.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed.startsWith("{")) continue;
    const found = extract(parseJsonObjectSafe(trimmed));
    if (found) return found;
  }
  return "";
}

function findRawRunDoneEventLine(rawOutput: string): string | null {
  let matchedLine: string | null = null;
  for (const rawLine of rawOutput.split(/\r?\n/)) {
    if (rawLine.trim().length === 0) continue;
    const obj = parseJsonObjectSafe(rawLine);
    if (!obj) continue;
    const tag =
      typeof obj.name === "string"
        ? obj.name
        : typeof obj.type === "string"
          ? obj.type
          : typeof obj.event === "string"
            ? obj.event
            : typeof obj.kind === "string"
              ? obj.kind
              : "";
    if (tag === "run.done") {
      matchedLine = rawLine;
    }
  }
  return matchedLine;
}

function readGitUnifiedDiff(params: {
  readonly cwd: string;
  readonly baseCommit: string;
  readonly headCommit: string;
}): string {
  if (!HEX_40_RE.test(params.baseCommit) || !HEX_40_RE.test(params.headCommit)) {
    return "";
  }
  try {
    return execFileSync(
      "git",
      [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "diff.external=",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        `${params.baseCommit}..${params.headCommit}`,
      ],
      {
        cwd: params.cwd,
        encoding: "utf8",
        maxBuffer: 16 * 1024 * 1024,
        timeout: 15_000,
      },
    );
  } catch {
    return "";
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

export type AfCommandBridge =
  | ((call: AfCommandBridgeCall) => Promise<AfCommandBridgeResult>)
  | {
      readonly af: (call: AfCommandBridgeCall) => Promise<AfCommandBridgeResult>;
    };

export function createRealAfControlBridgeAdapter(opts: {
  readonly invoker: AfCommandBridge;
  readonly resolveRepoPath: (repoId: string) => string;
  readonly resolveRunRepoId?: (afRunId: string) => string | undefined;
  readonly defaultComposition?: string;
  readonly readGitDiff?: (params: {
    readonly cwd: string;
    readonly baseCommit: string;
    readonly headCommit: string;
  }) => string;
}): {
  readonly controlBridge: ControlBridgePort;
  readonly tamperGate: TamperGatePort;
} {
  const runRepoByAfRunId = new Map<string, string>();
  const readDiff = opts.readGitDiff ?? readGitUnifiedDiff;
  const invokeAf = async (
    kind: "read" | "write",
    argv: readonly string[],
    cwd: string,
  ): Promise<AfCommandBridgeResult> => {
    const call: AfCommandBridgeCall = { kind, argv: [...argv], cwd, timeoutMs: 30_000 };
    return typeof opts.invoker === "function" ? opts.invoker(call) : opts.invoker.af(call);
  };

  const controlBridge: ControlBridgePort = {
    async submitRun(input): Promise<AfSubmitResult> {
      const cwd = opts.resolveRepoPath(input.repoId);
      const rawStep = input.stepId?.trim() ?? "";
      if (!ORIGIN_SEG_RE.test(rawStep)) {
        throw new Error(`Invalid or missing stepId for af --origin: "${rawStep}"`);
      }
      const origin = `bot:${rawStep}`;
      const combinedPrompt =
        input.acceptance.trim().length > 0
          ? `Task: ${input.task.trim()}\nAcceptance: ${input.acceptance.trim()}`
          : `Task: ${input.task.trim()}`;
      const startArgv = [
        "start",
        ...(opts.defaultComposition ? ["--composition", opts.defaultComposition] : []),
        "--request-id",
        input.requestId,
        "--origin",
        origin,
        combinedPrompt,
      ];
      const res = await invokeAf("write", startArgv, cwd);
      if (res.code !== 0) {
        throw new Error(`af start failed (exit=${String(res.code)}): ${res.stderr.trim()}`);
      }
      const afRunId = parseAfStartRunId(res.stdout);
      if (!afRunId) {
        throw new Error("af start did not return a run id");
      }
      runRepoByAfRunId.set(afRunId, input.repoId);
      return { afRunId };
    },

    async readRunStatus(afRunId: string): Promise<AfFreshStatusRead> {
      const mappedRepoId = runRepoByAfRunId.get(afRunId) ?? opts.resolveRunRepoId?.(afRunId);
      if (!mappedRepoId) {
        throw new Error(`Unknown repoId for afRunId "${afRunId}"`);
      }
      const cwd = opts.resolveRepoPath(mappedRepoId);

      const boardRes = await invokeAf("read", ["status", "--board", "--run", afRunId], cwd);
      if (boardRes.code !== 0) {
        throw new Error(`af status --board failed (exit=${String(boardRes.code)})`);
      }
      const board = parseJsonObjectSafe(boardRes.stdout);
      const boardProject =
        board && typeof board.project === "object" && board.project !== null
          ? (board.project as Record<string, unknown>)
          : null;
      const boardProjectId = typeof boardProject?.id === "string" ? boardProject.id : "";
      const boardRuns = Array.isArray(board?.runs)
        ? (board.runs as Array<Record<string, unknown>>)
        : [];
      const primaryRun = boardRuns[0];
      const boardMatchesRun =
        boardProjectId === mappedRepoId &&
        typeof primaryRun?.run === "string" &&
        primaryRun.run === afRunId;
      if (!boardMatchesRun) {
        throw new Error(
          `af status --board mismatch: expected project=${mappedRepoId} run=${afRunId}`,
        );
      }
      const desiredRaw = typeof primaryRun?.desired === "string" ? primaryRun.desired : "running";
      const state: AfFreshStatusRead["state"] =
        desiredRaw === "done"
          ? "done"
          : desiredRaw === "aborted" || desiredRaw === "cancelled"
            ? "cancelled"
            : desiredRaw === "failed"
              ? "failed"
              : desiredRaw === "needs_you"
                ? "needs_you"
                : "running";

      if (state !== "done") {
        return {
          afRunId,
          repoId: boardProjectId,
          fresh: boardMatchesRun,
          state,
        };
      }

      const summaryRes = await invokeAf("read", ["status", "--run", afRunId, "--summary"], cwd);
      if (summaryRes.code !== 0) {
        throw new Error(`af status --summary failed (exit=${String(summaryRes.code)})`);
      }
      const summaryEnvelope = parseJsonObjectSafe(summaryRes.stdout) ?? {};
      const summaryObj =
        typeof summaryEnvelope.summary === "object" &&
        summaryEnvelope.summary !== null &&
        !Array.isArray(summaryEnvelope.summary)
          ? (summaryEnvelope.summary as Record<string, unknown>)
          : null;
      if (summaryObj && (typeof summaryObj.run !== "string" || summaryObj.run !== afRunId)) {
        throw new Error(
          `af status --summary run mismatch: expected=${afRunId} got=${String(summaryObj.run)}`,
        );
      }
      const rawBaseOid =
        typeof summaryObj?.base_oid === "string" ? summaryObj.base_oid.trim().toLowerCase() : "";
      const baseCommit = HEX_40_RE.test(rawBaseOid) ? rawBaseOid : undefined;
      const rawSha = typeof summaryObj?.sha === "string" ? summaryObj.sha.trim().toLowerCase() : "";
      const headCommitSha = HEX_40_RE.test(rawSha) ? rawSha : undefined;
      const verifyArr = Array.isArray(summaryObj?.verify) ? summaryObj.verify : null;
      const scopeExecOutputSha256 = verifyArr
        ? createHash("sha256").update(JSON.stringify(verifyArr), "utf8").digest("hex")
        : "";

      let runDoneEventSha256: string | undefined;
      let eventsComplete = state !== "done";
      if (state === "done") {
        let afterSeq: number | undefined;
        let rawRunDoneLine: string | null = null;
        for (let page = 0; page < MAX_WATCH_EVENT_PAGES; page += 1) {
          const watchArgv = [
            "status",
            "--run",
            afRunId,
            "--watch",
            "--events",
            ...(afterSeq !== undefined ? ["--after-seq", String(afterSeq)] : []),
          ];
          const eventsRes = await invokeAf("read", watchArgv, cwd);
          const foundLine = findRawRunDoneEventLine(eventsRes.stdout);
          if (foundLine !== null) {
            rawRunDoneLine = foundLine;
          }
          if (eventsRes.code === 0) {
            eventsComplete = true;
            break;
          }
          if (eventsRes.code === 1) {
            const match = AFTER_SEQ_RE.exec(eventsRes.stderr);
            const nextSeq = match?.[1] ? Number(match[1]) : Number.NaN;
            if (
              Number.isSafeInteger(nextSeq) &&
              nextSeq >= 0 &&
              (afterSeq === undefined || nextSeq > afterSeq)
            ) {
              afterSeq = nextSeq;
              continue;
            }
          }
          eventsComplete = false;
          break;
        }
        if (eventsComplete && rawRunDoneLine !== null) {
          runDoneEventSha256 = createHash("sha256").update(rawRunDoneLine, "utf8").digest("hex");
        }
      }

      const inlineDiffSnapshot =
        typeof summaryObj?.diff_snapshot === "string"
          ? summaryObj.diff_snapshot
          : typeof summaryEnvelope.diff_snapshot === "string"
            ? summaryEnvelope.diff_snapshot
            : "";
      const diffSnapshot =
        inlineDiffSnapshot.trim().length > 0
          ? inlineDiffSnapshot
          : baseCommit && headCommitSha
            ? readDiff({ cwd, baseCommit, headCommit: headCommitSha })
            : "";
      const changedPathsObj =
        summaryObj &&
        typeof summaryObj.changed_paths === "object" &&
        summaryObj.changed_paths !== null &&
        !Array.isArray(summaryObj.changed_paths)
          ? (summaryObj.changed_paths as Record<string, unknown>)
          : null;
      const changedCount =
        typeof changedPathsObj?.n === "number" && Number.isFinite(changedPathsObj.n)
          ? changedPathsObj.n
          : null;
      const diffSummary =
        typeof summaryObj?.diff_summary === "string"
          ? summaryObj.diff_summary
          : typeof summaryEnvelope.diff_summary === "string"
            ? summaryEnvelope.diff_summary
            : changedCount !== null
              ? `${changedCount} file(s) changed`
              : verifyArr
                ? `${verifyArr.length} verify entry(s)`
                : "";

      return {
        afRunId,
        repoId: boardProjectId,
        fresh: boardMatchesRun && summaryRes.code === 0 && eventsComplete,
        state,
        baseCommit,
        headCommitSha,
        runDoneEventSha256,
        diffSnapshot,
        evidence: {
          diffSummary,
          scopeExecOutputSha256,
        },
      };
    },
  };

  const tamperGate: TamperGatePort = {
    async evaluate(input) {
      if (!input.baseCommit || !HEX_40_RE.test(input.baseCommit)) {
        return {
          passed: false,
          baseCommit: "",
          headCommit: input.headCommit,
          ruleVersion: "v1",
          resultSha256: "",
          reasons: ["missing_base_commit"],
        };
      }
      const verdict = evaluateTestTamperGate({
        unifiedDiff: input.diffSnapshot,
        baseCommit: input.baseCommit,
        headCommit: input.headCommit,
      });
      return {
        passed: verdict.passed,
        baseCommit: verdict.baseCommit ?? "",
        headCommit: verdict.headCommit ?? input.headCommit,
        ruleVersion: verdict.ruleVersion,
        resultSha256: verdict.resultSha256,
        reasons: verdict.violations.map((v) => `${v.ruleId}:${v.file}`),
      };
    },
  };

  return { controlBridge, tamperGate };
}

export interface ToolGrantsPort {
  isToolGranted(botId: string, toolName: string): boolean;
}

export function createDbToolGrantsPort(db: DatabaseSync): ToolGrantsPort {
  return {
    isToolGranted(botId: string, toolName: string): boolean {
      const group = (toolName.includes(".") ? toolName.split(".")[0] : toolName) ?? toolName;
      try {
        const cap = db
          .prepare(
            "SELECT 1 AS hit FROM bot_capabilities WHERE bot_id = ? AND capability IN (?, ?) LIMIT 1",
          )
          .get(botId, toolName, group);
        if (cap) return true;
        const conn = db
          .prepare(
            "SELECT 1 AS hit FROM bot_connections WHERE bot_id = ? AND connector_id IN (?, ?) LIMIT 1",
          )
          .get(botId, toolName, group);
        return Boolean(conn);
      } catch {
        return false;
      }
    },
  };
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
  readonly skillTreeFs: SkillTreeFsPort;
  readonly toolGrants: ToolGrantsPort;
} {
  const botStore = new BotStore(opts.db, { skipSchemaInit: true });
  const vault = createDiskArtifactVault(opts.homeDir);
  const skillTreeFs = createFsSkillTreeReader(join(opts.homeDir, "bots"));
  const toolGrants = createDbToolGrantsPort(opts.db);

  const approvals: ApprovalsPort = {
    consume(req) {
      const res = consumeApprovalRecord(opts.db, {
        approvalId: req.approvalId,
        botId: req.botId,
        runId: req.runId,
        actionClass: req.actionClass,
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

  return { approvals, policy, secrets, estop, vault, skillTreeFs, toolGrants };
}

export async function scanBotWorkspaceNestedRepos(
  runners: RunnerRouter,
  params: {
    readonly workspaceRoot: string;
    readonly forbiddenCodingRoots?: readonly string[];
    readonly maxDepth?: number;
  },
): Promise<RunnerCommandResult<"botWorkspace.scanNestedRepos">> {
  return runners.home().request({
    name: "botWorkspace.scanNestedRepos",
    workspaceRoot: params.workspaceRoot,
    forbiddenCodingRoots: params.forbiddenCodingRoots
      ? [...params.forbiddenCodingRoots]
      : undefined,
    maxDepth: params.maxDepth,
  });
}

const FORBIDDEN_SCRATCH_SEGMENTS = new Set([".git", ".agent-flow", "agent-flow", ".."]);
const SAFE_BOT_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const SAFE_WORKFLOW_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;
const SAFE_SCRIPT_EXT_RE = /^\.[A-Za-z0-9]{1,8}$/;
const MAX_WORKFLOW_DEF_BYTES = 512 * 1024;

function escapeSeatbeltString(raw: string): string {
  return raw.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

function collectSensitiveDarwinReadPaths(homeDir?: string): string[] {
  const denied = new Set<string>();
  const addWithReal = (target: string) => {
    const resolved = resolve(target);
    denied.add(resolved);
    try {
      denied.add(realpathSync(resolved));
    } catch {}
  };
  const osHome = homedir();
  const osHomes = new Set<string>([resolve(osHome)]);
  try {
    osHomes.add(realpathSync(osHome));
  } catch {}
  const sensitiveRelPaths = [
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
    ".docker",
    ".config",
    ".npmrc",
    ".netrc",
    ".git-credentials",
    ".codeden",
    ".env",
    "Documents",
    "Desktop",
    "Downloads",
    join("Library", "Keychains"),
    join("Library", "Application Support"),
    join("Library", "Cookies"),
    join("Library", "Preferences"),
    join("Library", "Containers"),
  ];
  for (const base of osHomes) {
    for (const rel of sensitiveRelPaths) {
      addWithReal(join(base, rel));
    }
  }
  if (homeDir) {
    addWithReal(homeDir);
  }
  return [...denied];
}

function buildDarwinNetworkDeniedProfile(
  canonicalCwd: string,
  canonicalStageDir: string,
  homeDir?: string,
): string {
  const escapedCwd = escapeSeatbeltString(canonicalCwd);
  const escapedStage = escapeSeatbeltString(canonicalStageDir);
  const denyRules = collectSensitiveDarwinReadPaths(homeDir)
    .map((p) => `(deny file-read* (subpath "${escapeSeatbeltString(p)}"))`)
    .join("");
  return [
    "(version 1)",
    "(deny default)",
    "(deny network*)",
    "(allow process-exec)",
    "(allow process-fork)",
    "(allow sysctl-read)",
    "(allow mach-lookup)",
    "(allow file-read*)",
    denyRules,
    `(allow file-read* (subpath "${escapedCwd}") (subpath "${escapedStage}"))`,
    `(deny file-read* (regex #"/\\.git(/|$)" #"/\\.agent-flow(/|$)" #"/agent-flow(/|$)"))`,
    `(allow file-write* (subpath "${escapedCwd}") (literal "/dev/null"))`,
    `(deny file-write* (regex #"/\\.git(/|$)" #"/\\.agent-flow(/|$)" #"/agent-flow(/|$)"))`,
  ].join("");
}

function resolveStagedExecCommand(
  reqFile: string,
  scriptBytes: Buffer,
  stagedScriptPath: string,
  argv: readonly string[],
): string[] {
  const hasShebang = scriptBytes.length >= 2 && scriptBytes[0] === 0x23 && scriptBytes[1] === 0x21;
  if (hasShebang) {
    return [stagedScriptPath, ...argv];
  }
  const ext = extname(basename(reqFile)).toLowerCase();
  if (ext === ".py") {
    return ["/usr/bin/env", "python3", stagedScriptPath, ...argv];
  }
  if (ext === ".js" || ext === ".mjs" || ext === ".cjs") {
    return [process.execPath, stagedScriptPath, ...argv];
  }
  return ["/bin/sh", stagedScriptPath, ...argv];
}

function resolveConfinedScratchPath(homeDir: string, botId: string, relPath: string): string {
  if (!SAFE_BOT_ID_RE.test(botId)) {
    throw new Error(`Invalid botId for scratch access: ${botId}`);
  }
  if (relPath.startsWith("/") || relPath.includes("\\") || relPath.includes("\0")) {
    throw new Error("E_SCRATCH_UNSAFE_PATH");
  }
  const segments = relPath.split("/").filter((seg) => seg.length > 0);
  if (segments.length === 0) {
    throw new Error("E_SCRATCH_UNSAFE_PATH");
  }
  for (const seg of segments) {
    if (FORBIDDEN_SCRATCH_SEGMENTS.has(seg.toLowerCase())) {
      throw new Error("E_SCRATCH_FORBIDDEN_SEGMENT");
    }
  }
  const root = resolve(homeDir, "bots", botId, "scratch");
  mkdirSync(root, { recursive: true });
  const canonicalRoot = realpathSync(root);
  const candidate = resolve(canonicalRoot, ...segments);
  const rel = relative(canonicalRoot, candidate);
  if (rel.startsWith("..") || rel.includes("..")) {
    throw new Error("E_SCRATCH_ESCAPE");
  }
  return candidate;
}

export function createProcessJailSpawnPort(opts: {
  readonly vault: ReturnType<typeof createDiskArtifactVault>;
  readonly homeDir?: string;
}): JailSpawnPort {
  return {
    async run(req) {
      if (req.networkAccess !== "none") {
        return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
      }
      const expectedSha = req.scriptSha256.toLowerCase();
      const actualSha = createHash("sha256").update(req.scriptBytes).digest("hex");
      if (actualSha !== expectedSha) {
        return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
      }
      mkdirSync(req.cwd, { recursive: true });
      const canonicalCwd = realpathSync(req.cwd);
      const stageDirRaw = mkdtempSync(join(tmpdir(), "af-jail-stage-"));
      const canonicalStageDir = realpathSync(stageDirRaw);
      const rawExt = extname(basename(req.file)).toLowerCase();
      const safeExt = SAFE_SCRIPT_EXT_RE.test(rawExt) ? rawExt : ".sh";
      const stagedScriptPath = join(canonicalStageDir, `script-${randomUUID()}${safeExt}`);

      try {
        writeFileSync(stagedScriptPath, req.scriptBytes, { mode: 0o500 });
        const stagedBytes = readFileSync(stagedScriptPath);
        const stagedSha = createHash("sha256").update(stagedBytes).digest("hex");
        if (stagedSha !== expectedSha) {
          return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
        }
        const execCmd = resolveStagedExecCommand(req.file, stagedBytes, stagedScriptPath, req.argv);

        let bin: string;
        let spawnArgs: string[];
        if (process.platform === "darwin" && existsSync("/usr/bin/sandbox-exec")) {
          bin = "/usr/bin/sandbox-exec";
          spawnArgs = [
            "-p",
            buildDarwinNetworkDeniedProfile(canonicalCwd, canonicalStageDir, opts.homeDir),
            ...execCmd,
          ];
        } else if (process.platform === "linux" && existsSync("/usr/bin/bwrap")) {
          bin = "/usr/bin/bwrap";
          spawnArgs = [
            "--die-with-parent",
            "--unshare-pid",
            "--unshare-net",
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind",
            "/bin",
            "/bin",
            "--ro-bind",
            "/lib",
            "/lib",
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            "--ro-bind-try",
            "/etc",
            "/etc",
            "--ro-bind-try",
            "/opt",
            "/opt",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/home",
            "--tmpfs",
            "/root",
            "--ro-bind",
            canonicalStageDir,
            canonicalStageDir,
            "--bind",
            canonicalCwd,
            canonicalCwd,
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--chdir",
            canonicalCwd,
            "--",
            ...execCmd,
          ];
        } else {
          return { exitCode: 126, stdoutRef: "", closed: true, timedOut: false };
        }

        const maxBytes = Math.max(1, req.maxOutputBytes);
        const timeoutMs = Math.max(50, req.timeoutMs);

        return await new Promise((resolveRun) => {
          const child = spawn(bin, spawnArgs, {
            cwd: canonicalCwd,
            env: { ...req.env },
            shell: false,
            detached: true,
            stdio: ["ignore", "pipe", "pipe"],
          });
          const chunks: Buffer[] = [];
          let totalBytes = 0;
          let timedOut = false;
          let settled = false;
          let forceResolveTimer: ReturnType<typeof setTimeout> | null = null;

          const killProcessTree = (destroyStreams: boolean) => {
            if (typeof child.pid === "number" && child.pid > 0) {
              try {
                process.kill(-child.pid, "SIGKILL");
              } catch {}
            }
            try {
              child.kill("SIGKILL");
            } catch {}
            if (destroyStreams) {
              try {
                child.stdout?.destroy();
              } catch {}
              try {
                child.stderr?.destroy();
              } catch {}
            }
          };

          const appendChunk = (chunk: Buffer) => {
            if (totalBytes >= maxBytes) return;
            const remaining = maxBytes - totalBytes;
            const slice = chunk.length > remaining ? chunk.subarray(0, remaining) : chunk;
            chunks.push(Buffer.from(slice));
            totalBytes += slice.length;
          };

          child.stdout?.on("data", (d: Buffer) => appendChunk(d));
          child.stderr?.on("data", (d: Buffer) => appendChunk(d));
          child.stdout?.on("error", () => undefined);
          child.stderr?.on("error", () => undefined);

          const finish = (exitCode: number | null) => {
            if (settled) return;
            settled = true;
            clearTimeout(timer);
            if (forceResolveTimer) {
              clearTimeout(forceResolveTimer);
              forceResolveTimer = null;
            }
            killProcessTree(false);
            const combined = Buffer.concat(chunks);
            const stored = opts.vault.put(combined);
            resolveRun({
              exitCode,
              stdoutRef: stored.vaultRef,
              closed: true,
              timedOut,
            });
          };

          const timer = setTimeout(() => {
            timedOut = true;
            killProcessTree(true);
            forceResolveTimer = setTimeout(() => finish(null), 100);
            forceResolveTimer.unref();
          }, timeoutMs);

          child.on("error", () => finish(127));
          child.on("close", (code) => finish(code));
        });
      } finally {
        rmSync(canonicalStageDir, { recursive: true, force: true });
      }
    },
  };
}

function parseVerifiedWorkflowDefinition(
  candidate: unknown,
  expectedWorkflowId: string,
  expectedBotId?: string,
  expectedSha256?: string,
): WorkflowDefinition | null {
  const parsed = WorkflowDefinitionSchema.safeParse(candidate);
  if (!parsed.success) return null;
  if (parsed.data.workflowId !== expectedWorkflowId) return null;
  if (expectedBotId && parsed.data.botId !== expectedBotId) return null;
  if (expectedSha256 && computeWorkflowDefinitionSha256(parsed.data) !== expectedSha256) {
    return null;
  }
  return parsed.data;
}

function readConfinedWorkflowFile(
  rootDir: string,
  fileName: string,
  expectedWorkflowId: string,
  expectedBotId?: string,
  expectedSha256?: string,
): WorkflowDefinition | null {
  if (!existsSync(rootDir)) return null;
  let canonicalRoot: string;
  try {
    canonicalRoot = realpathSync(rootDir);
  } catch {
    return null;
  }
  const target = resolve(canonicalRoot, fileName);
  if (!existsSync(target)) return null;
  try {
    const lst = lstatSync(target);
    if (!lst.isFile() || lst.isSymbolicLink() || lst.size > MAX_WORKFLOW_DEF_BYTES) {
      return null;
    }
    const realTarget = realpathSync(target);
    if (!realTarget.startsWith(`${canonicalRoot}${sep}`)) {
      return null;
    }
    const raw = JSON.parse(readFileSync(realTarget, "utf8")) as unknown;
    return parseVerifiedWorkflowDefinition(raw, expectedWorkflowId, expectedBotId, expectedSha256);
  } catch {
    return null;
  }
}

export function createWorkflowDefinitionResolver(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
}): (workflowId: string) => WorkflowDefinition | null {
  return (workflowId: string): WorkflowDefinition | null => {
    if (!SAFE_WORKFLOW_ID_RE.test(workflowId)) {
      return null;
    }
    let row:
      | {
          readonly bot_id?: string;
          readonly definition_sha256?: string;
          readonly definition_version?: number;
        }
      | undefined;
    try {
      row = opts.db
        .prepare(
          `SELECT bot_id, definition_sha256, definition_version
           FROM workflow_runs
           WHERE workflow_id = ? AND status = 'PENDING' AND workflow_run_id NOT LIKE '%:exec'
           ORDER BY created_at ASC
           LIMIT 1`,
        )
        .get(workflowId) as
        | {
            readonly bot_id?: string;
            readonly definition_sha256?: string;
            readonly definition_version?: number;
          }
        | undefined;
      if (!row) {
        row = opts.db
          .prepare(
            `SELECT bot_id, definition_sha256, definition_version
             FROM workflow_runs
             WHERE workflow_id = ?
             ORDER BY created_at DESC
             LIMIT 1`,
          )
          .get(workflowId) as
          | {
              readonly bot_id?: string;
              readonly definition_sha256?: string;
              readonly definition_version?: number;
            }
          | undefined;
      }
    } catch {
      row = undefined;
    }

    const expectedBotId =
      typeof row?.bot_id === "string" && SAFE_BOT_ID_RE.test(row.bot_id) ? row.bot_id : undefined;
    const expectedSha256 =
      typeof row?.definition_sha256 === "string" && SHA256_RE.test(row.definition_sha256)
        ? row.definition_sha256
        : undefined;
    const fileName = `${workflowId}.json`;

    if (expectedBotId) {
      const botScoped = readConfinedWorkflowFile(
        resolve(opts.homeDir, "bots", expectedBotId, "workflows"),
        fileName,
        workflowId,
        expectedBotId,
        expectedSha256,
      );
      if (botScoped) return botScoped;
    }

    const deskScoped = readConfinedWorkflowFile(
      resolve(opts.homeDir, "workflows"),
      fileName,
      workflowId,
      expectedBotId,
      expectedSha256,
    );
    if (deskScoped) return deskScoped;

    if (expectedBotId) {
      const candidatePacks = [...BUILTIN_SCENARIO_PACKS];
      try {
        const storedPacks = new ScenarioStore(opts.db, { skipSchemaInit: true }).listPacks();
        for (const stored of storedPacks) {
          candidatePacks.push(stored.pack);
        }
      } catch {}
      for (const pack of candidatePacks) {
        for (const routine of pack.routines) {
          const directId = `${pack.packId}:${routine.routineId}`;
          const builtinId = `builtin:${pack.packId}:${routine.routineId}`;
          if (workflowId !== directId && workflowId !== builtinId) {
            continue;
          }
          const synthesized = parseVerifiedWorkflowDefinition(
            {
              workflowId,
              version: pack.packVersion,
              botId: expectedBotId,
              steps: [
                {
                  kind: "check",
                  stepName: "routine_ready",
                  predicate: { stateKey: "trigger", op: "non_empty" },
                  outputKey: "ready",
                },
                {
                  kind: "ai",
                  stepName: routine.routineId,
                  goalPrompt: routine.promptMd,
                  inputStateKeys: ["trigger"],
                  outputKey: "result",
                  deadlineMs: 300_000,
                },
              ],
            },
            workflowId,
            expectedBotId,
            expectedSha256,
          );
          if (synthesized) return synthesized;
        }
      }
    }

    return null;
  };
}

const WORKFLOW_INTERNAL_REGISTERED_TOOLS = [
  { tool: "workflow.handoff.ai", class: "read_remote" as const, reversible: true },
  { tool: "workflow.handoff.review", class: "read_remote" as const, reversible: true },
  { tool: "workflow.handoff.ask_owner", class: "read_local" as const, reversible: true },
  { tool: "workflow.handoff.delegate_af", class: "af_delegate" as const, reversible: false },
  { tool: "workflow.file.read", class: "read_local" as const, reversible: true },
  { tool: "workflow.file.write", class: "draft_local" as const, reversible: true },
  { tool: "workflow.connector.read", class: "read_remote" as const, reversible: true },
  { tool: "workflow.code.exec", class: "draft_local" as const, reversible: true },
] as const;

export function createProductionWorkflowRunner(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
  readonly policy: PolicyPort;
  readonly jail: JailSpawnPort;
  readonly vault: ReturnType<typeof createDiskArtifactVault>;
}): WorkflowRunner {
  const store = new WorkflowStore(opts.db);
  const handoffs = new HandoffDispatch(opts.db);
  const botStore = new BotStore(opts.db, { skipSchemaInit: true });
  return new WorkflowRunner({
    store,
    handoffs,
    policy: {
      decide: (req) => {
        try {
          const clampedCeiling =
            req.authorityCeiling <= 0
              ? 0
              : req.authorityCeiling === 1
                ? 1
                : req.authorityCeiling === 2
                  ? 2
                  : 3;
          const snapshot = botStore.buildPolicySnapshot(req.botId, {
            chainAuthorityCeiling: clampedCeiling,
            registeredTools: [...WORKFLOW_INTERNAL_REGISTERED_TOOLS],
          });
          const decision = evaluateBotPolicy(
            {
              actionId: `${req.runId}:${req.tool}:${req.actionClass}`,
              botId: req.botId,
              runId: req.runId,
              chainId: req.runId,
              tool: req.tool,
              class: req.actionClass as P45ActionClass,
              reversible: req.reversible,
              target: { kind: "path", value: req.target },
              payloadSha256: req.payloadSha256,
              taint: req.taint === 1,
              policyEpoch: snapshot.policyEpoch,
            },
            snapshot,
          );
          if (decision.kind === "allow") return { kind: "allow", rule: decision.rule };
          if (decision.kind === "ask") return { kind: "ask", rule: decision.rule };
          return { kind: "deny", rule: decision.rule };
        } catch {
          const res = opts.policy.decide({
            botId: req.botId,
            runId: req.runId,
            actionClass: req.actionClass,
            target: req.target,
            payloadSha256: req.payloadSha256,
            taint: req.taint,
            policyEpoch: req.policyEpoch,
          });
          if (res.verdict === "allow") return { kind: "allow", rule: "p45_policy_allow" };
          if (res.verdict === "ask") return { kind: "ask", rule: res.reason };
          return { kind: "deny", rule: res.reason };
        }
      },
    },
    files: {
      readFile: (botId, relPath) => {
        const target = resolveConfinedScratchPath(opts.homeDir, botId, relPath);
        return readFileSync(target, "utf8");
      },
      writeFile: (botId, relPath, content) => {
        const target = resolveConfinedScratchPath(opts.homeDir, botId, relPath);
        mkdirSync(dirname(target), { recursive: true });
        writeFileSync(target, content, "utf8");
      },
    },
    connectors: {
      isVerifiedReadOnly: (botId, connectorId) => {
        try {
          const row = opts.db
            .prepare(
              "SELECT verified_read_only FROM bot_connections WHERE bot_id = ? AND connector_id = ? LIMIT 1",
            )
            .get(botId, connectorId) as { verified_read_only?: number } | undefined;
          return row?.verified_read_only === 1;
        } catch {
          return false;
        }
      },
      read: () => {
        throw new Error("E_CONNECTOR_UNBOUND");
      },
    },
    codeExec: {
      run: async (input) => {
        const cwd = resolveConfinedScratchPath(opts.homeDir, input.botId, input.scratchSubdir);
        mkdirSync(cwd, { recursive: true });
        const script = Buffer.from('#!/bin/sh\nexec "$@"\n', "utf8");
        const scriptSha256 = createHash("sha256").update(script).digest("hex");
        const res = await opts.jail.run({
          file: "scripts/workflow-exec.sh",
          scriptBytes: script,
          scriptSha256,
          argv: [input.command, ...input.args],
          env: { PATH: "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin" },
          cwd,
          networkAccess: "none",
          timeoutMs: 15_000,
          maxOutputBytes: 64 * 1024,
        });
        const blob = res.stdoutRef ? opts.vault.get(res.stdoutRef) : null;
        return {
          exitCode: res.exitCode ?? 1,
          stdout: blob ? blob.bytes.toString("utf8") : "",
        };
      },
    },
    allowedCodeCommands: new Set(["jq", "python3", "node"]),
  });
}

export type SanitizedWorkflowExecutionOutcome = Omit<WorkflowExecutionOutcome, "pendingHandoff"> & {
  readonly pendingHandoff?: Omit<
    NonNullable<WorkflowExecutionOutcome["pendingHandoff"]>,
    "rawToken"
  >;
};

export interface WorkflowHandoffConsumer {
  readonly onHandoffDispatched: (event: WorkflowHandoffDispatchEvent) => void;
  readonly listPendingHandoffs: () => ReadonlyArray<Omit<WorkflowHandoffDispatchEvent, "rawToken">>;
  readonly completeHandoff: (input: {
    readonly handoffId: string;
    readonly output: unknown;
    readonly nowMs?: number;
  }) => Promise<SanitizedWorkflowExecutionOutcome>;
  readonly voidAllPending: () => void;
}

export function createWorkflowHandoffConsumer(opts: {
  readonly db: DatabaseSync;
  readonly workflowRunner: WorkflowRunner;
  readonly resolveWorkflowDefinition: (workflowId: string) => WorkflowDefinition | null;
  readonly estop?: EstopPort;
  readonly maxRetained?: number;
}): WorkflowHandoffConsumer {
  const handoffs = new HandoffDispatch(opts.db);
  const maxRetained = Math.max(1, opts.maxRetained ?? 256);
  const pending = new Map<string, WorkflowHandoffDispatchEvent & { readonly rawToken: string }>();

  const isEstopped = (): boolean => {
    if (opts.estop) return opts.estop.isEstopped();
    try {
      const row = opts.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
        | { value?: string }
        | undefined;
      return row !== undefined && row.value !== "0";
    } catch {
      return true;
    }
  };

  const retain = (event: WorkflowHandoffDispatchEvent): void => {
    if (!event.rawToken || isEstopped()) return;
    if (pending.size >= maxRetained) {
      const oldestKey = pending.keys().next().value;
      if (oldestKey !== undefined) {
        pending.delete(oldestKey);
      }
    }
    pending.set(event.handoffId, { ...event, rawToken: event.rawToken });
  };

  return {
    onHandoffDispatched: retain,
    listPendingHandoffs: () =>
      Array.from(pending.values(), ({ rawToken: _omit, ...summary }) => summary),
    completeHandoff: async (input) => {
      if (isEstopped()) {
        throw new Error("E_ESTOP_ACTIVE");
      }
      const entry = pending.get(input.handoffId);
      if (!entry) {
        throw new Error("E_HANDOFF_TOKEN_UNAVAILABLE");
      }
      const nowMs = input.nowMs ?? Date.now();
      const runRow = opts.db
        .prepare("SELECT workflow_id FROM workflow_runs WHERE workflow_run_id = ?")
        .get(entry.workflowRunId) as { workflow_id?: string } | undefined;
      if (!runRow?.workflow_id) {
        throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
      }
      const definition = opts.resolveWorkflowDefinition(runRow.workflow_id);
      if (!definition) {
        throw new Error("E_WORKFLOW_DEFINITION_NOT_FOUND");
      }
      const outcome = await opts.workflowRunner.resumeAfterHandoff({
        workflowRunId: entry.workflowRunId,
        definition,
        handoffId: entry.handoffId,
        generation: entry.generation,
        rawToken: entry.rawToken,
        output: input.output,
        nowMs,
      });
      pending.delete(input.handoffId);
      const parentWorkflowRunId =
        entry.parentWorkflowRunId ??
        (entry.workflowRunId.endsWith(":exec")
          ? entry.workflowRunId.slice(0, -":exec".length)
          : undefined);
      if (parentWorkflowRunId) {
        syncParentWorkflowRunRow(opts.db, parentWorkflowRunId, outcome.run);
      }
      if (outcome.pendingHandoff && !isEstopped()) {
        handoffs.dispatchHandoff(
          outcome.pendingHandoff.handoffId,
          outcome.pendingHandoff.generation,
          nowMs,
        );
        retain({
          handoffId: outcome.pendingHandoff.handoffId,
          workflowRunId: outcome.run.workflowRunId,
          parentWorkflowRunId,
          stepIndex: outcome.run.currentStepIndex,
          generation: outcome.pendingHandoff.generation,
          kind: outcome.pendingHandoff.kind,
          rawToken: outcome.pendingHandoff.rawToken,
        });
      }
      if (!outcome.pendingHandoff) {
        return {
          run: outcome.run,
          totalLlmCalls: outcome.totalLlmCalls,
          ...(outcome.failureCode !== undefined ? { failureCode: outcome.failureCode } : {}),
        };
      }
      const { rawToken: _omitRawToken, ...sanitizedHandoff } = outcome.pendingHandoff;
      return {
        run: outcome.run,
        totalLlmCalls: outcome.totalLlmCalls,
        pendingHandoff: sanitizedHandoff,
        ...(outcome.failureCode !== undefined ? { failureCode: outcome.failureCode } : {}),
      };
    },
    voidAllPending: () => {
      pending.clear();
    },
  };
}

export interface EngageBotPlatformEstopResult {
  readonly estopEpoch: number;
  readonly bumpedBots: number;
  readonly voidedApprovals: number;
  readonly voidedInstallApprovals: number;
  readonly estoppedRuns: number;
  readonly updatedSteps: number;
}

function hasSqliteTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

export function engageBotPlatformEstop(opts: {
  readonly db: DatabaseSync;
  readonly botPlatform: Pick<
    BotPlatformWiring,
    "delegationManager" | "takeover" | "ticketStore" | "handoffConsumer"
  >;
  readonly nowMs?: number;
}): EngageBotPlatformEstopResult {
  const nowMs = opts.nowMs ?? Date.now();
  const db = opts.db;
  return runInSavepointTx(db, () => {
    const estopStore = new SqliteEstopStore(db, { now: () => nowMs });
    let beforeEpoch = 0;
    try {
      beforeEpoch = estopStore.readEstopState().estopEpoch;
    } catch {
      beforeEpoch = 0;
    }
    if (opts.botPlatform.delegationManager) {
      opts.botPlatform.delegationManager.estop();
    }
    const afterState = estopStore.readEstopState();
    const targetEpoch = Math.max(afterState.estopEpoch, beforeEpoch + 1);
    if (!afterState.estopped || afterState.estopEpoch < targetEpoch) {
      estopStore.writeEstopState({ estopped: true, estopEpoch: targetEpoch });
    }
    const verifiedState = estopStore.readEstopState();
    if (!verifiedState.estopped || verifiedState.estopEpoch < 1) {
      throw new Error("E_ESTOP_PERSIST_FAILED");
    }
    const estopEpoch = verifiedState.estopEpoch;

    let bumpedBots = 0;
    if (hasSqliteTable(db, "bots")) {
      const res = db
        .prepare(
          "UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ? WHERE state != 'archived'",
        )
        .run(nowMs);
      bumpedBots = Number(res.changes);
    }

    let voidedApprovals = 0;
    if (hasSqliteTable(db, "bot_approvals")) {
      const res = db
        .prepare("UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')")
        .run();
      voidedApprovals = Number(res.changes);
    }

    let voidedInstallApprovals = 0;
    if (hasSqliteTable(db, "owner_install_approvals")) {
      const res = db
        .prepare(
          "UPDATE owner_install_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
        )
        .run();
      voidedInstallApprovals = Number(res.changes);
    }

    let updatedSteps = 0;
    if (hasSqliteTable(db, "bot_run_steps") && hasSqliteTable(db, "bot_runs")) {
      const res = db
        .prepare(
          `UPDATE bot_run_steps
              SET state = CASE WHEN side_effect = 1 THEN 'uncertain' ELSE 'failed' END,
                  ended_at = ?
            WHERE state = 'executing'
              AND run_id IN (
                SELECT run_id FROM bot_runs
                 WHERE state NOT IN ('QUIET_SKIP','DONE','FAILED','CANCELLED','ESTOPPED')
              )`,
        )
        .run(nowMs);
      updatedSteps = Number(res.changes);
    }

    let estoppedRuns = 0;
    if (hasSqliteTable(db, "bot_runs")) {
      const res = db
        .prepare(
          `UPDATE bot_runs
              SET state = 'ESTOPPED', updated_at = ?, finished_at = ?
            WHERE state NOT IN ('QUIET_SKIP','DONE','FAILED','CANCELLED','ESTOPPED')`,
        )
        .run(nowMs, nowMs);
      estoppedRuns = Number(res.changes);
    }

    if (opts.botPlatform.takeover.getState() !== "ESTOPPED") {
      opts.botPlatform.takeover.estop();
    }
    opts.botPlatform.ticketStore.voidAllPending();
    opts.botPlatform.handoffConsumer.voidAllPending();

    return {
      estopEpoch,
      bumpedBots,
      voidedApprovals,
      voidedInstallApprovals,
      estoppedRuns,
      updatedSteps,
    };
  });
}

export interface BotPlatformWiring {
  readonly ports: ReturnType<typeof createP45PortAdapters>;
  readonly jail: JailSpawnPort;
  readonly workflowRunner: WorkflowRunner;
  readonly resolveWorkflowDefinition: (workflowId: string) => WorkflowDefinition | null;
  readonly handoffConsumer: WorkflowHandoffConsumer;
  readonly arbiter: InputArbiter;
  readonly takeover: TakeoverController;
  readonly credentialBroker: CredentialBroker;
  readonly ticketStore: ActionTicketStore;
  readonly afBridge: ReturnType<typeof createRealAfControlBridgeAdapter> | null;
  readonly delegationManager: AfDelegationManager | null;
  readonly createOpaqueFillAdapter: typeof createRealVaultOpaqueFillAdapter;
  readonly scanWorkspaceNestedRepos: (params: {
    readonly workspaceRoot: string;
    readonly forbiddenCodingRoots?: readonly string[];
    readonly maxDepth?: number;
  }) => Promise<RunnerCommandResult<"botWorkspace.scanNestedRepos">>;
}

export function createBotPlatformWiring(opts: {
  readonly db: DatabaseSync;
  readonly homeDir: string;
  readonly runners: RunnerRouter;
  readonly afInvoker?: AfCommandBridge;
  readonly resolveRepoPath?: (repoId: string) => string;
}): BotPlatformWiring {
  const ports = createP45PortAdapters({ db: opts.db, homeDir: opts.homeDir });
  const jail = createProcessJailSpawnPort({ vault: ports.vault, homeDir: opts.homeDir });
  const workflowRunner = createProductionWorkflowRunner({
    db: opts.db,
    homeDir: opts.homeDir,
    policy: ports.policy,
    jail,
    vault: ports.vault,
  });
  const resolveWorkflowDefinition = createWorkflowDefinitionResolver({
    db: opts.db,
    homeDir: opts.homeDir,
  });
  const handoffConsumer = createWorkflowHandoffConsumer({
    db: opts.db,
    workflowRunner,
    resolveWorkflowDefinition,
    estop: ports.estop,
  });
  const arbiter = new InputArbiter();
  const takeover = new TakeoverController({ arbiter });
  const persistedEstop = new SqliteEstopStore(opts.db);
  const credentialBroker = new CredentialBroker({ persistedEstop });
  const ticketStore = new ActionTicketStore({
    signingKey: randomBytes(32),
    db: opts.db,
  });
  const afBridge =
    opts.afInvoker && opts.resolveRepoPath
      ? createRealAfControlBridgeAdapter({
          invoker: opts.afInvoker,
          resolveRepoPath: opts.resolveRepoPath,
          resolveRunRepoId: (afRunId) => {
            const row = opts.db
              .prepare("SELECT repo_id FROM af_delegations WHERE af_run_id = ? LIMIT 1")
              .get(afRunId) as { repo_id?: string } | undefined;
            return typeof row?.repo_id === "string" ? row.repo_id : undefined;
          },
        })
      : null;
  const delegationManager = afBridge
    ? new AfDelegationManager({
        controlBridge: afBridge.controlBridge,
        tamperGate: afBridge.tamperGate,
        store: new SqliteAfDelegationStore(opts.db),
        persistedEstop,
      })
    : null;

  return {
    ports,
    jail,
    workflowRunner,
    resolveWorkflowDefinition,
    handoffConsumer,
    arbiter,
    takeover,
    credentialBroker,
    ticketStore,
    afBridge,
    delegationManager,
    createOpaqueFillAdapter: createRealVaultOpaqueFillAdapter,
    scanWorkspaceNestedRepos: (params) => scanBotWorkspaceNestedRepos(opts.runners, params),
  };
}

export function recoverBotPlatformOnBoot(opts: {
  readonly db: DatabaseSync;
  readonly homeDir?: string;
  readonly arbiter?: InputArbiter;
  readonly takeover?: TakeoverController;
  readonly nowMs?: number;
}): {
  readonly estopActive: boolean;
  readonly recoveredRuns: number;
  readonly markedUncertainSteps: number;
  readonly requeuedSteps: number;
  readonly arbiterOwner: string | null;
  readonly takeoverState: string | null;
} {
  const now = opts.nowMs ?? Date.now();
  const estopRow = opts.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
    | { value?: string }
    | undefined;
  const estopActive = estopRow?.value === "1";

  const hasBotRunsTable = Boolean(
    opts.db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_runs'")
      .get(),
  );

  let recoveredRuns = 0;
  let markedUncertainSteps = 0;
  let requeuedSteps = 0;

  if (hasBotRunsTable) {
    const vault: ArtifactVault = opts.homeDir
      ? createDiskArtifactVault(opts.homeDir)
      : { get: () => null };
    const runtime = new BotRunRuntime(opts.db, {
      vault,
      now: () => now,
      skipSchemaInit: true,
      approvalConsumer: {
        consume(req) {
          const res = consumeApprovalRecord(opts.db, {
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

    const crashReport = runtime.recoverAfterCrash();
    markedUncertainSteps = crashReport.markedUncertainStepIds.length;
    requeuedSteps = crashReport.requeuedStepIds.length;
    const transitionedIds = new Set<string>(crashReport.escalatedRunIds);

    if (estopActive) {
      const nonTerminalRows = opts.db
        .prepare(
          `SELECT run_id FROM bot_runs
           WHERE state NOT IN ('DONE','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')
           ORDER BY created_at ASC`,
        )
        .all() as unknown as Array<{ readonly run_id: string }>;
      for (const row of nonTerminalRows) {
        runtime.transitionRun(row.run_id, "ESTOPPED", { reasonCode: "boot_estop_active" });
        transitionedIds.add(row.run_id);
      }
    } else {
      const interruptedRows = opts.db
        .prepare(
          `SELECT run_id FROM bot_runs
           WHERE state IN ('RUNNING', 'PRECHECK', 'VERIFYING')
           ORDER BY created_at ASC`,
        )
        .all() as unknown as Array<{ readonly run_id: string }>;
      for (const row of interruptedRows) {
        runtime.transitionRun(row.run_id, "NEEDS_YOU", { reasonCode: "boot_interrupted" });
        transitionedIds.add(row.run_id);
      }
    }
    recoveredRuns = transitionedIds.size;
  }

  let arbiterOwner: string | null = null;
  if (opts.arbiter) {
    opts.arbiter.setOwner("none");
    arbiterOwner = opts.arbiter.getOwner();
  }
  if (opts.takeover && estopActive) {
    if (opts.takeover.getState() === "BLOCKED_RECOVERY") {
      opts.takeover.recoverToAutonomous({ persistedEstopped: true });
    } else if (opts.takeover.getState() !== "ESTOPPED") {
      opts.takeover.estop();
    }
  }
  const takeoverState = opts.takeover ? opts.takeover.getState() : null;

  return {
    estopActive,
    recoveredRuns,
    markedUncertainSteps,
    requeuedSteps,
    arbiterOwner,
    takeoverState,
  };
}
