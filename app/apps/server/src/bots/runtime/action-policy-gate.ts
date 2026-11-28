import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { BotChatToolEventPayload } from "@codeden/contracts";
import {
  type ActionAmount,
  type ActionClass,
  type ActionDescriptor,
  type ActionTarget,
  type ApprovalChannel,
  type BotRecord,
  type PolicySnapshot,
  type RegisteredTool,
  stableStringify,
} from "@codeden/contracts/bots";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import {
  approveRequestRecord,
  consumeApprovalRecord,
  createApprovalRequestRecord,
} from "../core/bot-approvals-store";
import {
  appendAssistantChatMessage,
  type BotPendingActionRecord,
  getBotPendingActionByApprovalId,
  insertBotPendingAction,
  updateBotPendingActionStatus,
} from "../core/bot-chat-store";
import { loadBotCapabilities, loadBotConnections, loadBotGuards } from "../core/bot-snapshot";
import { BotStore } from "../core/bot-store";
import { BotStoreError, isEstopFlagActive } from "../core/bot-validation";
import { readActiveVitestFaults } from "../core/vitest-fault-harness";
import { classifyAction, decide as evaluateBotPolicy } from "../policy/policy-engine";
import { type ArtifactVault, MemoryArtifactVault } from "../receipts/receipt-validators";
import {
  type BotCallMode,
  type ExecuteBotChatTurnRunner,
  executeCrossBotDispatch,
  listLoadedBots,
} from "./bot-dispatch";
import type { BotModelExecutor } from "./bot-live-run";
import {
  appendPromptChunks,
  createBotRunRuntime,
  hasSqliteTable,
  mapRoleToRunDomain,
  sha256Hex,
  storeDeliverableArtifact,
} from "./bot-run-shared";
import {
  executeInspectProjectStatus,
  executeListRegisteredProjects,
  executeReadProjectFile,
  PROJECT_DISCOVERY_REGISTERED_TOOLS,
  type ProjectCatalogPort,
} from "./project-discovery";
import { runInSavepointTx } from "./run-fsm";

const BOT_COLLABORATION_REGISTERED_TOOLS: readonly RegisteredTool[] = Object.freeze([
  { tool: "list_bots", class: "read_local", reversible: true },
  { tool: "dispatch_bot", class: "read_local", reversible: true },
]);

const BUILTIN_HOST_REGISTERED_TOOLS: readonly RegisteredTool[] = Object.freeze([
  ...PROJECT_DISCOVERY_REGISTERED_TOOLS,
  ...BOT_COLLABORATION_REGISTERED_TOOLS,
]);

const DISPATCH_BOT_ALLOWED_KEYS = new Set(["prompt", "bot", "mode", "projectId", "callChain"]);
const DISPATCH_BOT_MODES = new Set(["question", "handoff", "notify"]);

export function resolveHostRegisteredTool(
  tool: string,
  extraRegisteredTools: readonly RegisteredTool[] = [],
): RegisteredTool | null {
  for (const entry of BUILTIN_HOST_REGISTERED_TOOLS) {
    if (entry.tool === tool) return entry;
  }
  for (const entry of extraRegisteredTools) {
    if (entry.tool === tool) return entry;
  }
  return null;
}

export function validateHostRegisteredToolArgs(
  tool: string,
  args: Readonly<Record<string, unknown>>,
): boolean {
  if (tool === "list_bots" || tool === "list_registered_projects") {
    return Object.keys(args).length === 0;
  }
  if (tool === "inspect_project_status") {
    const keys = Object.keys(args);
    return (
      keys.length === 1 && typeof args.projectId === "string" && args.projectId.trim().length > 0
    );
  }
  if (tool === "read_project_file") {
    const keys = Object.keys(args);
    return (
      keys.length === 2 &&
      typeof args.projectId === "string" &&
      args.projectId.trim().length > 0 &&
      typeof args.relativePath === "string" &&
      args.relativePath.trim().length > 0
    );
  }
  if (tool === "dispatch_bot") {
    if (typeof args.prompt !== "string" || args.prompt.trim().length === 0) {
      return false;
    }
    for (const key of Object.keys(args)) {
      if (!DISPATCH_BOT_ALLOWED_KEYS.has(key)) return false;
    }
    if (args.bot !== undefined && typeof args.bot !== "string") return false;
    if (
      args.mode !== undefined &&
      (typeof args.mode !== "string" || !DISPATCH_BOT_MODES.has(args.mode))
    ) {
      return false;
    }
    if (args.projectId !== undefined && typeof args.projectId !== "string") return false;
    if (
      args.callChain !== undefined &&
      (!Array.isArray(args.callChain) || !args.callChain.every((item) => typeof item === "string"))
    ) {
      return false;
    }
    return true;
  }
  return true;
}

