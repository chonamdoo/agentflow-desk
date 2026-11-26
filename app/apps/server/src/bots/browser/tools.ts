import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  BOT_BROWSER_INTERACT_CAPABILITY,
  BOT_BROWSER_READ_CAPABILITY,
  type BotBrowserWallEvent,
  stableStringify,
} from "@codeden/contracts/bots";
import { z } from "zod";
import {
  type AnyServerTool,
  defineTool,
  type ServerToolContext,
  type ToolAvailabilityContext,
  ToolError,
} from "../../mcp/define";
import { ToolRegistry } from "../../mcp/registry";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import type { AppServices } from "../../services/container";
import { consumeApprovalRecord, createApprovalRequestRecord } from "../core/bot-approvals-store";
import { isEphemeralBotExpired, isEstopFlagActive } from "../core/bot-validation";
import { GENERAL_APPROVAL_TTL_SEC } from "../policy/policy-engine";
import { sha256Hex } from "../runtime/bot-run-shared";
import type { LazyToolCatalog } from "../tool-catalog/lazy-tool-catalog";
import { BotBrowserError } from "./launcher";
import type { BotBrowserManager } from "./manager";
import type { BotBrowserActionResult } from "./session";
import { sanitizeUntrustedWebText, wrapUntrustedWebContent } from "./untrusted-framing";

const BOT_SESSION_PREFIX_RE = /^bot:([a-zA-Z0-9_-]{1,128})(?::|$)/;

const SECRET_EXFIL_PATTERNS: ReadonlyArray<RegExp> = [
  /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/,
  /\bsk-(?:proj|live|test|ant)-[A-Za-z0-9_-]{16,}\b/,
  /\bgh[pousr]_[A-Za-z0-9]{20,}\b/,
  /\bAIza[0-9A-Za-z_-]{20,}\b/,
  /\bxox[baprs]-[0-9A-Za-z-]{16,}\b/,
];

export interface BotBrowserToolDeps {
  readonly manager: BotBrowserManager;
  readonly db?: DatabaseSync;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly now?: () => number;
}

interface BotDbContext {
  readonly botId: string;
  readonly runId: string | null;
  readonly policyEpoch: number;
  readonly hasRead: boolean;
  readonly hasInteract: boolean;
}

function jsonOutput(payload: Record<string, unknown>): Record<string, unknown> {
  return payload;
}

function hasTable(db: DatabaseSync, tableName: string): boolean {
  const row = db
    .prepare("SELECT 1 AS ok FROM sqlite_master WHERE type = 'table' AND name = ?")
    .get(tableName) as { ok?: number } | undefined;
  return row?.ok === 1;
}

function readDeskFlag(db: DatabaseSync, key: string): string | null {
  if (!hasTable(db, "desk_flags")) return null;
  const row = db.prepare("SELECT value FROM desk_flags WHERE key = ? LIMIT 1").get(key) as
    | { value?: string }
    | undefined;
  return typeof row?.value === "string" ? row.value : null;
}

function resolveCallerBotId(sessionId: string | null | undefined, explicitBotId?: string): string {
  const match = sessionId ? BOT_SESSION_PREFIX_RE.exec(sessionId) : null;
  if (match?.[1]) {
    if (explicitBotId && explicitBotId !== match[1]) {
      throw new ToolError("[forbidden] Cross-bot browser access is denied");
    }
    return match[1];
  }
  if (explicitBotId && /^[a-zA-Z0-9_-]{1,128}$/.test(explicitBotId)) {
    return explicitBotId;
  }
  throw new ToolError("[forbidden] Bot browser tools require a bot session context");
}

