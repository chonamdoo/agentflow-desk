import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { type BotChatToolEventPayload, QaRequestSummarySchema } from "@codeden/contracts";
import type { BotRecord } from "@codeden/contracts/bots";
import { deskBodyDigest, getReviewedRelease } from "@codeden/skill-bundle";
import type { QaSummaryReadPort } from "../../qa/service";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import {
  appendAssistantChatMessage,
  type BotChatMessageRecord,
  listBotChatMessages,
} from "../core/bot-chat-store";
import { BotStore } from "../core/bot-store";
import { isEstopFlagActive } from "../core/bot-validation";
import type { ArtifactVault } from "../receipts/receipt-validators";
import type { SkillTreeFsPort } from "../scenarios/scenario-ports";
import { type BotProposedToolCall, evaluateAndGateBotToolCall } from "./action-policy-gate";
import {
  buildBotRoleScopePrompt,
  type ExecuteBotChatTurnResult,
  parseModelProposedToolCall,
} from "./bot-chat-runtime";
import {
  type BotChatHistoryMessage,
  type BotModelBindingInfo,
  type BotModelExecutor,
  readBotProviderPreferenceFromDb,
} from "./bot-live-run";
import { applyUiLocaleInstructions } from "./locale-instructions";
import type { ProjectCatalogPort } from "./project-discovery";
import {
  type QaSummaryRenderOutcome,
  renderQaSummary,
  type SkillReleaseBinding,
} from "./qa-summary-tool";

const MAX_QA_HISTORY_MESSAGES = 40;

const QA_LOOKUP_TOOL_SCHEMA = Object.freeze({
  name: "get_qa_request",
  description: "Read-only lookup of a QA request summary by requestId.",
  actionClass: "read_local",
  parameters: {
    type: "object",
    properties: { requestId: { type: "string" } },
    required: ["requestId"],
    additionalProperties: false,
  },
});

export interface ExecuteQaSummaryTurnOptions {
  readonly db: DatabaseSync;
  readonly bot: BotRecord;
  readonly conversationId: string;
  readonly userMessage: BotChatMessageRecord;
  readonly prompt: string;
  readonly actorId: string;
  readonly skillReleaseBinding: SkillReleaseBinding;
  readonly verifiedSkillInstructionsMd?: string;
  readonly qaSummaryReadPort?: QaSummaryReadPort;
  readonly homeDir?: string;
  readonly skillTreeFs?: SkillTreeFsPort;
  readonly getReviewedSkillRelease?: typeof getReviewedRelease;
  readonly projectId?: string;
  readonly language?: string;
  readonly modelExecutor?: BotModelExecutor;
  readonly projectCatalog?: ProjectCatalogPort;
  readonly proposedAction?: BotProposedToolCall;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly vault?: ArtifactVault;
  readonly timeoutMs?: number;
  readonly initialToolEvents?: readonly BotChatToolEventPayload[];
  readonly nowFn: () => number;
}