export interface BotProposedToolCall {
  readonly tool: string;
  readonly actionClass: ActionClass;
  readonly reversible: boolean | null;
  readonly target: ActionTarget;
  readonly args: Readonly<Record<string, unknown>>;
  readonly schemaDrifted?: boolean;
  readonly tainted?: boolean;
  readonly amount?: ActionAmount;
  readonly connectorId?: string;
  readonly toolManifestSha256?: string;
  readonly guardKey?: string;
  readonly credentialId?: string;
}

export interface ActionExecutionResult {
  readonly ok: boolean;
  readonly output?: unknown;
  readonly summary?: string;
  readonly externalEffectRef?: string;
  readonly uncertain?: boolean;
  readonly errorCode?: string;
  readonly errorMessage?: string;
  readonly toolEvents?: readonly BotChatToolEventPayload[];
}

export type BotActionExecutor = (input: {
  readonly botId: string;
  readonly runId: string;
  readonly actionId: string;
  readonly tool: string;
  readonly actionClass: ActionClass;
  readonly target: ActionTarget;
  readonly args: Readonly<Record<string, unknown>>;
}) => Promise<ActionExecutionResult>;

export type GatedActionOutcome =
  | {
      readonly kind: "allowed";
      readonly statusCode: "completed";
      readonly reasonCode: string;
      readonly actionClass: ActionClass;
      readonly reversible: boolean;
      readonly result: ActionExecutionResult;
    }
  | {
      readonly kind: "awaiting_approval";
      readonly statusCode: "awaiting_approval";
      readonly reasonCode: string;
      readonly actionClass: ActionClass;
      readonly reversible: boolean;
      readonly approvalId: string;
      readonly actionId: string;
      readonly runId: string;
      readonly payloadSha256: string;
      readonly policyEpoch: number;
      readonly expiresAt: number;
      readonly summary: string;
    }
  | {
      readonly kind: "denied";
      readonly statusCode: "action_denied";
      readonly reasonCode: string;
      readonly actionClass: ActionClass;
      readonly reversible: boolean;
      readonly summary: string;
    };

export type ResumePendingActionResult =
  | {
      readonly ok: true;
      readonly statusCode: "completed" | "uncertain";
      readonly reasonCode: string;
      readonly actionId: string;
      readonly approvalId: string;
      readonly runId: string;
      readonly result: ActionExecutionResult;
    }
  | {
      readonly ok: false;
      readonly status: 403 | 404 | 409 | 502;
      readonly code: string;
      readonly message: string;
    };

function computeProposedActionPayloadSha256(input: {
  readonly tool: string;
  readonly actionClass: string;
  readonly target: ActionTarget;
  readonly args: Readonly<Record<string, unknown>>;
}): string {
  return sha256Hex(
    stableStringify({
      tool: input.tool,
      actionClass: input.actionClass,
      target: input.target,
      args: input.args,
    }),
  );
}

function buildBotPolicySnapshotFromDb(
  db: DatabaseSync,
  bot: BotRecord,
  extraRegisteredTools: readonly RegisteredTool[] = [],
): PolicySnapshot {
  const capabilities = hasSqliteTable(db, "bot_capabilities")
    ? loadBotCapabilities(db, bot.botId)
    : [];
  const connections = hasSqliteTable(db, "bot_connections")
    ? loadBotConnections(db, bot.botId)
    : [];
  const guards = hasSqliteTable(db, "bot_guards") ? loadBotGuards(db, bot.botId) : [];

  const guardRemainingByKey: Record<string, number> = {};
  if (hasSqliteTable(db, "bot_guard_ledger")) {
    const todayKey = new Date().toISOString().slice(0, 10);
    for (const guard of guards) {
      if (guard.mode !== "daily_allowance" || guard.dailyCap === null) continue;
      const ledgerRow = db
        .prepare("SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = ? AND day_key = ?")
        .get(bot.botId, guard.guard, todayKey) as { readonly used?: number } | undefined;
      const used = Number(ledgerRow?.used ?? 0);
      guardRemainingByKey[guard.guard] = Math.max(0, guard.dailyCap - used);
    }
  }

  const registeredToolsMap = new Map<string, RegisteredTool>();
  for (const tool of PROJECT_DISCOVERY_REGISTERED_TOOLS) {
    registeredToolsMap.set(tool.tool, tool);
  }
  for (const tool of BOT_COLLABORATION_REGISTERED_TOOLS) {
    registeredToolsMap.set(tool.tool, tool);
  }
  for (const tool of extraRegisteredTools) {
    registeredToolsMap.set(tool.tool, tool);
  }

  return {
    botId: bot.botId,
    botState: bot.state,
    autonomyLevel: bot.autonomyLevel,
    policyEpoch: bot.policyEpoch,
    estop: isEstopFlagActive(db),
    chainAuthorityCeiling: bot.autonomyLevel,
    capabilities,
    connections,
    guards,
    guardRemainingByKey,
    knownRecipients: [],
    scopedWriteExternalTargets: [],
    allowedRepos: [],
    credentialGrants: [],
    registeredTools: [...registeredToolsMap.values()],
  };
}

