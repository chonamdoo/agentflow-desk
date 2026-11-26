import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { BotChatToolEventPayload } from "@codeden/contracts";
import type { ActionClass, BotRecord } from "@codeden/contracts/bots";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import {
  appendAssistantChatMessage,
  appendUserChatMessage,
  type BotChatMessageRecord,
  ensureBotConversation,
  listBotChatMessages,
} from "../core/bot-chat-store";
import { BotStore } from "../core/bot-store";
import { isEstopFlagActive } from "../core/bot-validation";
import { BotMemoryStore } from "../memory/memory-notes";
import type { ArtifactVault } from "../receipts/receipt-validators";
import {
  type BotActionExecutor,
  type BotProposedToolCall,
  evaluateAndGateBotToolCall,
} from "./action-policy-gate";
import {
  type BotChatHistoryMessage,
  type BotModelBindingInfo,
  type BotModelExecutor,
  resolveBotAllowedMcpTools,
  resolveBotInstructionsMd,
} from "./bot-live-run";
import { hasSqliteTable, validateRunnableBot } from "./bot-run-shared";
import { applyUiLocaleInstructions } from "./locale-instructions";
import { PROJECT_DISCOVERY_TOOL_SCHEMAS, type ProjectCatalogPort } from "./project-discovery";

const MAX_HISTORY_MESSAGES = 40;
const MAX_TOOL_HOPS = 3;
const TOOL_CALL_FENCE_RE = /```tool_call\s*\n([\s\S]*?)\n```/;

export interface ExecuteBotChatTurnOptions {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly prompt: string;
  readonly actorId: string;
  readonly conversationId?: string;
  readonly clientMessageId?: string;
  readonly projectId?: string;
  readonly instructionsMd?: string;
  readonly allowedMcpTools?: readonly string[];
  readonly language?: string;
  readonly modelExecutor?: BotModelExecutor;
  readonly projectCatalog?: ProjectCatalogPort;
  readonly actionExecutor?: BotActionExecutor;
  readonly proposedAction?: BotProposedToolCall;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly vault?: ArtifactVault;
  readonly timeoutMs?: number;
  readonly now?: () => number;
}

export interface BotChatPendingApprovalView {
  readonly approvalId: string;
  readonly actionId: string;
  readonly runId: string;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly expiresAt: number;
  readonly statusCode: "awaiting_approval";
  readonly reasonCode: string;
  readonly summary: string;
}

export type ExecuteBotChatTurnResult =
  | {
      readonly ok: true;
      readonly duplicate: boolean;
      readonly conversationId: string;
      readonly bot: BotRecord;
      readonly userMessage: BotChatMessageRecord;
      readonly assistantMessage: BotChatMessageRecord;
      readonly statusCode: string;
      readonly reasonCode: string | null;
      readonly pendingApproval?: BotChatPendingApprovalView;
    }
  | {
      readonly ok: false;
      readonly status: 404 | 409 | 502 | 503;
      readonly code: string;
      readonly statusCode: string;
      readonly reasonCode: string;
      readonly message: string;
      readonly conversationId?: string;
      readonly userMessage?: BotChatMessageRecord;
    };

function loadActiveMemoryNotesPromptBlock(
  db: DatabaseSync,
  botId: string,
  nowMs: number,
): string | undefined {
  if (!hasSqliteTable(db, "p4_bot_memory_notes")) return undefined;
  try {
    const store = new BotMemoryStore({ db, now: () => nowMs });
    const pack = store.buildMemoryPack(botId, nowMs);
    if (pack.notes.length === 0) return undefined;
    const lines = pack.notes.map((note) => `- [${note.title}]: ${note.body}`);
    return `## Active Bot Memory Notes\n${lines.join("\n")}`;
  } catch (err) {
    console.error("bot-chat-runtime: failed to load active memory notes", err);
    return undefined;
  }
}

function buildDiscoveryToolSchemaPrompt(hasProjectCatalog: boolean): string | undefined {
  if (!hasProjectCatalog) return undefined;
  const serialized = JSON.stringify(PROJECT_DISCOVERY_TOOL_SCHEMAS);
  return [
    "## Host Read-Only Project Discovery Tools",
    'When you need to inspect registered projects, emit a fenced `tool_call` JSON block: {"tool":"<name>","args":{...}}.',
    `Available read-only tools: ${serialized}`,
  ].join("\n");
}

