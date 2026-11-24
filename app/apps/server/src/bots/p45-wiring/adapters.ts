import { createHash, randomBytes, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type { RunnerCommandResult } from "@codeden/contracts";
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
import { BotRunRuntime } from "../runtime/run-fsm";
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

const AFTER_SEQ_RE = /--after-seq\s+(\d+)/;
const HEX_40_RE = /^[0-9a-f]{40}$/;
const ORIGIN_SEG_RE = /^[A-Za-z0-9_-]{1,64}$/;
const MAX_WATCH_EVENT_PAGES = 50;

function findRawRunDoneEventLine(rawOutput: string): string | null {
  let matchedLine: string | null = null;
  for (const rawLine of rawOutput.split(/\r?\n/)) {
    if (rawLine.trim().length === 0) continue;
    const obj = parseJsonObjectSafe(rawLine);
    if (!obj) continue;
    const tag =
      typeof obj.type === "string"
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
}): {
  readonly controlBridge: ControlBridgePort;
  readonly tamperGate: TamperGatePort;
} {
  const runRepoByAfRunId = new Map<string, string>();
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
      const res = await invokeAf(
        "write",
        [
          "start",
          "--json",
          "--project",
          input.repoId,
          "--request-id",
          input.requestId,
          "--origin",
          origin,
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
      runRepoByAfRunId.set(afRunId, input.repoId);
      return { afRunId };
    },

    async readRunStatus(afRunId: string): Promise<AfFreshStatusRead> {
      const mappedRepoId = runRepoByAfRunId.get(afRunId) ?? opts.resolveRunRepoId?.(afRunId);
      if (!mappedRepoId) {
        throw new Error(`Unknown repoId for afRunId "${afRunId}"`);
      }
      const cwd = opts.resolveRepoPath(mappedRepoId);

      const boardRes = await invokeAf(
        "read",
        ["status", "--project", mappedRepoId, "--board", "--run", afRunId],
        cwd,
      );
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
        desiredRaw === "done" ||
        desiredRaw === "failed" ||
        desiredRaw === "needs_you" ||
        desiredRaw === "cancelled"
          ? desiredRaw
          : "running";

      const summaryRes = await invokeAf(
        "read",
        ["status", "--project", mappedRepoId, "--run", afRunId, "--summary"],
        cwd,
      );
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
            "--project",
            mappedRepoId,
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

      const diffSnapshot =
        typeof summaryObj?.diff_snapshot === "string"
          ? summaryObj.diff_snapshot
          : typeof summaryEnvelope.diff_snapshot === "string"
            ? summaryEnvelope.diff_snapshot
            : "";
      const diffSummary =
        typeof summaryObj?.diff_summary === "string"
          ? summaryObj.diff_summary
          : typeof summaryEnvelope.diff_summary === "string"
            ? summaryEnvelope.diff_summary
            : verifyArr
              ? `${verifyArr.length} verify entry(s)`
              : "";

      return {
        afRunId,
        repoId: boardProjectId,
        fresh: boardMatchesRun && summaryRes.code === 0 && eventsComplete,
        state,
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

export interface BotPlatformWiring {
  readonly ports: ReturnType<typeof createP45PortAdapters>;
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