function resolveBindingForQaChat(db: DatabaseSync, bot: BotRecord): BotModelBindingInfo | null {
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

function buildQaSummaryInstructions(opts: {
  readonly bot: BotRecord;
  readonly releaseVersion: string;
  readonly verifiedInstructionsMd: string;
  readonly language?: string;
}): string {
  const roleScopeBlock = buildBotRoleScopePrompt(opts.bot);
  const skillBlock = `## Skill: qa-summary (${opts.releaseVersion})\n${opts.verifiedInstructionsMd}`;
  const qaToolBlock = [
    "## Host Read-Only QA Lookup Tool",
    'When you need to inspect a QA request, emit a fenced `tool_call` JSON block: {"tool":"get_qa_request","args":{"requestId":"<id>"}}.',
    `Available read-only tool: ${JSON.stringify([QA_LOOKUP_TOOL_SCHEMA])}`,
  ].join("\n");
  const combined = [roleScopeBlock, skillBlock, qaToolBlock].join("\n\n");
  const { instructionsMd } = applyUiLocaleInstructions(combined, opts.language);
  return instructionsMd ?? combined;
}

function extractExecutorErrorCode(err: unknown): string {
  if (typeof err === "object" && err !== null && "code" in err) {
    const raw = (err as { readonly code?: unknown }).code;
    if (typeof raw === "string" && raw.trim().length > 0) {
      return raw.trim();
    }
  }
  return "bot_execution_failed";
}

function buildReleaseTag(binding: SkillReleaseBinding): string {
  return `qa-summary@${binding.version} (${binding.treeSha256.slice(0, 12)})`;
}

export async function executeQaSummaryTurn(
  opts: ExecuteQaSummaryTurnOptions,
): Promise<ExecuteBotChatTurnResult> {
  const { skillReleaseBinding } = opts;
  const skillId = skillReleaseBinding.releaseId.startsWith("desk/")
    ? skillReleaseBinding.releaseId.slice("desk/".length)
    : skillReleaseBinding.releaseId;
  const lookupRelease = opts.getReviewedSkillRelease ?? getReviewedRelease;
  const release = lookupRelease(skillId, skillReleaseBinding.version);
  if (!release || release.revoked || release.tree.sha256 !== skillReleaseBinding.treeSha256) {
    return {
      ok: false,
      status: 409,
      code: "skill_pin_mismatch",
      statusCode: "skill_pin_mismatch",
      reasonCode: "skill_pin_mismatch",
      message: "Verified QA release binding does not match an active reviewed release",
      conversationId: opts.conversationId,
      userMessage: opts.userMessage,
    };
  }

  if (opts.verifiedSkillInstructionsMd !== undefined) {
    const trimmedInstructions = opts.verifiedSkillInstructionsMd.trim();
    if (trimmedInstructions.length === 0) {
      return {
        ok: false,
        status: 409,
        code: "skill_instructions_unavailable",
        statusCode: "skill_instructions_unavailable",
        reasonCode: "skill_instructions_unavailable",
        message: "Verified QA skill instructions are empty",
        conversationId: opts.conversationId,
        userMessage: opts.userMessage,
      };
    }
    const digest = deskBodyDigest(trimmedInstructions);
    if (
      digest.algo !== release.body.algo ||
      digest.sha256 !== release.body.sha256 ||
      digest.bytes !== release.body.bytes
    ) {
      return {
        ok: false,
        status: 409,
        code: "skill_pin_mismatch",
        statusCode: "skill_pin_mismatch",
        reasonCode: "skill_pin_mismatch",
        message: "Verified QA skill instructions digest does not match reviewed release",
        conversationId: opts.conversationId,
        userMessage: opts.userMessage,
      };
    }
  }

  const releaseTag = buildReleaseTag(skillReleaseBinding);
  const toolEvents: BotChatToolEventPayload[] = [...(opts.initialToolEvents ?? [])];

  let proposed: BotProposedToolCall | null = opts.proposedAction ?? null;
  let outcome: QaSummaryRenderOutcome | null = null;
  let statusCode = "completed";
  let reasonCode: string | null = null;

  if (!proposed) {
    if (!opts.modelExecutor) {
      return {
        ok: false,
        status: 503,
        code: "no_provider_available",
        statusCode: "provider_unavailable",
        reasonCode: "no_provider_available",
        message: "사용 가능한 프로바이더가 없습니다. 설정에서 프로바이더를 연결해 주세요.",
        conversationId: opts.conversationId,
        userMessage: opts.userMessage,
      };
    }
    if (opts.verifiedSkillInstructionsMd === undefined) {
      return {
        ok: false,
        status: 409,
        code: "skill_instructions_unavailable",
        statusCode: "skill_instructions_unavailable",
        reasonCode: "skill_instructions_unavailable",
        message: "Verified QA skill instructions are unavailable",
        conversationId: opts.conversationId,
        userMessage: opts.userMessage,
      };
    }
    if (isEstopFlagActive(opts.db)) {
      return {
        ok: false,
        status: 409,
        code: "E_ESTOP",
        statusCode: "estopped",
        reasonCode: "E_ESTOP",
        message: "전체 봇 멈춤이 켜져 있어 실행을 중단했습니다.",
        conversationId: opts.conversationId,
        userMessage: opts.userMessage,
      };
    }

    const allPrior = listBotChatMessages(opts.db, opts.conversationId, {
      limit: MAX_QA_HISTORY_MESSAGES + 1,
    }).filter((msg) => msg.seq < opts.userMessage.seq);
    const history: BotChatHistoryMessage[] = allPrior
      .slice(-MAX_QA_HISTORY_MESSAGES)
      .filter((m) => m.role === "user" || m.role === "assistant" || m.role === "system")
      .map((m) => ({
        role: m.role as "user" | "assistant" | "system",
        content: m.content,
      }));

    const instructionsMd = buildQaSummaryInstructions({
      bot: opts.bot,
      releaseVersion: skillReleaseBinding.version,
      verifiedInstructionsMd: opts.verifiedSkillInstructionsMd,
      language: opts.language,
    });
    const binding = resolveBindingForQaChat(opts.db, opts.bot);
    const botPref = readBotProviderPreferenceFromDb(opts.db, opts.bot.botId);

    try {
      const rawOutput = await opts.modelExecutor.execute({
        bot: opts.bot,
        binding,
        prompt: opts.prompt,
        history,
        instructionsMd,
        allowedMcpTools: [],
        requiredCapabilities: ["textOnlyOneShot"],
        toolMode: "none",
        ...(botPref?.harness ? { preferredHarness: botPref.harness } : {}),
        ...(botPref?.model ? { preferredModel: botPref.model } : {}),
        projectId: opts.projectId,
        ...(opts.timeoutMs !== undefined ? { timeoutMs: opts.timeoutMs } : {}),
        stream: false,
      });
      proposed = parseModelProposedToolCall(rawOutput.trim());
      if (!proposed) {
        outcome = { kind: "no_tool_call" };
        statusCode = "no_tool_call";
        reasonCode = "no_tool_call";
        toolEvents.push({
          tool: "qa-summary",
          actionClass: "read_local",
          status: "failed",
          summary: `${releaseTag}: no_tool_call`,
        });
      }
    } catch (err) {
      const code = extractExecutorErrorCode(err);
      outcome = { kind: "denied", code };
      statusCode =
        code === "capability_unavailable" ? "capability_unavailable" : "execution_failed";
      reasonCode = code;
      toolEvents.push({
        tool: "qa-summary",
        actionClass: "read_local",
        status: "denied",
        summary: `${releaseTag}: ${code}`,
      });
    }
  }

  if (proposed && outcome === null) {
    const gated = await evaluateAndGateBotToolCall({
      db: opts.db,
      bot: opts.bot,
      actorId: opts.actorId,
      prompt: opts.prompt,
      conversationId: opts.conversationId,
      proposed,
      skillReleaseBinding,
      qaSummaryReadPort: opts.qaSummaryReadPort,
      homeDir: opts.homeDir,
      skillTreeFs: opts.skillTreeFs,
      getReviewedSkillRelease: opts.getReviewedSkillRelease,
      projectId: opts.projectId,
      language: opts.language,
      projectCatalog: opts.projectCatalog,
      broadcaster: opts.broadcaster,
      vault: opts.vault,
      timeoutMs: opts.timeoutMs,
      nowMs: opts.nowFn(),
    });

    if (gated.kind === "denied") {
      outcome = { kind: "denied", code: gated.reasonCode };
      statusCode = gated.statusCode;
      reasonCode = gated.reasonCode;
      toolEvents.push({
        tool: proposed.tool,
        actionClass: gated.actionClass,
        status: "denied",
        summary: `${releaseTag}: ${gated.reasonCode}`,
      });
    } else if (gated.kind === "awaiting_approval") {
      outcome = { kind: "denied", code: "qa_lookup_not_permitted" };
      statusCode = "action_denied";
      reasonCode = "qa_lookup_not_permitted";
      toolEvents.push({
        tool: proposed.tool,
        actionClass: gated.actionClass,
        status: "denied",
        summary: `${releaseTag}: qa_lookup_not_permitted`,
      });
    } else if (!gated.result.ok) {
      const errCode = gated.result.errorCode ?? "tool_failed";
      outcome =
        errCode === "qa_request_unavailable"
          ? { kind: "unavailable", code: "qa_request_unavailable" }
          : { kind: "denied", code: errCode };
      statusCode = "tool_failed";
      reasonCode = errCode;
      toolEvents.push({
        tool: proposed.tool,
        actionClass: gated.actionClass,
        status: "failed",
        summary: `${releaseTag}: ${errCode}`,
      });
    } else {
      const parsedSummary = QaRequestSummarySchema.safeParse(gated.result.output);
      if (parsedSummary.success) {
        outcome = { kind: "summary", summary: parsedSummary.data };
        statusCode = "completed";
        reasonCode = gated.reasonCode;
        toolEvents.push({
          tool: proposed.tool,
          actionClass: gated.actionClass,
          status: "allowed",
          summary: releaseTag,
        });
      } else {
        outcome = { kind: "denied", code: "invalid_qa_summary" };
        statusCode = "tool_failed";
        reasonCode = "invalid_qa_summary";
        toolEvents.push({
          tool: proposed.tool,
          actionClass: gated.actionClass,
          status: "failed",
          summary: `${releaseTag}: invalid_qa_summary`,
        });
      }
    }
  }

  const finalOutcome: QaSummaryRenderOutcome = outcome ?? { kind: "no_tool_call" };
  const rendered = renderQaSummary(finalOutcome, opts.language);
  const assistantMessageId = `msg_${randomUUID().replaceAll("-", "")}`;

  if (rendered.length > 0) {
    opts.broadcaster?.emitChatDelta({
      botId: opts.bot.botId,
      conversationId: opts.conversationId,
      messageId: assistantMessageId,
      seq: 1,
      delta: rendered,
    });
  }

  const assistantMessage = appendAssistantChatMessage(opts.db, {
    messageId: assistantMessageId,
    conversationId: opts.conversationId,
    botId: opts.bot.botId,
    content: rendered,
    linkedProjectId: opts.projectId ?? null,
    statusCode,
    reasonCode,
    toolEvents,
    nowMs: opts.nowFn(),
  });

  opts.broadcaster?.emitChatDone({
    botId: opts.bot.botId,
    conversationId: opts.conversationId,
    messageId: assistantMessage.messageId,
    seq: assistantMessage.seq,
    role: "assistant",
    content: assistantMessage.content,
    statusCode,
    reasonCode,
    linkedProjectId: opts.projectId ?? null,
    ...(toolEvents.length > 0 ? { toolEvents } : {}),
  });

  return {
    ok: true,
    duplicate: false,
    conversationId: opts.conversationId,
    bot: opts.bot,
    userMessage: opts.userMessage,
    assistantMessage,
    statusCode,
    reasonCode,
  };
}