function resolveBotDbContext(
  deps: BotBrowserToolDeps,
  botId: string,
  requiresInteract: boolean,
  explicitRunId?: string,
): BotDbContext {
  const db = deps.db;
  if (!db) {
    return {
      botId,
      runId: explicitRunId ?? null,
      policyEpoch: 1,
      hasRead: true,
      hasInteract: true,
    };
  }

  if (hasTable(db, "desk_flags")) {
    if (isEstopFlagActive(db)) {
      throw new ToolError("[estop_active] Global estop is active; bot browser halted");
    }
    if (
      readDeskFlag(db, "post_restore_sanitized") === "1" ||
      readDeskFlag(db, "boot_hold") === "1"
    ) {
      throw new ToolError("[boot_hold_active] Post-restore boot hold is active");
    }
  }

  const bot = db
    .prepare("SELECT bot_id, kind, state, policy_epoch, expires_at FROM bots WHERE bot_id = ?")
    .get(botId) as
    | {
        bot_id: string;
        kind: string;
        state: string;
        policy_epoch: number;
        expires_at: number | null;
      }
    | undefined;

  if (!bot) {
    throw new ToolError(`[bot_not_found] Bot '${botId}' not found`);
  }
  if (bot.state !== "active") {
    throw new ToolError(`[bot_not_active] Bot '${botId}' is ${bot.state}`);
  }
  const nowMs = (deps.now ?? Date.now)();
  if (isEphemeralBotExpired({ kind: bot.kind, expiresAt: bot.expires_at }, nowMs)) {
    throw new ToolError(`[bot_expired] Bot '${botId}' has expired`);
  }

  const capRows = db
    .prepare("SELECT capability FROM bot_capabilities WHERE bot_id = ?")
    .all(botId) as Array<{ capability: string }>;
  const capSet = new Set(capRows.map((r) => r.capability));
  const hasRead = capSet.has(BOT_BROWSER_READ_CAPABILITY);
  const hasInteract = capSet.has(BOT_BROWSER_INTERACT_CAPABILITY);
  if (!hasRead) {
    throw new ToolError("[capability_denied] Bot lacks 'browser.read' capability");
  }
  if (requiresInteract && !hasInteract) {
    throw new ToolError("[capability_denied] Bot lacks 'browser.interact' capability");
  }

  let runId = explicitRunId ?? null;
  if (hasTable(db, "bot_runs")) {
    if (runId) {
      const explicitRun = db
        .prepare("SELECT run_id, state FROM bot_runs WHERE run_id = ? AND bot_id = ?")
        .get(runId, botId) as { run_id: string; state: string } | undefined;
      if (!explicitRun) {
        throw new ToolError(`[run_not_found] Run '${runId}' not found for bot '${botId}'`);
      }
    } else {
      const activeRun = db
        .prepare(
          `SELECT run_id FROM bot_runs
           WHERE bot_id = ? AND state IN ('RUNNING', 'PRECHECK', 'WAITING_APPROVAL', 'WAITING_HUMAN_WALL')
           ORDER BY updated_at DESC LIMIT 1`,
        )
        .get(botId) as { run_id: string } | undefined;
      runId = activeRun?.run_id ?? null;
    }
  }

  return {
    botId,
    runId,
    policyEpoch: bot.policy_epoch,
    hasRead,
    hasInteract,
  };
}

function escalateRunWebTaint(deps: BotBrowserToolDeps, ctx: BotDbContext): void {
  const db = deps.db;
  if (!db || !ctx.runId || !hasTable(db, "bot_runs")) return;
  const nowMs = (deps.now ?? Date.now)();
  db.prepare(
    `UPDATE bot_runs
     SET taint = 1,
         authority_ceiling = MIN(authority_ceiling, 1),
         updated_at = ?
     WHERE run_id = ? AND bot_id = ?`,
  ).run(nowMs, ctx.runId, ctx.botId);
}

function transitionRunOnWall(deps: BotBrowserToolDeps, ctx: BotDbContext, nowMs: number): void {
  const db = deps.db;
  if (!db || !ctx.runId || !hasTable(db, "bot_runs")) return;
  db.prepare(
    `UPDATE bot_runs
     SET state = 'WAITING_HUMAN_WALL',
         taint = 1,
         authority_ceiling = MIN(authority_ceiling, 1),
         updated_at = ?
     WHERE run_id = ? AND bot_id = ? AND state IN ('QUEUED', 'PRECHECK', 'RUNNING', 'WAITING_APPROVAL')`,
  ).run(nowMs, ctx.runId, ctx.botId);
}

function assertNoSecretMaterialInBrowserInput(text: string): void {
  for (const pattern of SECRET_EXFIL_PATTERNS) {
    if (pattern.test(text)) {
      throw new ToolError(
        "[secret_input_blocked] Refusing to type sensitive token or private key material into a web page",
      );
    }
  }
}