function parseModelProposedToolCall(output: string): BotProposedToolCall | null {
  const match = TOOL_CALL_FENCE_RE.exec(output);
  if (!match?.[1]) return null;
  try {
    const parsed = JSON.parse(match[1]) as Record<string, unknown>;
    const tool = typeof parsed.tool === "string" ? parsed.tool.trim() : "";
    if (!tool) return null;
    const args =
      parsed.args && typeof parsed.args === "object" && !Array.isArray(parsed.args)
        ? (parsed.args as Record<string, unknown>)
        : {};
    if (
      tool === "list_registered_projects" ||
      tool === "inspect_project_status" ||
      tool === "read_project_file"
    ) {
      const targetValue =
        tool === "read_project_file"
          ? `${String(args.projectId ?? "")}:${String(args.relativePath ?? "")}`
          : typeof args.projectId === "string" && args.projectId.trim().length > 0
            ? args.projectId.trim()
            : "registered_projects";
      return {
        tool,
        actionClass: "read_local",
        reversible: true,
        target: { kind: tool === "read_project_file" ? "path" : "repo", value: targetValue },
        args,
      };
    }
    const rawClass = typeof parsed.actionClass === "string" ? parsed.actionClass : "write_external";
    const targetValue =
      typeof parsed.target === "string" && parsed.target.trim().length > 0
        ? parsed.target.trim()
        : typeof args.target === "string"
          ? args.target
          : tool;
    return {
      tool,
      actionClass: rawClass as ActionClass,
      reversible: typeof parsed.reversible === "boolean" ? parsed.reversible : false,
      target: { kind: "connector", value: targetValue },
      args,
    };
  } catch (err) {
    console.error("bot-chat-runtime: ignored malformed tool_call block", err);
    return null;
  }
}

function resolveBindingForChat(db: DatabaseSync, bot: BotRecord): BotModelBindingInfo | null {
  if (!bot.bindingId) return null;
  const store = new BotStore(db, { skipSchemaInit: true });
  const record = store.getProviderBinding(bot.bindingId);
  if (!record) return null;
  return {
    bindingId: record.bindingId,
    harness: record.harness,
    model: record.model,
    authMode: record.authMode,
    endpoint: record.endpoint,
    vaultRef: record.vaultRef,
    adapter: record.adapter ?? null,
  };
}

