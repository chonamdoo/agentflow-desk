import type { DatabaseSync } from "node:sqlite";
import {
  A2UiActionPayloadSchema,
  resolveA2UiActionContext,
  resolveA2UiActionName,
} from "@codeden/contracts";
import { type Context, Hono } from "hono";
import { z } from "zod";
import { BotStoreError } from "../bots/core/bot-validation";
import { GENUI_ACTIVITY_TYPE } from "../bots/genui/genui-content";
import { emitGenUiBlock } from "../bots/genui/genui-publish";
import {
  createGenUiBlock,
  type GenUiSubmitResult,
  getGenUiBlock,
  listOpenGenUiBlocks,
  type StoredGenUiBlock,
  submitGenUiForm,
} from "../bots/genui/genui-store";
import type { BotRealtimeBroadcaster } from "../realtime/bot-events";

export interface BotsGenUiActor {
  readonly kind: "desktop_owner" | "mobile_owner" | "mobile_readonly";
  readonly id: string;
}

export interface BotsGenUiRoutesDeps {
  readonly db?: DatabaseSync;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly resolveActor: (c: Context) => BotsGenUiActor | undefined;
}

const CreateBodySchema = z
  .object({
    runId: z.string().trim().min(1).max(128).optional(),
    block: z.unknown(),
  })
  .strict();

const SubmitValuesRecordSchema = z.record(z.string().min(1).max(64), z.string().max(500));

const SubmitBodySchema = z.union([
  z
    .object({
      values: SubmitValuesRecordSchema,
    })
    .strict(),
  z
    .object({
      action: A2UiActionPayloadSchema,
      values: SubmitValuesRecordSchema.optional(),
      dataModel: z.record(z.string(), z.unknown()).optional(),
    })
    .strict(),
  z
    .object({
      userAction: A2UiActionPayloadSchema,
      values: SubmitValuesRecordSchema.optional(),
      dataModel: z.record(z.string(), z.unknown()).optional(),
    })
    .strict(),
]);

const FORBIDDEN_ACTION_NAME_RE =
  /(?:^|[._\s-])(?:approve|allow|confirm|승인|허용|확인)(?:$|[._\s-])/i;

function extractSubmitValues(
  parsed: z.output<typeof SubmitBodySchema>,
):
  | { readonly ok: true; readonly values: Record<string, string>; readonly actionName?: string }
  | { readonly ok: false; readonly message: string } {
  if (!("action" in parsed) && !("userAction" in parsed)) {
    return { ok: true, values: parsed.values };
  }
  const action = "action" in parsed ? parsed.action : parsed.userAction;
  const actionName = resolveA2UiActionName(action);
  if (FORBIDDEN_ACTION_NAME_RE.test(actionName)) {
    return { ok: false, message: "A2UI action name must not mimic an approval decision" };
  }
  if (parsed.values) {
    return { ok: true, values: parsed.values, actionName };
  }
  const context = resolveA2UiActionContext(action);
  const fieldsCandidate =
    (context.values && typeof context.values === "object" && !Array.isArray(context.values)
      ? (context.values as Record<string, unknown>)
      : undefined) ??
    (parsed.dataModel?.fields &&
    typeof parsed.dataModel.fields === "object" &&
    !Array.isArray(parsed.dataModel.fields)
      ? (parsed.dataModel.fields as Record<string, unknown>)
      : undefined) ??
    context;

  const out: Record<string, string> = {};
  for (const [key, val] of Object.entries(fieldsCandidate)) {
    if (typeof val === "string") {
      out[key] = val;
    } else if (typeof val === "number" || typeof val === "boolean") {
      out[key] = String(val);
    }
  }
  const checked = SubmitValuesRecordSchema.safeParse(out);
  if (!checked.success) {
    return { ok: false, message: "Invalid A2UI action submission values" };
  }
  return { ok: true, values: checked.data, actionName };
}

function iso(ms: number): string {
  return new Date(ms).toISOString();
}

function publicBlock(block: StoredGenUiBlock) {
  return {
    blockId: block.blockId,
    messageId: `genui:${block.blockId}`,
    activityType: GENUI_ACTIVITY_TYPE,
    runId: block.runId,
    status: block.status,
    createdAt: block.createdAt,
    updatedAt: block.updatedAt,
    content: block.content,
  };
}

function isEstopActive(db: DatabaseSync): boolean {
  try {
    const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { value?: string }
      | undefined;
    return row?.value === "1";
  } catch {
    return true;
  }
}

/**
 * Bot-drawn UI blocks: list the open ones, create one (desktop owner only, standing in for the
 * bot), and submit a form. A submission never reaches the bot directly: it becomes a pending
 * `write_external` approval that the owner decides on through the normal approval path.
 */