function normalizeBrowserToolError(error: unknown): never {
  if (error instanceof ToolError) {
    throw error;
  }
  if (error instanceof BotBrowserError) {
    throw new ToolError(`[${error.code}] ${error.message}`);
  }
  if (error && typeof error === "object" && "code" in error && typeof error.code === "string") {
    const message = error instanceof Error ? error.message : String(error);
    throw new ToolError(`[${error.code}] ${message}`);
  }
  const message = error instanceof Error ? error.message : String(error);
  throw new ToolError(`[browser_error] ${message}`);
}

async function handleDetectedWallIfAny(
  deps: BotBrowserToolDeps,
  ctx: BotDbContext,
  kind: "open" | "snapshot" | "screenshot" | "extract" | "click" | "type",
  result: {
    readonly url: string;
    readonly origin: string;
    readonly title?: string;
    readonly wall: BotBrowserActionResult["wall"];
  },
  existingArtifactId?: string,
): Promise<Record<string, unknown> | null> {
  if (!result.wall.detected) {
    return null;
  }
  const nowMs = (deps.now ?? Date.now)();
  const nowIso = new Date(nowMs).toISOString();
  let artifactId = existingArtifactId ?? null;
  if (!artifactId) {
    const session = deps.manager.getActiveSession(ctx.botId);
    if (session && !session.isClosed) {
      const shot = await session.screenshot().catch(() => null);
      if (shot) {
        const saved = deps.manager.saveScreenshotArtifact(ctx.botId, shot.png);
        artifactId = saved.artifactId;
        deps.manager.emitScreenshot({
          botId: ctx.botId,
          runId: ctx.runId,
          artifactId: saved.artifactId,
          url: shot.url,
          origin: shot.origin,
          width: shot.width,
          height: shot.height,
          redacted: shot.redacted,
          capturedAt: nowIso,
        });
      }
    }
  }

  transitionRunOnWall(deps, ctx, nowMs);

  const message = `Human review required: ${result.wall.kind} wall detected on ${result.wall.siteEtld1}. Bot stopped without bypassing.`;
  const wallEvent: BotBrowserWallEvent = {
    botId: ctx.botId,
    runId: ctx.runId,
    wallKind: result.wall.kind,
    url: result.url,
    origin: result.origin,
    siteEtld1: result.wall.siteEtld1,
    signal: result.wall.signal,
    artifactId,
    message,
    at: nowIso,
  };
  deps.manager.emitWall(wallEvent);
  deps.manager.emitStep({
    botId: ctx.botId,
    runId: ctx.runId,
    stepId: `step_${randomUUID().replaceAll("-", "")}`,
    kind,
    url: result.url,
    origin: result.origin,
    title: result.title?.slice(0, 240),
    status: "blocked_wall",
    summary: message,
    ...(artifactId ? { artifactId } : {}),
    wallKind: result.wall.kind,
    at: nowIso,
  });

  return {
    ok: false,
    wallDetected: true,
    status: "waiting_human_wall",
    wallKind: result.wall.kind,
    siteEtld1: result.wall.siteEtld1,
    signal: result.wall.signal,
    url: result.url,
    origin: result.origin,
    artifactId,
    message,
  };
}

function isCapabilityEnabledForCaller(
  deps: BotBrowserToolDeps,
  caller: ToolAvailabilityContext | undefined,
  requiresInteract: boolean,
): boolean {
  const match = caller?.sessionId ? BOT_SESSION_PREFIX_RE.exec(caller.sessionId) : null;
  const botId = match?.[1];
  if (!botId) {
    return !deps.db;
  }
  const policy = deps.manager.readBotPolicyConfig(botId);
  return requiresInteract ? policy.hasRead && policy.hasInteract : policy.hasRead;
}