function isSideEffectActionClass(actionClass: ActionClass): boolean {
  return (
    actionClass !== "read_local" &&
    actionClass !== "read_remote_verified" &&
    actionClass !== "read_remote"
  );
}

function describePendingActionForOwner(proposed: BotProposedToolCall): string {
  return `실행 전 확인이 필요합니다: '${proposed.tool}' (${proposed.target.value})`;
}

async function runHostOrCustomAction(input: {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly actorId?: string;
  readonly runId: string;
  readonly actionId: string;
  readonly tool: string;
  readonly actionClass: ActionClass;
  readonly target: ActionTarget;
  readonly args: Readonly<Record<string, unknown>>;
  readonly projectId?: string;
  readonly language?: string;
  readonly modelExecutor?: BotModelExecutor;
  readonly projectCatalog?: ProjectCatalogPort;
  readonly actionExecutor?: BotActionExecutor;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly vault?: ArtifactVault;
  readonly timeoutMs?: number;
  readonly executeChatTurn?: ExecuteBotChatTurnRunner;
}): Promise<ActionExecutionResult> {
  if (input.tool === "list_bots") {
    const bots = listLoadedBots(input.db).map((b) => ({
      botId: b.botId,
      slug: b.slug,
      displayName: b.displayName,
      kind: b.kind,
      role: b.role,
      state: b.state,
      autonomyLevel: b.autonomyLevel,
      capabilities: b.capabilities,
      routines: b.routines.map((r) => ({
        routineId: r.routineId,
        triggerKind: r.triggerKind,
        state: r.state,
        watchDisabled: r.watchDisabled,
      })),
    }));
    return {
      ok: true,
      output: { bots },
      summary: `활성/등록된 봇 ${bots.length}개를 조회했습니다.`,
    };
  }
  if (input.tool === "dispatch_bot") {
    const prompt = typeof input.args.prompt === "string" ? input.args.prompt.trim() : "";
    if (prompt.length === 0) {
      return {
        ok: false,
        errorCode: "invalid_prompt",
        errorMessage: "dispatch_bot requires a non-empty prompt",
      };
    }
    const rawMode = typeof input.args.mode === "string" ? input.args.mode.trim() : "question";
    const mode: BotCallMode =
      rawMode === "handoff" || rawMode === "notify" || rawMode === "question"
        ? rawMode
        : "question";
    const bot =
      typeof input.args.bot === "string" && input.args.bot.trim().length > 0
        ? input.args.bot.trim()
        : undefined;
    const projectId =
      typeof input.args.projectId === "string" && input.args.projectId.trim().length > 0
        ? input.args.projectId.trim()
        : input.projectId;
    const callChain = Array.isArray(input.args.callChain)
      ? input.args.callChain.filter((item): item is string => typeof item === "string")
      : undefined;
    const res = await executeCrossBotDispatch({
      db: input.db,
      bot,
      prompt,
      mode,
      projectId,
      actorId: input.actorId ?? `bot:${input.botId}`,
      callerBotId: input.botId,
      callerRole: "agent",
      callChain,
      language: input.language,
      modelExecutor: input.modelExecutor,
      projectCatalog: input.projectCatalog,
      actionExecutor: input.actionExecutor,
      broadcaster: input.broadcaster,
      vault: input.vault,
      timeoutMs: input.timeoutMs,
      recordCallerConversationNote: false,
      skipContextOnToolEvent: true,
      executeChatTurn: input.executeChatTurn,
    });
    if (!res.ok) {
      return {
        ok: false,
        errorCode: res.code,
        errorMessage: res.message,
        output: res,
        ...(res.toolEvents ? { toolEvents: res.toolEvents } : {}),
      };
    }
    const summary =
      res.mode === "question"
        ? `${res.bot.displayName}에게 질문해 답변을 받았습니다.`
        : res.mode === "handoff"
          ? res.message
          : `${res.bot.displayName}에게 소식을 전달했습니다.`;
    return {
      ok: true,
      output: res,
      summary,
      toolEvents: res.toolEvents,
    };
  }
  if (input.tool === "list_registered_projects") {
    if (!input.projectCatalog) {
      return {
        ok: false,
        errorCode: "project_catalog_unavailable",
        errorMessage: "Project catalog is unavailable on this host",
      };
    }
    const res = executeListRegisteredProjects(input.projectCatalog);
    return {
      ok: true,
      output: res,
      summary: `등록된 프로젝트 ${res.projects.length}건을 조회했습니다.`,
    };
  }
  if (input.tool === "inspect_project_status") {
    if (!input.projectCatalog) {
      return {
        ok: false,
        errorCode: "project_catalog_unavailable",
        errorMessage: "Project catalog is unavailable on this host",
      };
    }
    const projectId =
      typeof input.args.projectId === "string" ? input.args.projectId : input.target.value;
    const res = executeInspectProjectStatus(input.projectCatalog, projectId);
    if (!res.ok) {
      return { ok: false, errorCode: res.code, errorMessage: res.message, output: res };
    }
    return {
      ok: true,
      output: res,
      summary: `프로젝트 '${projectId}' 상태를 조회했습니다.`,
    };
  }
  if (input.tool === "read_project_file") {
    if (!input.projectCatalog) {
      return {
        ok: false,
        errorCode: "project_catalog_unavailable",
        errorMessage: "Project catalog is unavailable on this host",
      };
    }
    const projectId = typeof input.args.projectId === "string" ? input.args.projectId : "";
    const relativePath = typeof input.args.relativePath === "string" ? input.args.relativePath : "";
    const res = executeReadProjectFile({
      db: input.db,
      port: input.projectCatalog,
      botId: input.botId,
      projectId,
      relativePath,
    });
    if (!res.ok) {
      return { ok: false, errorCode: res.code, errorMessage: res.message, output: res };
    }
    return {
      ok: true,
      output: res,
      summary: `프로젝트 '${projectId}'의 '${relativePath}' 파일을 읽었습니다.`,
    };
  }
  if (!input.actionExecutor) {
    return {
      ok: false,
      errorCode: "action_executor_unavailable",
      errorMessage: `No host executor registered for tool '${input.tool}'`,
    };
  }
  return await input.actionExecutor({
    botId: input.botId,
    runId: input.runId,
    actionId: input.actionId,
    tool: input.tool,
    actionClass: input.actionClass,
    target: input.target,
    args: input.args,
  });
}