export function createBotsGenUiRoutes(deps: BotsGenUiRoutesDeps) {
  const unauthorized = (c: Context) =>
    c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);

  return new Hono()
    .get("/:botId/genui", (c) => {
      if (!deps.resolveActor(c)) return unauthorized(c);
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const blocks = listOpenGenUiBlocks(deps.db, c.req.param("botId"));
      return c.json({ blocks: blocks.map(publicBlock) });
    })
    .post("/:botId/genui", async (c) => {
      const actor = deps.resolveActor(c);
      if (!actor) return unauthorized(c);
      if (actor.kind !== "desktop_owner") {
        return c.json(
          {
            error: {
              code: "desktop_owner_required",
              message: "Only the desktop owner can place a block on a bot's behalf",
            },
          },
          403,
        );
      }
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const body = CreateBodySchema.safeParse(await c.req.json().catch(() => null));
      if (!body.success) {
        return c.json(
          { error: { code: "invalid_genui_request", message: "Expected { runId?, block }" } },
          400,
        );
      }
      const botId = c.req.param("botId");
      try {
        const stored = createGenUiBlock(
          deps.db,
          { botId, runId: body.data.runId ?? null, block: body.data.block },
          Date.now(),
        );
        emitGenUiBlock(deps.broadcaster, stored);
        return c.json(publicBlock(stored), 201);
      } catch (error) {
        if (error instanceof z.ZodError) {
          return c.json(
            {
              error: {
                code: "genui_block_rejected",
                message: error.issues[0]?.message ?? "Block is not allowed",
              },
            },
            422,
          );
        }
        if (error instanceof Error && /FOREIGN KEY/i.test(error.message)) {
          return c.json({ error: { code: "bot_not_found", message: "Bot not found" } }, 404);
        }
        throw error;
      }
    })
    .post("/:botId/genui/:blockId/submit", async (c) => {
      const actor = deps.resolveActor(c);
      if (!actor) return unauthorized(c);
      if (actor.kind === "mobile_readonly") {
        return c.json(
          {
            error: {
              code: "mobile_scope_denied",
              message: "Read-only mobile session cannot submit forms",
            },
          },
          403,
        );
      }
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      if (isEstopActive(deps.db)) {
        return c.json(
          { error: { code: "E_ESTOP", message: "Form submission blocked while E-Stop is active" } },
          409,
        );
      }
      const body = SubmitBodySchema.safeParse(await c.req.json().catch(() => null));
      if (!body.success) {
        return c.json(
          { error: { code: "invalid_genui_submit", message: "Expected { values: {id: string} }" } },
          400,
        );
      }
      const extracted = extractSubmitValues(body.data);
      if (!extracted.ok) {
        return c.json({ error: { code: "invalid_genui_submit", message: extracted.message } }, 400);
      }
      const botId = c.req.param("botId");
      const blockId = c.req.param("blockId");
      const nowMs = Date.now();
      let result: GenUiSubmitResult;
      try {
        result = submitGenUiForm(deps.db, { botId, blockId, values: extracted.values }, nowMs);
      } catch (error) {
        if (error instanceof BotStoreError) {
          const status = error.code === "bot_not_found" ? 404 : 409;
          return c.json({ error: { code: error.code, message: error.message } }, status);
        }
        throw error;
      }
      if (!("ok" in result)) {
        return c.json({ error: { code: result.code, message: result.message } }, result.status);
      }
      deps.broadcaster?.emitApprovalCreated({
        approvalId: result.approvalId,
        botId,
        runId: result.runId,
        actionId: `genui:${blockId}`,
        actionClass: "write_external",
        reversible: false,
        tainted: true,
        policyEpoch: result.policyEpoch,
        expiresAt: iso(result.expiresAt),
      });
      emitGenUiBlock(deps.broadcaster, result.block);
      return c.json(
        {
          blockId,
          approvalId: result.approvalId,
          cardId: `apr:${result.approvalId}`,
          runId: result.runId,
          actionClass: "write_external" as const,
          payloadSha256: result.payloadSha256,
          policyEpoch: result.policyEpoch,
          expiresAt: iso(result.expiresAt),
          ...(extracted.actionName !== undefined ? { actionName: extracted.actionName } : {}),
        },
        201,
      );
    })
    .get("/:botId/genui/:blockId", (c) => {
      const actor = deps.resolveActor(c);
      if (!actor) return unauthorized(c);
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const block = getGenUiBlock(deps.db, c.req.param("botId"), c.req.param("blockId"));
      if (!block) {
        return c.json(
          { error: { code: "block_not_found", message: "GenUI block not found" } },
          404,
        );
      }
      return c.json({
        ...publicBlock(block),
        approvalId: block.approvalId,
        ...(block.status === "submitted" && actor.kind !== "mobile_readonly"
          ? { submittedValues: block.submittedValues }
          : {}),
      });
    });
}