function requireMutatingApproval(
  deps: BotBrowserToolDeps,
  ctx: BotDbContext,
  opts: {
    readonly tool: "browser_click" | "browser_type";
    readonly url: string;
    readonly origin: string;
    readonly targetHash: string;
    readonly targetSummary: string;
    readonly payloadSha256: string;
    readonly approvalId?: string;
  },
):
  | { readonly approved: true }
  | { readonly approved: false; readonly response: Record<string, unknown> } {
  const db = deps.db;
  const nowMs = (deps.now ?? Date.now)();
  const nowIso = new Date(nowMs).toISOString();

  if (!db) {
    throw new ToolError(
      "[approval_required] Mutating bot browser action requires approval persistence",
    );
  }

  if (opts.approvalId) {
    const existing = db
      .prepare(
        `SELECT approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status
         FROM bot_approvals WHERE approval_id = ?`,
      )
      .get(opts.approvalId) as
      | {
          approval_id: string;
          bot_id: string;
          run_id: string;
          action_id: string;
          action_class: string;
          payload_sha256: string;
          policy_epoch: number;
          status: string;
        }
      | undefined;

    if (!existing || existing.bot_id !== ctx.botId) {
      throw new ToolError(`[approval_not_found] Approval '${opts.approvalId}' not found`);
    }
    if (existing.payload_sha256 !== opts.payloadSha256) {
      throw new ToolError(
        "[browser_target_changed] Live page target or URL changed since approval; request fresh confirmation",
      );
    }
    const consumed = consumeApprovalRecord(db, {
      approvalId: existing.approval_id,
      botId: ctx.botId,
      runId: existing.run_id,
      actionId: existing.action_id,
      actionClass: existing.action_class,
      payloadSha256: opts.payloadSha256,
      policyEpoch: ctx.policyEpoch,
      nowMs,
    });
    if (!consumed.consumed) {
      throw new ToolError(
        `[approval_not_consumable] Approval '${opts.approvalId}' cannot be consumed (${consumed.reason})`,
      );
    }
    return { approved: true };
  }

  const runId = ctx.runId ?? `browser_run_${randomUUID().replaceAll("-", "")}`;
  const actionId = `act_${randomUUID().replaceAll("-", "")}`;
  const approvalId = `apr-${randomUUID()}`;
  const approval = createApprovalRequestRecord(
    db,
    {
      approvalId,
      botId: ctx.botId,
      runId,
      actionId,
      actionClass: "write_external",
      reversible: false,
      tainted: true,
      payloadSha256: opts.payloadSha256,
      ttlSec: GENERAL_APPROVAL_TTL_SEC,
      summary: {
        tool: opts.tool,
        target: `${opts.origin} ${opts.targetSummary}`.slice(0, 120),
      },
    },
    nowMs,
  );

  deps.broadcaster?.emitApprovalCreated({
    approvalId: approval.approvalId,
    botId: ctx.botId,
    runId: approval.runId,
    actionId: approval.actionId,
    actionClass: "write_external",
    reversible: false,
    tainted: true,
    policyEpoch: approval.policyEpoch,
    expiresAt: new Date(approval.expiresAt).toISOString(),
  });

  deps.manager.emitStep({
    botId: ctx.botId,
    runId: ctx.runId,
    stepId: `step_${randomUUID().replaceAll("-", "")}`,
    kind: opts.tool === "browser_click" ? "click" : "type",
    url: opts.url,
    origin: opts.origin,
    status: "waiting_approval",
    summary: opts.targetSummary.slice(0, 512),
    at: nowIso,
  });

  return {
    approved: false,
    response: {
      ok: false,
      status: "awaiting_approval",
      approvalId: approval.approvalId,
      payloadSha256: opts.payloadSha256,
      targetSummary: opts.targetSummary,
      url: opts.url,
      origin: opts.origin,
      message: "Approval required before mutating the web page.",
    },
  };
}

const openInput = z.object({
  url: z.string().min(1).max(2048),
  waitUntil: z.enum(["domcontentloaded", "load", "networkidle"]).optional(),
  botId: z.string().min(1).max(128).optional(),
  runId: z.string().min(1).max(128).optional(),
});

const snapshotInput = z.object({
  scope: z.string().min(1).max(256).optional(),
  maxChars: z.int().min(500).max(100_000).optional(),
  botId: z.string().min(1).max(128).optional(),
  runId: z.string().min(1).max(128).optional(),
});

const screenshotInput = z.object({
  fullPage: z.boolean().optional(),
  ref: z.string().min(1).max(32).optional(),
  botId: z.string().min(1).max(128).optional(),
  runId: z.string().min(1).max(128).optional(),
});

const extractInput = z.object({
  selector: z.string().min(1).max(256).optional(),
  mode: z.enum(["text", "links", "table"]).optional(),
  maxChars: z.int().min(200).max(50_000).optional(),
  botId: z.string().min(1).max(128).optional(),
  runId: z.string().min(1).max(128).optional(),
});