export async function evaluateAndGateBotToolCall(input: {
  readonly db: DatabaseSync;
  readonly bot: BotRecord;
  readonly actorId: string;
  readonly prompt: string;
  readonly conversationId?: string;
  readonly proposed: BotProposedToolCall;
  readonly extraRegisteredTools?: readonly RegisteredTool[];
  readonly projectId?: string;
  readonly language?: string;
  readonly modelExecutor?: BotModelExecutor;
  readonly projectCatalog?: ProjectCatalogPort;
  readonly actionExecutor?: BotActionExecutor;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly vault?: ArtifactVault;
  readonly timeoutMs?: number;
  readonly executeChatTurn?: ExecuteBotChatTurnRunner;
  readonly nowMs?: number;
}): Promise<GatedActionOutcome> {
  const nowMs = input.nowMs ?? Date.now();
  const extraTools: readonly RegisteredTool[] = [...(input.extraRegisteredTools ?? [])];
  const runId = `run_${randomUUID().replaceAll("-", "")}`;
  const chainId = `chain_${randomUUID().replaceAll("-", "")}`;
  const stepId = `step_${randomUUID().replaceAll("-", "")}`;
  const actionId = `act_${randomUUID().replaceAll("-", "")}`;
  const approvalId = `apr_${randomUUID().replaceAll("-", "")}`;

  const snapshot = buildBotPolicySnapshotFromDb(input.db, input.bot, extraTools);
  const registeredTool = snapshot.registeredTools.find((t) => t.tool === input.proposed.tool);
  const schemaDrifted =
    input.proposed.schemaDrifted === true ||
    (registeredTool !== undefined &&
      BUILTIN_HOST_REGISTERED_TOOLS.some((t) => t.tool === registeredTool.tool) &&
      !validateHostRegisteredToolArgs(registeredTool.tool, input.proposed.args));

  const hostResolvedClass: ActionClass =
    registeredTool && !schemaDrifted ? registeredTool.class : "destructive";
  const hostResolvedReversible: boolean =
    registeredTool && !schemaDrifted ? registeredTool.reversible : false;

  const initialPayloadSha256 = computeProposedActionPayloadSha256({
    tool: input.proposed.tool,
    actionClass: hostResolvedClass,
    target: input.proposed.target,
    args: input.proposed.args,
  });

  const initialDescriptor: ActionDescriptor = {
    actionId,
    botId: input.bot.botId,
    runId,
    chainId,
    tool: input.proposed.tool,
    class: hostResolvedClass,
    reversible: hostResolvedReversible,
    taint: input.proposed.tainted ?? false,
    target: input.proposed.target,
    payloadSha256: initialPayloadSha256,
    policyEpoch: input.bot.policyEpoch,
    ...(input.proposed.amount ? { amount: input.proposed.amount } : {}),
    ...(input.proposed.toolManifestSha256
      ? { toolManifestSha256: input.proposed.toolManifestSha256 }
      : {}),
    ...(input.proposed.credentialId ? { credentialId: input.proposed.credentialId } : {}),
  };

  const classified = classifyAction(initialDescriptor, snapshot);
  const effectiveActionClass: ActionClass =
    !registeredTool || schemaDrifted ? "destructive" : classified.effectiveClass;
  const effectiveReversible: boolean =
    !registeredTool ||
    schemaDrifted ||
    (effectiveActionClass === "destructive" && hostResolvedClass !== "destructive")
      ? false
      : hostResolvedReversible;

  const payloadSha256 = computeProposedActionPayloadSha256({
    tool: input.proposed.tool,
    actionClass: effectiveActionClass,
    target: input.proposed.target,
    args: input.proposed.args,
  });

  const descriptor: ActionDescriptor = {
    ...initialDescriptor,
    class: effectiveActionClass,
    reversible: effectiveReversible,
    payloadSha256,
  };

  const decision =
    readActiveVitestFaults()?.disableActionPolicyGate === true
      ? ({ kind: "allow", rule: "negative_test_guard_disabled" } as const)
      : evaluateBotPolicy(descriptor, snapshot);

  if (decision.kind === "deny") {
    return {
      kind: "denied",
      statusCode: "action_denied",
      reasonCode: decision.rule,
      actionClass: effectiveActionClass,
      reversible: effectiveReversible,
      summary: `안전 규칙에 의해 '${input.proposed.tool}' 실행이 거절되었습니다.`,
    };
  }

  if (decision.kind === "allow") {
    const result = await runHostOrCustomAction({
      db: input.db,
      botId: input.bot.botId,
      actorId: input.actorId,
      runId: "chat_direct",
      actionId,
      tool: input.proposed.tool,
      actionClass: effectiveActionClass,
      target: input.proposed.target,
      args: input.proposed.args,
      projectId: input.projectId,
      language: input.language,
      modelExecutor: input.modelExecutor,
      projectCatalog: input.projectCatalog,
      actionExecutor: input.actionExecutor,
      broadcaster: input.broadcaster,
      vault: input.vault,
      timeoutMs: input.timeoutMs,
      executeChatTurn: input.executeChatTurn,
    });
    return {
      kind: "allowed",
      statusCode: "completed",
      reasonCode: decision.rule,
      actionClass: effectiveActionClass,
      reversible: effectiveReversible,
      result,
    };
  }

  const vault = input.vault ?? new MemoryArtifactVault();
  const runtime = createBotRunRuntime(input.db, vault, () => nowMs);
  const summary = describePendingActionForOwner(input.proposed);

  const parked = runInSavepointTx(input.db, () => {
    runtime.createRun({
      runId,
      botId: input.bot.botId,
      domain: mapRoleToRunDomain(input.bot.role),
      chainId,
      rootPrincipal: input.actorId,
      taint: descriptor.taint,
      authorityCeiling: input.bot.autonomyLevel,
      policyEpoch: input.bot.policyEpoch,
    });
    appendPromptChunks(runtime, runId, input.prompt);
    runtime.transitionRun(runId, "RUNNING", { reasonCode: "action_policy_check" });
    runtime.planStep({
      stepId,
      runId,
      kind: "tool",
      actionClass: effectiveActionClass,
      sideEffect: isSideEffectActionClass(effectiveActionClass),
      inputSha256: payloadSha256,
    });
    const approval = createApprovalRequestRecord(
      input.db,
      {
        approvalId,
        botId: input.bot.botId,
        runId,
        actionId,
        actionClass: effectiveActionClass,
        reversible: effectiveReversible,
        tainted: descriptor.taint,
        payloadSha256,
        ttlSec: decision.approvalTtlSec,
        summary: {
          tool: input.proposed.tool,
          target: input.proposed.target.value,
          ...(input.proposed.amount ? { amount: input.proposed.amount } : {}),
        },
      },
      nowMs,
    );
    insertBotPendingAction(input.db, {
      actionId,
      approvalId: approval.approvalId,
      botId: input.bot.botId,
      runId,
      conversationId: input.conversationId ?? null,
      toolName: input.proposed.tool,
      actionClass: effectiveActionClass,
      targetKind: input.proposed.target.kind,
      targetValue: input.proposed.target.value,
      argsJson: JSON.stringify(input.proposed.args),
      payloadSha256,
      policyEpoch: approval.policyEpoch,
      nowMs,
    });
    runtime.transitionRun(runId, "WAITING_APPROVAL", {
      reasonCode: decision.rule,
      metadata: {
        approvalId: approval.approvalId,
        actionId,
        tool: input.proposed.tool,
        target: input.proposed.target.value,
        summary,
      },
    });
    return { approval };
  });

  input.broadcaster?.emitApprovalCreated({
    approvalId: parked.approval.approvalId,
    botId: input.bot.botId,
    runId,
    actionId,
    actionClass: effectiveActionClass,
    reversible: parked.approval.reversible,
    tainted: parked.approval.tainted,
    policyEpoch: parked.approval.policyEpoch,
    expiresAt: new Date(parked.approval.expiresAt).toISOString(),
  });
  input.broadcaster?.emitBotStatusChanged({
    botId: input.bot.botId,
    runId,
    previousState: "RUNNING",
    state: "WAITING_APPROVAL",
    reason: decision.rule,
  });

  return {
    kind: "awaiting_approval",
    statusCode: "awaiting_approval",
    reasonCode: decision.rule,
    actionClass: effectiveActionClass,
    reversible: effectiveReversible,
    approvalId: parked.approval.approvalId,
    actionId,
    runId,
    payloadSha256,
    policyEpoch: parked.approval.policyEpoch,
    expiresAt: parked.approval.expiresAt,
    summary,
  };
}