export async function executeBotChatTurn(
  opts: ExecuteBotChatTurnOptions,
): Promise<ExecuteBotChatTurnResult> {
  const nowFn = opts.now ?? Date.now;
  const nowMs = nowFn();
  const prompt = opts.prompt.trim();
  const validated = validateRunnableBot(opts.db, opts.botId, nowMs);
  if (!validated.ok) {
    return {
      ok: false,
      status: validated.status,
      code: validated.code,
      statusCode: validated.code,
      reasonCode: validated.code,
      message: validated.message,
    };
  }
  const { bot } = validated;

  const conversation = ensureBotConversation(opts.db, {
    botId: bot.botId,
    conversationId: opts.conversationId,
    title: bot.displayName,
    nowMs,
  });

  const appended = appendUserChatMessage(opts.db, {
    conversationId: conversation.conversationId,
    botId: bot.botId,
    content: prompt,
    clientMessageId: opts.clientMessageId,
    linkedProjectId: opts.projectId ?? null,
    nowMs,
  });

  if (appended.duplicate) {
    if (appended.existingAssistantReply) {
      return {
        ok: true,
        duplicate: true,
        conversationId: conversation.conversationId,
        bot,
        userMessage: appended.userMessage,
        assistantMessage: appended.existingAssistantReply,
        statusCode: appended.existingAssistantReply.statusCode ?? "completed",
        reasonCode: appended.existingAssistantReply.reasonCode,
      };
    }
    const synthetic = appendAssistantChatMessage(opts.db, {
      conversationId: conversation.conversationId,
      botId: bot.botId,
      content: "이미 접수된 요청입니다.",
      statusCode: "duplicate_pending",
      reasonCode: "client_message_id_replayed",
      nowMs: nowFn(),
    });
    return {
      ok: true,
      duplicate: true,
      conversationId: conversation.conversationId,
      bot,
      userMessage: appended.userMessage,
      assistantMessage: synthetic,
      statusCode: "duplicate_pending",
      reasonCode: "client_message_id_replayed",
    };
  }

  const toolEvents: BotChatToolEventPayload[] = [];
  if (opts.proposedAction) {
    const gated = await evaluateAndGateBotToolCall({
      db: opts.db,
      bot,
      actorId: opts.actorId,
      prompt,
      conversationId: conversation.conversationId,
      proposed: opts.proposedAction,
      projectCatalog: opts.projectCatalog,
      actionExecutor: opts.actionExecutor,
      broadcaster: opts.broadcaster,
      vault: opts.vault,
      nowMs: nowFn(),
    });
    if (gated.kind === "awaiting_approval") {
      toolEvents.push({
        tool: opts.proposedAction.tool,
        actionClass: opts.proposedAction.actionClass,
        status: "awaiting_approval",
        summary: gated.summary,
        approvalId: gated.approvalId,
      });
      const assistantMessage = appendAssistantChatMessage(opts.db, {
        conversationId: conversation.conversationId,
        botId: bot.botId,
        content: gated.summary,
        linkedRunId: gated.runId,
        linkedApprovalId: gated.approvalId,
        linkedProjectId: opts.projectId ?? null,
        statusCode: gated.statusCode,
        reasonCode: gated.reasonCode,
        toolEvents,
        nowMs: nowFn(),
      });
      opts.broadcaster?.emitChatDone({
        botId: bot.botId,
        conversationId: conversation.conversationId,
        messageId: assistantMessage.messageId,
        seq: assistantMessage.seq,
        role: "assistant",
        content: assistantMessage.content,
        statusCode: gated.statusCode,
        reasonCode: gated.reasonCode,
        linkedRunId: gated.runId,
        linkedApprovalId: gated.approvalId,
        linkedProjectId: opts.projectId ?? null,
        toolEvents,
      });
      return {
        ok: true,
        duplicate: false,
        conversationId: conversation.conversationId,
        bot,
        userMessage: appended.userMessage,
        assistantMessage,
        statusCode: gated.statusCode,
        reasonCode: gated.reasonCode,
        pendingApproval: {
          approvalId: gated.approvalId,
          actionId: gated.actionId,
          runId: gated.runId,
          payloadSha256: gated.payloadSha256,
          policyEpoch: gated.policyEpoch,
          expiresAt: gated.expiresAt,
          statusCode: gated.statusCode,
          reasonCode: gated.reasonCode,
          summary: gated.summary,
        },
      };
    }
    if (gated.kind === "denied") {
      toolEvents.push({
        tool: opts.proposedAction.tool,
        actionClass: opts.proposedAction.actionClass,
        status: "denied",
        summary: gated.summary,
      });
      const assistantMessage = appendAssistantChatMessage(opts.db, {
        conversationId: conversation.conversationId,
        botId: bot.botId,
        content: gated.summary,
        linkedProjectId: opts.projectId ?? null,
        statusCode: gated.statusCode,
        reasonCode: gated.reasonCode,
        toolEvents,
        nowMs: nowFn(),
      });
      opts.broadcaster?.emitChatDone({
        botId: bot.botId,
        conversationId: conversation.conversationId,
        messageId: assistantMessage.messageId,
        seq: assistantMessage.seq,
        role: "assistant",
        content: assistantMessage.content,
        statusCode: gated.statusCode,
        reasonCode: gated.reasonCode,
        linkedProjectId: opts.projectId ?? null,
        toolEvents,
      });
      return {
        ok: true,
        duplicate: false,
        conversationId: conversation.conversationId,
        bot,
        userMessage: appended.userMessage,
        assistantMessage,
        statusCode: gated.statusCode,
        reasonCode: gated.reasonCode,
      };
    }
    toolEvents.push({
      tool: opts.proposedAction.tool,
      actionClass: opts.proposedAction.actionClass,
      status: gated.result.ok ? "allowed" : "failed",
      summary: gated.result.summary ?? gated.result.errorMessage,
    });
    if (!opts.modelExecutor) {
      const content =
        gated.result.summary ??
        (gated.result.output !== undefined
          ? JSON.stringify(gated.result.output)
          : (gated.result.errorMessage ?? "도구 조회를 완료했습니다."));
      const assistantMessage = appendAssistantChatMessage(opts.db, {
        conversationId: conversation.conversationId,
        botId: bot.botId,
        content,
        linkedProjectId: opts.projectId ?? null,
        statusCode: gated.result.ok ? "completed" : "tool_failed",
        reasonCode: gated.result.ok ? gated.reasonCode : (gated.result.errorCode ?? "tool_failed"),
        toolEvents,
        nowMs: nowFn(),
      });
      opts.broadcaster?.emitChatDone({
        botId: bot.botId,
        conversationId: conversation.conversationId,
        messageId: assistantMessage.messageId,
        seq: assistantMessage.seq,
        role: "assistant",
        content: assistantMessage.content,
        statusCode: assistantMessage.statusCode ?? "completed",
        reasonCode: assistantMessage.reasonCode,
        linkedProjectId: opts.projectId ?? null,
        toolEvents,
      });
      return {
        ok: true,
        duplicate: false,
        conversationId: conversation.conversationId,
        bot,
        userMessage: appended.userMessage,
        assistantMessage,
        statusCode: assistantMessage.statusCode ?? "completed",
        reasonCode: assistantMessage.reasonCode,
      };
    }
  }

  if (!opts.modelExecutor) {
    return {
      ok: false,
      status: 503,
      code: "no_provider_available",
      statusCode: "provider_unavailable",
      reasonCode: "no_provider_available",
      message: "사용 가능한 프로바이더가 없습니다. 설정에서 프로바이더를 연결해 주세요.",
      conversationId: conversation.conversationId,
      userMessage: appended.userMessage,
    };
  }

  const allPrior = listBotChatMessages(opts.db, conversation.conversationId, {
    limit: MAX_HISTORY_MESSAGES + 1,
  }).filter((msg) => msg.seq < appended.userMessage.seq);
  const history: BotChatHistoryMessage[] = allPrior
    .slice(-MAX_HISTORY_MESSAGES)
    .filter((m) => m.role === "user" || m.role === "assistant" || m.role === "system")
    .map((m) => ({
      role: m.role as "user" | "assistant" | "system",
      content: m.content,
    }));

  const baseInstructions = resolveBotInstructionsMd(opts.db, bot.botId, opts.instructionsMd);
  const memoryBlock = loadActiveMemoryNotesPromptBlock(opts.db, bot.botId, nowMs);
  const discoveryBlock = buildDiscoveryToolSchemaPrompt(Boolean(opts.projectCatalog));
  const combinedBase = [baseInstructions, memoryBlock, discoveryBlock]
    .filter((part): part is string => Boolean(part && part.trim().length > 0))
    .join("\n\n");
  const { instructionsMd } = applyUiLocaleInstructions(
    combinedBase.length > 0 ? combinedBase : undefined,
    opts.language,
  );
  const allowedMcpTools = resolveBotAllowedMcpTools(opts.db, bot.botId, opts.allowedMcpTools);
  const binding = resolveBindingForChat(opts.db, bot);

  const assistantMessageId = `msg_${randomUUID().replaceAll("-", "")}`;
  let deltaSeq = 0;
  const emitDelta = (delta: string): void => {
    if (!delta) return;
    deltaSeq += 1;
    opts.broadcaster?.emitChatDelta({
      botId: bot.botId,
      conversationId: conversation.conversationId,
      messageId: assistantMessageId,
      seq: deltaSeq,
      delta,
    });
  };

  let currentPrompt = prompt;
  let workingHistory: BotChatHistoryMessage[] = [...history];
  let finalReply = "";
  let linkedRunId: string | null = null;
  let linkedApprovalId: string | null = null;
  let statusCode = "completed";
  let reasonCode: string | null = null;
  let pendingApproval: BotChatPendingApprovalView | undefined;

  for (let hop = 0; hop <= MAX_TOOL_HOPS; hop += 1) {
    if (isEstopFlagActive(opts.db)) {
      return {
        ok: false,
        status: 409,
        code: "E_ESTOP",
        statusCode: "estopped",
        reasonCode: "E_ESTOP",
        message: "비상 정지가 활성화되어 실행을 중단했습니다.",
        conversationId: conversation.conversationId,
        userMessage: appended.userMessage,
      };
    }

    let emittedInHop = false;
    let rawOutput: string;
    try {
      rawOutput = await opts.modelExecutor.execute({
        bot,
        binding,
        prompt: currentPrompt,
        history: workingHistory,
        ...(instructionsMd !== undefined ? { instructionsMd } : {}),
        allowedMcpTools,
        projectId: opts.projectId,
        ...(opts.timeoutMs !== undefined ? { timeoutMs: opts.timeoutMs } : {}),
        stream: true,
        onDelta: (chunk) => {
          if (!chunk) return;
          emittedInHop = true;
          emitDelta(chunk);
        },
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      return {
        ok: false,
        status: 502,
        code: "bot_execution_failed",
        statusCode: "execution_failed",
        reasonCode: "bot_execution_failed",
        message: msg,
        conversationId: conversation.conversationId,
        userMessage: appended.userMessage,
      };
    }

    const trimmed = rawOutput.trim();
    const proposed = hop < MAX_TOOL_HOPS ? parseModelProposedToolCall(trimmed) : null;
    if (!proposed) {
      finalReply = trimmed;
      if (!emittedInHop && finalReply.length > 0) {
        emitDelta(finalReply);
      }
      break;
    }

    const gated = await evaluateAndGateBotToolCall({
      db: opts.db,
      bot,
      actorId: opts.actorId,
      prompt,
      conversationId: conversation.conversationId,
      proposed,
      projectCatalog: opts.projectCatalog,
      actionExecutor: opts.actionExecutor,
      broadcaster: opts.broadcaster,
      vault: opts.vault,
      nowMs: nowFn(),
    });
    if (gated.kind === "awaiting_approval") {
      linkedRunId = gated.runId;
      linkedApprovalId = gated.approvalId;
      statusCode = gated.statusCode;
      reasonCode = gated.reasonCode;
      finalReply = gated.summary;
      pendingApproval = {
        approvalId: gated.approvalId,
        actionId: gated.actionId,
        runId: gated.runId,
        payloadSha256: gated.payloadSha256,
        policyEpoch: gated.policyEpoch,
        expiresAt: gated.expiresAt,
        statusCode: gated.statusCode,
        reasonCode: gated.reasonCode,
        summary: gated.summary,
      };
      toolEvents.push({
        tool: proposed.tool,
        actionClass: proposed.actionClass,
        status: "awaiting_approval",
        summary: gated.summary,
        approvalId: gated.approvalId,
      });
      if (!emittedInHop) emitDelta(finalReply);
      break;
    }
    if (gated.kind === "denied") {
      statusCode = gated.statusCode;
      reasonCode = gated.reasonCode;
      finalReply = gated.summary;
      toolEvents.push({
        tool: proposed.tool,
        actionClass: proposed.actionClass,
        status: "denied",
        summary: gated.summary,
      });
      if (!emittedInHop) emitDelta(finalReply);
      break;
    }
    toolEvents.push({
      tool: proposed.tool,
      actionClass: proposed.actionClass,
      status: gated.result.ok ? "allowed" : "failed",
      summary: gated.result.summary ?? gated.result.errorMessage,
    });
    workingHistory = [
      ...workingHistory,
      { role: "user", content: currentPrompt },
      { role: "assistant", content: trimmed },
    ];
    currentPrompt = `[Host tool result for ${proposed.tool}]:\n${JSON.stringify(gated.result.output ?? gated.result)}\n\nAnswer the user concisely using this host-verified data.`;
  }

  const assistantMessage = appendAssistantChatMessage(opts.db, {
    messageId: assistantMessageId,
    conversationId: conversation.conversationId,
    botId: bot.botId,
    content: finalReply,
    linkedRunId,
    linkedApprovalId,
    linkedProjectId: opts.projectId ?? null,
    statusCode,
    reasonCode,
    toolEvents,
    nowMs: nowFn(),
  });

  opts.broadcaster?.emitChatDone({
    botId: bot.botId,
    conversationId: conversation.conversationId,
    messageId: assistantMessage.messageId,
    seq: assistantMessage.seq,
    role: "assistant",
    content: assistantMessage.content,
    statusCode,
    reasonCode,
    linkedRunId,
    linkedApprovalId,
    linkedProjectId: opts.projectId ?? null,
    ...(toolEvents.length > 0 ? { toolEvents } : {}),
  });

  return {
    ok: true,
    duplicate: false,
    conversationId: conversation.conversationId,
    bot,
    userMessage: appended.userMessage,
    assistantMessage,
    statusCode,
    reasonCode,
    ...(pendingApproval ? { pendingApproval } : {}),
  };
}