const clickInput = z.object({
  ref: z.string().min(1).max(32),
  button: z.enum(["left", "middle", "right"]).optional(),
  doubleClick: z.boolean().optional(),
  approvalId: z.string().min(1).max(128).optional(),
  botId: z.string().min(1).max(128).optional(),
  runId: z.string().min(1).max(128).optional(),
});

const typeInput = z.object({
  ref: z.string().min(1).max(32),
  text: z.string().max(4096),
  submit: z.boolean().optional(),
  approvalId: z.string().min(1).max(128).optional(),
  botId: z.string().min(1).max(128).optional(),
  runId: z.string().min(1).max(128).optional(),
});

const closeInput = z.object({
  botId: z.string().min(1).max(128).optional(),
  runId: z.string().min(1).max(128).optional(),
});

function createBotBrowserTools(deps: BotBrowserToolDeps): AnyServerTool[] {
  const now = deps.now ?? Date.now;

  const browserOpen = defineTool({
    name: "browser_open",
    description:
      "Open an http(s) URL in the bot's isolated built-in browser. Always blocks loopback, private/IMDS networks, and CAPTCHA walls.",
    roles: ["agent"],
    scope: "session",
    input: openInput,
    isAvailable: (_services, caller) => isCapabilityEnabledForCaller(deps, caller, false),
    async handler(args, ctxInput: ServerToolContext<"session">) {
      const botId = resolveCallerBotId(ctxInput.sessionId ?? ctxInput.mcpSessionId, args.botId);
      const ctx = resolveBotDbContext(deps, botId, false, args.runId);
      try {
        const session = await deps.manager.getOrCreateSession(botId);
        const result = await session.open(args.url, args.waitUntil ?? "domcontentloaded");
        escalateRunWebTaint(deps, ctx);
        const wallPayload = await handleDetectedWallIfAny(deps, ctx, "open", result);
        if (wallPayload) return jsonOutput(wallPayload);
        deps.manager.emitStep({
          botId,
          runId: ctx.runId,
          stepId: `step_${randomUUID().replaceAll("-", "")}`,
          kind: "open",
          url: result.url,
          origin: result.origin,
          title: result.title.slice(0, 240),
          status: "succeeded",
          summary: result.statusCode ? `HTTP ${result.statusCode}` : "opened",
          at: new Date(now()).toISOString(),
        });
        return jsonOutput({
          ok: true,
          url: result.url,
          origin: result.origin,
          title: result.title,
          statusCode: result.statusCode,
          taint: 1,
        });
      } catch (error) {
        normalizeBrowserToolError(error);
      }
    },
  });

  const browserSnapshot = defineTool({
    name: "browser_snapshot",
    description:
      "Capture an untrusted accessibility snapshot of the active bot browser page with element refs (e.g. e3).",
    roles: ["agent"],
    scope: "session",
    input: snapshotInput,
    isAvailable: (_services, caller) => isCapabilityEnabledForCaller(deps, caller, false),
    async handler(args, ctxInput: ServerToolContext<"session">) {
      const botId = resolveCallerBotId(ctxInput.sessionId ?? ctxInput.mcpSessionId, args.botId);
      const ctx = resolveBotDbContext(deps, botId, false, args.runId);
      try {
        const session = await deps.manager.getOrCreateSession(botId);
        const result = await session.snapshot({
          scope: args.scope,
          maxChars: args.maxChars,
        });
        escalateRunWebTaint(deps, ctx);
        const wallPayload = await handleDetectedWallIfAny(deps, ctx, "snapshot", result);
        if (wallPayload) return jsonOutput(wallPayload);
        const framed = wrapUntrustedWebContent({
          origin: result.origin,
          content: sanitizeUntrustedWebText(result.snapshot),
        });
        deps.manager.emitStep({
          botId,
          runId: ctx.runId,
          stepId: `step_${randomUUID().replaceAll("-", "")}`,
          kind: "snapshot",
          url: result.url,
          origin: result.origin,
          title: result.title.slice(0, 240),
          status: "succeeded",
          at: new Date(now()).toISOString(),
        });
        return jsonOutput({
          ok: true,
          url: result.url,
          origin: result.origin,
          title: result.title,
          truncated: result.truncated,
          taint: 1,
          snapshot: framed.framed,
        });
      } catch (error) {
        normalizeBrowserToolError(error);
      }
    },
  });

  const browserScreenshot = defineTool({
    name: "browser_screenshot",
    description:
      "Take a masked PNG screenshot of the active bot browser page (password/OTP inputs redacted) and store as an artifact.",
    roles: ["agent"],
    scope: "session",
    input: screenshotInput,
    isAvailable: (_services, caller) => isCapabilityEnabledForCaller(deps, caller, false),
    async handler(args, ctxInput: ServerToolContext<"session">) {
      const botId = resolveCallerBotId(ctxInput.sessionId ?? ctxInput.mcpSessionId, args.botId);
      const ctx = resolveBotDbContext(deps, botId, false, args.runId);
      try {
        const session = await deps.manager.getOrCreateSession(botId);
        const result = await session.screenshot({
          fullPage: args.fullPage,
          ref: args.ref,
        });
        escalateRunWebTaint(deps, ctx);
        const saved = deps.manager.saveScreenshotArtifact(botId, result.png);
        const nowIso = new Date(now()).toISOString();
        deps.manager.emitScreenshot({
          botId,
          runId: ctx.runId,
          artifactId: saved.artifactId,
          url: result.url,
          origin: result.origin,
          width: result.width,
          height: result.height,
          redacted: result.redacted,
          capturedAt: nowIso,
        });
        const wallPayload = await handleDetectedWallIfAny(
          deps,
          ctx,
          "screenshot",
          result,
          saved.artifactId,
        );
        if (wallPayload) return jsonOutput(wallPayload);
        deps.manager.emitStep({
          botId,
          runId: ctx.runId,
          stepId: `step_${randomUUID().replaceAll("-", "")}`,
          kind: "screenshot",
          url: result.url,
          origin: result.origin,
          title: result.title.slice(0, 240),
          status: "succeeded",
          artifactId: saved.artifactId,
          at: nowIso,
        });
        return jsonOutput({
          ok: true,
          artifactId: saved.artifactId,
          url: result.url,
          origin: result.origin,
          width: result.width,
          height: result.height,
          redacted: result.redacted,
          taint: 1,
        });
      } catch (error) {
        normalizeBrowserToolError(error);
      }
    },
  });

  const browserExtract = defineTool({
    name: "browser_extract",
    description:
      "Extract structured untrusted text, links, or tables from the active bot browser page.",
    roles: ["agent"],
    scope: "session",
    input: extractInput,
    isAvailable: (_services, caller) => isCapabilityEnabledForCaller(deps, caller, false),
    async handler(args, ctxInput: ServerToolContext<"session">) {
      const botId = resolveCallerBotId(ctxInput.sessionId ?? ctxInput.mcpSessionId, args.botId);
      const ctx = resolveBotDbContext(deps, botId, false, args.runId);
      try {
        const session = await deps.manager.getOrCreateSession(botId);
        const result = await session.extract({
          selector: args.selector,
          mode: args.mode ?? "text",
          maxChars: args.maxChars,
        });
        escalateRunWebTaint(deps, ctx);
        const wallPayload = await handleDetectedWallIfAny(deps, ctx, "extract", result);
        if (wallPayload) return jsonOutput(wallPayload);
        const framed = wrapUntrustedWebContent({
          origin: result.origin,
          content: sanitizeUntrustedWebText(result.content),
        });
        deps.manager.emitStep({
          botId,
          runId: ctx.runId,
          stepId: `step_${randomUUID().replaceAll("-", "")}`,
          kind: "extract",
          url: result.url,
          origin: result.origin,
          title: result.title.slice(0, 240),
          status: "succeeded",
          summary: `${result.mode} (${result.content.length} chars)`,
          at: new Date(now()).toISOString(),
        });
        return jsonOutput({
          ok: true,
          url: result.url,
          origin: result.origin,
          title: result.title,
          mode: result.mode,
          truncated: result.truncated,
          taint: 1,
          content: framed.framed,
        });
      } catch (error) {
        normalizeBrowserToolError(error);
      }
    },
  });

  const browserClick = defineTool({
    name: "browser_click",
    description:
      "Click a snapshot element ref on the active bot browser page. Requires browser.interact capability and consumed human approval bound to the live target.",
    roles: ["agent"],
    scope: "session",
    input: clickInput,
    isAvailable: (_services, caller) => isCapabilityEnabledForCaller(deps, caller, true),
    async handler(args, ctxInput: ServerToolContext<"session">) {
      const botId = resolveCallerBotId(ctxInput.sessionId ?? ctxInput.mcpSessionId, args.botId);
      const ctx = resolveBotDbContext(deps, botId, true, args.runId);
      try {
        const session = await deps.manager.getOrCreateSession(botId);
        const binding = await session.readLiveTargetBinding({
          action: "click",
          ref: args.ref,
        });
        const targetSummary = `${binding.origin} ref=${args.ref}`;
        const payloadSha256 = sha256Hex(
          stableStringify({
            tool: "browser_click",
            botId,
            url: binding.url,
            targetHash: binding.targetHash,
            ref: args.ref,
            button: args.button ?? "left",
            doubleClick: args.doubleClick === true,
          }),
        );
        const gate = requireMutatingApproval(deps, ctx, {
          tool: "browser_click",
          url: binding.url,
          origin: binding.origin,
          targetHash: binding.targetHash,
          targetSummary,
          payloadSha256,
          approvalId: args.approvalId,
        });
        if (!gate.approved) return jsonOutput(gate.response);

        const result = await session.click({
          ref: args.ref,
          button: args.button,
          doubleClick: args.doubleClick,
        });
        escalateRunWebTaint(deps, ctx);
        const wallPayload = await handleDetectedWallIfAny(deps, ctx, "click", result);
        if (wallPayload) return jsonOutput(wallPayload);
        deps.manager.emitStep({
          botId,
          runId: ctx.runId,
          stepId: `step_${randomUUID().replaceAll("-", "")}`,
          kind: "click",
          url: result.url,
          origin: result.origin,
          title: result.title.slice(0, 240),
          status: "succeeded",
          summary: targetSummary.slice(0, 512),
          at: new Date(now()).toISOString(),
        });
        return jsonOutput({
          ok: true,
          url: result.url,
          origin: result.origin,
          title: result.title,
          taint: 1,
        });
      } catch (error) {
        normalizeBrowserToolError(error);
      }
    },
  });

  const browserType = defineTool({
    name: "browser_type",
    description:
      "Type text into a snapshot element ref on the active bot browser page. Requires browser.interact capability and consumed human approval bound to the live target.",
    roles: ["agent"],
    scope: "session",
    input: typeInput,
    isAvailable: (_services, caller) => isCapabilityEnabledForCaller(deps, caller, true),
    async handler(args, ctxInput: ServerToolContext<"session">) {
      assertNoSecretMaterialInBrowserInput(args.text);
      const botId = resolveCallerBotId(ctxInput.sessionId ?? ctxInput.mcpSessionId, args.botId);
      const ctx = resolveBotDbContext(deps, botId, true, args.runId);
      try {
        const session = await deps.manager.getOrCreateSession(botId);
        const binding = await session.readLiveTargetBinding({
          action: "type",
          ref: args.ref,
          text: args.text,
        });
        const targetSummary = `${binding.origin} ref=${args.ref}`;
        const payloadSha256 = sha256Hex(
          stableStringify({
            tool: "browser_type",
            botId,
            url: binding.url,
            targetHash: binding.targetHash,
            ref: args.ref,
            textSha256: sha256Hex(args.text),
            submit: args.submit === true,
          }),
        );
        const gate = requireMutatingApproval(deps, ctx, {
          tool: "browser_type",
          url: binding.url,
          origin: binding.origin,
          targetHash: binding.targetHash,
          targetSummary,
          payloadSha256,
          approvalId: args.approvalId,
        });
        if (!gate.approved) return jsonOutput(gate.response);

        const result = await session.type({
          ref: args.ref,
          text: args.text,
          submit: args.submit,
        });
        escalateRunWebTaint(deps, ctx);
        const wallPayload = await handleDetectedWallIfAny(deps, ctx, "type", result);
        if (wallPayload) return jsonOutput(wallPayload);
        deps.manager.emitStep({
          botId,
          runId: ctx.runId,
          stepId: `step_${randomUUID().replaceAll("-", "")}`,
          kind: "type",
          url: result.url,
          origin: result.origin,
          title: result.title.slice(0, 240),
          status: "succeeded",
          summary: targetSummary.slice(0, 512),
          at: new Date(now()).toISOString(),
        });
        return jsonOutput({
          ok: true,
          url: result.url,
          origin: result.origin,
          title: result.title,
          taint: 1,
        });
      } catch (error) {
        normalizeBrowserToolError(error);
      }
    },
  });

  const browserClose = defineTool({
    name: "browser_close",
    description: "Close the bot's active browser context cleanly.",
    roles: ["agent"],
    scope: "session",
    input: closeInput,
    isAvailable: (_services, caller) => isCapabilityEnabledForCaller(deps, caller, false),
    async handler(args, ctxInput: ServerToolContext<"session">) {
      const botId = resolveCallerBotId(ctxInput.sessionId ?? ctxInput.mcpSessionId, args.botId);
      const ctx = resolveBotDbContext(deps, botId, false, args.runId);
      const closed = await deps.manager.closeBot(botId, "tool_close");
      deps.manager.emitStep({
        botId,
        runId: ctx.runId,
        stepId: `step_${randomUUID().replaceAll("-", "")}`,
        kind: "close",
        url: "about:blank",
        origin: "about:blank",
        status: "succeeded",
        summary: closed ? "closed" : "already_closed",
        at: new Date(now()).toISOString(),
      });
      return jsonOutput({ ok: true, closed });
    },
  });

  return [
    browserOpen as AnyServerTool,
    browserSnapshot as AnyServerTool,
    browserScreenshot as AnyServerTool,
    browserExtract as AnyServerTool,
    browserClick as AnyServerTool,
    browserType as AnyServerTool,
    browserClose as AnyServerTool,
  ];
}