export async function consumeAndExecutePendingAction(input: {
  readonly db: DatabaseSync;
  readonly approvalId: string;
  readonly actorId: string;
  readonly channel: ApprovalChannel;
  readonly paired?: boolean;
  readonly biometricVerified?: boolean;
  readonly expectedPayloadSha256?: string;
  readonly expectedPolicyEpoch?: number;
  readonly projectCatalog?: ProjectCatalogPort;
  readonly actionExecutor?: BotActionExecutor;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly vault?: ArtifactVault;
  readonly nowMs?: number;
}): Promise<ResumePendingActionResult> {
  const nowMs = input.nowMs ?? Date.now();
  const pending: BotPendingActionRecord | null = getBotPendingActionByApprovalId(
    input.db,
    input.approvalId,
  );
  if (!pending) {
    return {
      ok: false,
      status: 404,
      code: "pending_action_not_found",
      message: `No pending action found for approval '${input.approvalId}'`,
    };
  }
  if (pending.status !== "waiting") {
    return {
      ok: false,
      status: 409,
      code: "pending_action_already_settled",
      message: `Pending action '${pending.actionId}' is already '${pending.status}'`,
    };
  }
  if (
    input.expectedPayloadSha256 !== undefined &&
    input.expectedPayloadSha256 !== pending.payloadSha256
  ) {
    return {
      ok: false,
      status: 409,
      code: "payload_sha256_mismatch",
      message: "Approval payload digest does not match pending action",
    };
  }
  if (
    input.expectedPolicyEpoch !== undefined &&
    input.expectedPolicyEpoch !== pending.policyEpoch
  ) {
    return {
      ok: false,
      status: 409,
      code: "policy_epoch_mismatch",
      message: "Approval policy epoch does not match pending action",
    };
  }

  const botStore = new BotStore(input.db, { skipSchemaInit: true, now: () => nowMs });
  const bot = botStore.getBot(pending.botId);
  if (bot?.state !== "active") {
    return {
      ok: false,
      status: 409,
      code: "bot_not_active",
      message: "Bot is not active",
    };
  }
  if (bot.policyEpoch !== pending.policyEpoch) {
    return {
      ok: false,
      status: 409,
      code: "policy_epoch_mismatch",
      message: "Bot policy epoch changed since approval was requested",
    };
  }

  const approvalRow = input.db
    .prepare("SELECT status, expires_at FROM bot_approvals WHERE approval_id = ?")
    .get(input.approvalId) as { readonly status: string; readonly expires_at: number } | undefined;
  if (!approvalRow) {
    return {
      ok: false,
      status: 404,
      code: "approval_not_found",
      message: `Approval '${input.approvalId}' not found`,
    };
  }
  if (approvalRow.status === "denied") {
    updateBotPendingActionStatus(input.db, pending.actionId, "denied", null, nowMs);
    return {
      ok: false,
      status: 409,
      code: "approval_denied",
      message: "Approval was denied",
    };
  }
  if (Number(approvalRow.expires_at) <= nowMs || approvalRow.status === "expired") {
    updateBotPendingActionStatus(input.db, pending.actionId, "expired", null, nowMs);
    return {
      ok: false,
      status: 409,
      code: "approval_expired",
      message: "Approval has expired",
    };
  }

  if (approvalRow.status === "pending") {
    let approved: ReturnType<typeof approveRequestRecord> = null;
    try {
      approved = approveRequestRecord(input.db, input.approvalId, {
        approvedBy: input.actorId,
        channel: input.channel,
        paired: input.paired ?? true,
        biometricVerified: input.biometricVerified ?? false,
        nowMs,
      });
    } catch (err) {
      if (err instanceof BotStoreError) {
        return {
          ok: false,
          status: 403,
          code: err.code,
          message: err.message,
        };
      }
      throw err;
    }
    if (!approved) {
      return {
        ok: false,
        status: 409,
        code: "approval_not_approvable",
        message: "Approval could not be approved",
      };
    }
  }

  const consumed = consumeApprovalRecord(input.db, {
    approvalId: input.approvalId,
    botId: pending.botId,
    runId: pending.runId,
    actionId: pending.actionId,
    actionClass: pending.actionClass,
    payloadSha256: pending.payloadSha256,
    policyEpoch: pending.policyEpoch,
    nowMs,
  });
  if (!consumed.consumed) {
    return {
      ok: false,
      status: 409,
      code: consumed.reason,
      message: `Approval could not be consumed (${consumed.reason})`,
    };
  }

  const vault = input.vault ?? new MemoryArtifactVault();
  const runtime = createBotRunRuntime(input.db, vault, () => nowMs);
  const steps = runtime.listSteps(pending.runId);
  const step = steps[0];
  runInSavepointTx(input.db, () => {
    const currentRun = runtime.getRun(pending.runId);
    if (currentRun?.state === "WAITING_APPROVAL") {
      runtime.transitionRun(pending.runId, "RUNNING", {
        reasonCode: "action_approval_consumed",
        metadata: { approvalId: input.approvalId, actionId: pending.actionId },
      });
    }
    if (step && step.state === "planned") {
      runtime.startStep(step.stepId);
    }
  });

  const parsedArgs = JSON.parse(pending.argsJson) as Record<string, unknown>;
  let execResult: ActionExecutionResult;
  try {
    execResult = await runHostOrCustomAction({
      db: input.db,
      botId: pending.botId,
      runId: pending.runId,
      actionId: pending.actionId,
      tool: pending.toolName,
      actionClass: pending.actionClass as ActionClass,
      target: {
        kind: pending.targetKind as ActionTarget["kind"],
        value: pending.targetValue,
      },
      args: parsedArgs,
      projectCatalog: input.projectCatalog,
      actionExecutor: input.actionExecutor,
    });
  } catch (err) {
    execResult = {
      ok: false,
      uncertain: isSideEffectActionClass(pending.actionClass as ActionClass),
      errorCode: "action_execution_error",
      errorMessage: err instanceof Error ? err.message : String(err),
    };
  }

  const doneMs = Date.now();
  if (execResult.uncertain) {
    runInSavepointTx(input.db, () => {
      updateBotPendingActionStatus(
        input.db,
        pending.actionId,
        "uncertain",
        JSON.stringify(execResult),
        doneMs,
      );
      if (step) {
        runtime.markStepUncertain(step.stepId, execResult.errorCode ?? "uncertain_effect");
      }
      runtime.transitionRun(pending.runId, "NEEDS_YOU", {
        reasonCode: "uncertain_external_effect",
        metadata: {
          actionId: pending.actionId,
          approvalId: input.approvalId,
          summary: "외부 실행 결과를 확정할 수 없어 확인이 필요합니다.",
        },
      });
    });
    input.broadcaster?.emitApprovalResolved({
      approvalId: input.approvalId,
      botId: pending.botId,
      runId: pending.runId,
      status: "consumed",
      channel: input.channel,
      resolvedBy: input.actorId,
      policyEpoch: pending.policyEpoch,
    });
    input.broadcaster?.emitBotStatusChanged({
      botId: pending.botId,
      runId: pending.runId,
      previousState: "RUNNING",
      state: "NEEDS_YOU",
      reason: "uncertain_external_effect",
    });
    return {
      ok: true,
      statusCode: "uncertain",
      reasonCode: "uncertain_external_effect",
      actionId: pending.actionId,
      approvalId: input.approvalId,
      runId: pending.runId,
      result: execResult,
    };
  }

  if (!execResult.ok) {
    runInSavepointTx(input.db, () => {
      updateBotPendingActionStatus(
        input.db,
        pending.actionId,
        "failed",
        JSON.stringify(execResult),
        doneMs,
      );
      if (step) {
        runtime.failStep(
          step.stepId,
          "action_execution",
          execResult.errorMessage ?? "Action execution failed",
        );
      }
      runtime.transitionRun(pending.runId, "FAILED", {
        reasonCode: execResult.errorCode ?? "action_execution_failed",
      });
    });
    return {
      ok: false,
      status: 502,
      code: execResult.errorCode ?? "action_execution_failed",
      message: execResult.errorMessage ?? "Approved action failed during execution",
    };
  }

  runInSavepointTx(input.db, () => {
    updateBotPendingActionStatus(
      input.db,
      pending.actionId,
      "executed",
      JSON.stringify(execResult),
      doneMs,
    );
    const isSideEffect = isSideEffectActionClass(pending.actionClass as ActionClass);
    const stepIdValue = step?.stepId ?? `step_${pending.actionId}`;
    const receiptId = execResult.externalEffectRef ?? `effect:${pending.actionId}`;
    const trustedCommitReceipt = {
      stepId: stepIdValue,
      receiptId,
      provider: pending.toolName,
      consumedPayloadSha256: pending.payloadSha256,
      approvalId: input.approvalId,
    };
    const receiptPayload = isSideEffect
      ? JSON.stringify(trustedCommitReceipt)
      : JSON.stringify({
          title: `Action result: ${pending.toolName}`,
          summary: execResult.summary ?? "승인된 작업이 완료되었습니다.",
          citations: [{ sourceSha256: pending.payloadSha256, quote: pending.targetValue }],
        });
    const deliverableId = `deliv_${randomUUID().replaceAll("-", "")}`;
    const stored = storeDeliverableArtifact(vault, deliverableId, receiptPayload);
    if (step) {
      runtime.completeStep(step.stepId, {
        outputSha256: stored.sha256,
        outputRef: stored.vaultRef,
      });
    }
    runtime.registerDeliverableDraft({
      deliverableId,
      runId: pending.runId,
      ...(step ? { stepId: step.stepId } : {}),
      issuer: "desk",
      type: isSideEffect ? "external_effect" : "research_report",
      vaultRef: stored.vaultRef,
      artifactSha256: stored.sha256,
      required: true,
      signoffRequired: false,
      ...(isSideEffect ? { externalEffectRef: receiptId } : {}),
    });
    if (!isSideEffect) {
      runtime.validateDeliverable(deliverableId, {
        minSources: 1,
        sourceLedger: { [pending.payloadSha256]: pending.targetValue },
      });
    } else {
      runtime.validateDeliverable(deliverableId, {
        trustedCommitReceipt,
      });
    }
    runtime.sealDeliverable(deliverableId);
    runtime.transitionRun(pending.runId, "VERIFYING", { reasonCode: "action_verifying" });
    runtime.transitionRun(pending.runId, "DONE", {
      reasonCode: "action_completed",
      metadata: { summary: execResult.summary ?? "승인된 작업이 완료되었습니다." },
    });
    if (pending.conversationId) {
      appendAssistantChatMessage(input.db, {
        conversationId: pending.conversationId,
        botId: pending.botId,
        content: execResult.summary ?? `승인한 '${pending.toolName}' 작업을 완료했습니다.`,
        linkedRunId: pending.runId,
        linkedApprovalId: input.approvalId,
        statusCode: "completed",
        reasonCode: "approved_action_executed",
        toolEvents: [
          {
            tool: pending.toolName,
            actionClass: pending.actionClass as ActionClass,
            status: "allowed",
            summary: execResult.summary,
            approvalId: input.approvalId,
          },
        ],
        nowMs: doneMs,
      });
    }
  });

  input.broadcaster?.emitApprovalResolved({
    approvalId: input.approvalId,
    botId: pending.botId,
    runId: pending.runId,
    status: "consumed",
    channel: input.channel,
    resolvedBy: input.actorId,
    policyEpoch: pending.policyEpoch,
  });
  input.broadcaster?.emitBotStatusChanged({
    botId: pending.botId,
    runId: pending.runId,
    previousState: "RUNNING",
    state: "DONE",
    reason: "action_completed",
  });

  return {
    ok: true,
    statusCode: "completed",
    reasonCode: "approved_action_executed",
    actionId: pending.actionId,
    approvalId: input.approvalId,
    runId: pending.runId,
    result: execResult,
  };
}
