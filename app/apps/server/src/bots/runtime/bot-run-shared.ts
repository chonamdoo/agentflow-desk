import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { BotRecord } from "@codeden/contracts/bots";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import { consumeApprovalRecord } from "../core/bot-approvals-store";
import { BotStore } from "../core/bot-store";
import { isEstopFlagActive } from "../core/bot-validation";
import type { ArtifactVault } from "../receipts/receipt-validators";
import { BOT_RUN_DOMAINS, type BotRunDomain, BotRunRuntime, runInSavepointTx } from "./run-fsm";

export interface BotRunSummary {
  readonly runId: string;
  readonly botId: string;
  readonly state: string;
  readonly prompt: string;
  readonly summary: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface ArtifactPutVault extends ArtifactVault {
  put(content: Buffer | string): { readonly vaultRef: string; readonly sha256: string };
}

export interface ExecuteBotRunOptions {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly prompt: string;
  readonly projectId?: string;
  readonly actorId: string;
  readonly vault?: ArtifactVault;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly now?: () => number;
}

export type ExecuteBotRunError = {
  readonly ok: false;
  readonly status: 404 | 409;
  readonly code: string;
  readonly message: string;
};

export type ExecuteBotRunResult =
  | { readonly ok: true; readonly run: BotRunSummary; readonly bot: BotRecord }
  | ExecuteBotRunError;

const VALID_RUN_DOMAINS = new Set<string>(BOT_RUN_DOMAINS);
const PROMPT_CHUNK_CHARS = 3500;

export function hasSqliteTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

export function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

export function mapRoleToRunDomain(role: string): BotRunDomain {
  const normalized = role.trim().toLowerCase();
  if (VALID_RUN_DOMAINS.has(normalized)) return normalized as BotRunDomain;
  if (normalized.includes("research")) return "research";
  if (normalized.includes("content") || normalized.includes("studio")) return "studio";
  if (normalized.includes("inbox") || normalized.includes("mail")) return "inbox";
  if (normalized.includes("calendar")) return "calendar";
  if (normalized.includes("data") || normalized.includes("finance")) return "finance";
  if (normalized.includes("browser")) return "browser_ops";
  if (normalized.includes("crm")) return "crm";
  if (normalized.includes("hardware")) return "hardware";
  return "custom";
}

export function splitPromptChunks(prompt: string): string[] {
  const chunks: string[] = [];
  for (let i = 0; i < prompt.length; i += PROMPT_CHUNK_CHARS) {
    chunks.push(prompt.slice(i, i + PROMPT_CHUNK_CHARS));
  }
  return chunks.length > 0 ? chunks : [""];
}

export function storeDeliverableArtifact(
  vault: ArtifactVault,
  deliverableId: string,
  content: string,
): { readonly vaultRef: string; readonly sha256: string } {
  const maybePut = vault as Partial<ArtifactPutVault>;
  if (typeof maybePut.put === "function" && maybePut.put.length <= 1) {
    const stored = maybePut.put(content);
    return { vaultRef: stored.vaultRef, sha256: stored.sha256 };
  }
  if ("put" in vault && typeof (vault as { put?: unknown }).put === "function") {
    const stored = (
      vault as { put: (ref: string, data: Buffer | string) => { vaultRef: string; sha256: string } }
    ).put(`mem:${deliverableId}`, content);
    return { vaultRef: stored.vaultRef, sha256: stored.sha256 };
  }
  throw new Error("Unsupported vault implementation");
}

export function buildPromptPreview(prompt: string, max = 140): string {
  const singleLine = prompt.replace(/\s+/g, " ").trim();
  return singleLine.length > max ? `${singleLine.slice(0, max - 3)}...` : singleLine;
}

export function validateRunnableBot(
  db: DatabaseSync,
  botId: string,
  nowMs: number,
):
  | { readonly ok: true; readonly bot: BotRecord; readonly botStore: BotStore }
  | ExecuteBotRunError {
  if (isEstopFlagActive(db)) {
    return {
      ok: false,
      status: 409,
      code: "E_ESTOP",
      message: "Bot execution blocked while E-Stop is active",
    };
  }

  const botStore = new BotStore(db, { skipSchemaInit: true, now: () => nowMs });
  const bot = botStore.getBot(botId);
  if (!bot) {
    return { ok: false, status: 404, code: "bot_not_found", message: "Bot not found" };
  }
  if (bot.state === "archived") {
    return {
      ok: false,
      status: 409,
      code: "bot_archived",
      message: "Archived bots cannot execute runs",
    };
  }
  if (bot.state === "paused") {
    return {
      ok: false,
      status: 409,
      code: "bot_paused",
      message: "Paused bots cannot execute runs",
    };
  }
  if (bot.state === "estopped") {
    return {
      ok: false,
      status: 409,
      code: "E_ESTOP",
      message: "Bot execution blocked while bot is estopped",
    };
  }
  return { ok: true, bot, botStore };
}

export function createBotRunRuntime(
  db: DatabaseSync,
  vault: ArtifactVault,
  now: () => number,
): BotRunRuntime {
  const skipSchemaInit = hasSqliteTable(db, "bot_runs");
  return new BotRunRuntime(db, {
    vault,
    now,
    skipSchemaInit,
    approvalConsumer: {
      consume(req) {
        const res = consumeApprovalRecord(db, {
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
}

export function appendPromptChunks(
  runtime: BotRunRuntime,
  runId: string,
  prompt: string,
  projectId?: string,
): void {
  const chunks = splitPromptChunks(prompt);
  for (let i = 0; i < chunks.length; i += 1) {
    runtime.appendEvent(runId, i === 0 ? "run.prompt" : "run.prompt_chunk", {
      prompt: chunks[i],
      chunkIndex: i,
      totalChunks: chunks.length,
      ...(i === 0 && projectId ? { projectId } : {}),
    });
  }
}

export function executeL0NeedsYouGate(opts: {
  readonly db: DatabaseSync;
  readonly runtime: BotRunRuntime;
  readonly bot: BotRecord;
  readonly runId: string;
  readonly chainId: string;
  readonly actorId: string;
  readonly prompt: string;
  readonly preview: string;
  readonly projectId?: string;
  readonly broadcaster?: BotRealtimeBroadcaster;
}): { readonly ok: true; readonly run: BotRunSummary; readonly bot: BotRecord } {
  const { db, runtime, bot, runId, chainId, actorId, prompt, preview, projectId } = opts;
  const outcome = runInSavepointTx(db, () => {
    runtime.createRun({
      runId,
      botId: bot.botId,
      domain: mapRoleToRunDomain(bot.role),
      chainId,
      rootPrincipal: actorId,
      taint: false,
      authorityCeiling: bot.autonomyLevel,
      policyEpoch: bot.policyEpoch,
    });
    appendPromptChunks(runtime, runId, prompt, projectId);
    const summary = `Owner confirmation required (L0): "${preview}"${projectId ? ` [project: ${projectId}]` : ""}`;
    const pausedRun = runtime.transitionRun(runId, "NEEDS_YOU", {
      reasonCode: "l0_owner_confirmation_required",
      metadata: { projectId: projectId ?? null, summary },
    });
    runtime.appendEvent(runId, "run.outcome", {
      state: pausedRun.state,
      summary,
      projectId: projectId ?? null,
    });
    return { run: pausedRun, summary };
  });

  opts.broadcaster?.emitBotStatusChanged({
    botId: bot.botId,
    runId: outcome.run.runId,
    previousState: bot.state,
    state: outcome.run.state,
    reason: "l0_owner_confirmation_required",
  });

  return {
    ok: true,
    bot,
    run: {
      runId: outcome.run.runId,
      botId: outcome.run.botId,
      state: outcome.run.state,
      prompt,
      summary: outcome.summary,
      createdAt: outcome.run.createdAt,
      updatedAt: outcome.run.updatedAt,
    },
  };
}

export function startBotRunWithStep(opts: {
  readonly db: DatabaseSync;
  readonly runtime: BotRunRuntime;
  readonly bot: BotRecord;
  readonly runId: string;
  readonly chainId: string;
  readonly stepId: string;
  readonly stepKind: "tool" | "llm_turn";
  readonly actionClass?: string;
  readonly sideEffect?: boolean;
  readonly actorId: string;
  readonly prompt: string;
  readonly projectId?: string;
  readonly reasonCode: string;
}): void {
  const { db, runtime, bot, runId, chainId, stepId, stepKind, actorId, prompt, projectId } = opts;
  runInSavepointTx(db, () => {
    runtime.createRun({
      runId,
      botId: bot.botId,
      domain: mapRoleToRunDomain(bot.role),
      chainId,
      rootPrincipal: actorId,
      taint: false,
      authorityCeiling: bot.autonomyLevel,
      policyEpoch: bot.policyEpoch,
    });
    appendPromptChunks(runtime, runId, prompt, projectId);
    runtime.transitionRun(runId, "RUNNING", { reasonCode: opts.reasonCode });
    runtime.planStep({
      stepId,
      runId,
      kind: stepKind,
      actionClass: opts.actionClass ?? "read_local",
      sideEffect: opts.sideEffect ?? false,
      inputSha256: sha256Hex(prompt),
    });
    runtime.startStep(stepId);
  });
}