export function createBotBrowserToolRegistry(
  deps: BotBrowserToolDeps,
  services: AppServices,
  log?: (message: string) => void,
): ToolRegistry {
  return new ToolRegistry(createBotBrowserTools(deps), services, log);
}

const READ_SCHEMAS = {
  browser_open: openInput,
  browser_snapshot: snapshotInput,
  browser_screenshot: screenshotInput,
  browser_extract: extractInput,
  browser_close: closeInput,
} as const;

const INTERACT_SCHEMAS = {
  browser_click: clickInput,
  browser_type: typeInput,
} as const;

export function registerBotBrowserCatalogTools(
  catalog: LazyToolCatalog,
  deps: BotBrowserToolDeps,
  services?: AppServices,
): void {
  const tools = createBotBrowserTools(deps);
  const byName = new Map<string, AnyServerTool>(tools.map((t) => [t.name, t]));
  const stubServices = services ?? ({} as AppServices);

  const registerGroup = (
    name: string,
    actionClass: "read_remote_verified" | "write_external",
    reversible: boolean,
    schema: z.ZodType,
  ) => {
    const match = byName.get(name);
    if (!match) return;
    const jsonSchema = z.toJSONSchema(schema) as Record<string, unknown>;
    catalog.registerTool({
      toolName: name,
      group: "bot-browser",
      description: match.description,
      actionClass,
      reversible,
      inputZodSchema: schema as z.ZodType<Record<string, unknown>>,
      inputJsonSchema: jsonSchema,
      execute: async (raw) => {
        const botId = typeof raw.botId === "string" ? raw.botId : "";
        const runId = typeof raw.runId === "string" ? raw.runId : undefined;
        const sessionId = `bot:${botId}:${runId ?? "catalog"}`;
        const result = await match.handler(raw, {
          scope: "session",
          role: "agent",
          sessionId,
          mcpSessionId: sessionId,
          projectId: null,
          caller: { role: "agent", sessionId, projectId: null },
          signal: new AbortController().signal,
          services: stubServices,
        } as unknown as ServerToolContext<"session">);
        return {
          ok: true,
          output: typeof result === "string" ? result : JSON.stringify(result, null, 2),
        };
      },
    });
  };

  for (const [name, schema] of Object.entries(READ_SCHEMAS)) {
    registerGroup(name, "read_remote_verified", true, schema);
  }
  for (const [name, schema] of Object.entries(INTERACT_SCHEMAS)) {
    registerGroup(name, "write_external", false, schema);
  }
}
