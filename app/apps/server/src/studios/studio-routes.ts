import { type Context, Hono } from "hono";
import { bodyLimit } from "hono/body-limit";
import { z } from "zod";
import { getRequestMobileSession } from "../network/ingress";
import { errorResponse, jsonBody, queryOf } from "../routes/validate";
import {
  assertNoPlaintextSecrets,
  type SecretIngressAttachment,
} from "../security/secret-ingress-guard";
import { ServiceError } from "../services/errors";
import {
  BotCommandRequestSchema,
  dispatchBotCommand,
  type VerifiedStudioActor,
} from "./bot-dispatcher";
import {
  BotRecipeCatalog,
  CloneBotRecipeRequestSchema,
  CreateBotRecipeRequestSchema,
  ImportPortableRecipeRequestSchema,
  ListRecipesQuerySchema,
} from "./bot-recipes";
import type { StudioStore } from "./studio-store";
import {
  AttachVisualEvidenceRequestSchema,
  CreateStudioRequestSchema,
  CreateStudioSessionRequestSchema,
  HumanSignOffRequestSchema,
  isAllowedDeliverableMime,
  isAllowedVisualEvidenceMime,
  ListStudiosQuerySchema,
  ListVaultQuerySchema,
  RegisterDeliverableRequestSchema,
  StudioIdSchema,
  UpdateStudioRequestSchema,
  UpdateStudioSessionRequestSchema,
} from "./studio-types";

export interface StudioRoutesDeps {
  store: StudioStore;
  recipes?: BotRecipeCatalog;
  getMobileSession?: (c: Context) => { id?: string; scope: string } | undefined;
  resolveVerifiedActor?: (c: Context) => VerifiedStudioActor | undefined;
  maxBackupVerifyBodyBytes?: number;
  log?: (message: string) => void;
}

const READONLY_SAFE_METHODS = new Set(["GET", "HEAD"]);
const DEFAULT_MAX_BACKUP_VERIFY_BODY_BYTES = 16 * 1024 * 1024;
const BackupManifestQuerySchema = z.object({ studioId: StudioIdSchema.optional() }).strict();

function isBotCommandPath(path: string): boolean {
  return path === "/bot/command" || path.endsWith("/studios/bot/command");
}

function isHostAdminBackupPath(path: string): boolean {
  return (
    path === "/backup/manifest" ||
    path === "/backup/verify" ||
    path.endsWith("/studios/backup/manifest") ||
    path.endsWith("/studios/backup/verify")
  );
}

function contentDispositionAttachment(filename: string): string {
  const asciiFallback = filename.replace(/[^\x20-\x7e]/g, "_").replace(/["\\]/g, "_");
  const encoded = encodeURIComponent(filename);
  return `attachment; filename="${asciiFallback}"; filename*=UTF-8''${encoded}`;
}

async function parseJsonObject(c: Context): Promise<Record<string, unknown>> {
  let raw: unknown;
  try {
    raw = await c.req.json();
  } catch {
    throw new ServiceError(400, "bad_request", "Invalid JSON body");
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new ServiceError(400, "bad_request", "Request body must be a JSON object");
  }
  return raw as Record<string, unknown>;
}

function parseStrict<S extends z.ZodType>(schema: S, value: unknown): z.output<S> {
  const parsed = schema.safeParse(value);
  if (!parsed.success) {
    throw new ServiceError(400, "bad_request", z.prettifyError(parsed.error));
  }
  return parsed.data;
}

function collectStrings(value: unknown, out: string[]): void {
  if (typeof value === "string") {
    if (value.length > 0) out.push(value);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) collectStrings(item, out);
    return;
  }
  if (value && typeof value === "object") {
    for (const [key, entry] of Object.entries(value as Record<string, unknown>)) {
      if (key === "contentBase64") continue;
      collectStrings(entry, out);
    }
  }
}

function assertNoStudioPlaintextSecrets(
  payload: unknown,
  attachments?: readonly SecretIngressAttachment[],
): void {
  const parts: string[] = [];
  collectStrings(payload, parts);
  assertNoPlaintextSecrets({
    ...(parts.length > 0 ? { text: parts.join("\n") } : {}),
    ...(attachments && attachments.length > 0 ? { attachments } : {}),
  });
}

export function createStudioRoutes(deps: StudioRoutesDeps) {
  const recipes = deps.recipes ?? new BotRecipeCatalog({ store: deps.store });
  const resolveMobileSession =
    deps.getMobileSession ?? ((c: Context) => getRequestMobileSession(c.req.raw));
  const resolveActor = (c: Context): VerifiedStudioActor | undefined => {
    const actorHeader = c.req.header("x-studio-actor-kind")?.trim().toLowerCase();
    if (actorHeader === "bot") {
      return { kind: "bot", id: "bot-transport" };
    }
    if (deps.resolveVerifiedActor) {
      return deps.resolveVerifiedActor(c);
    }
    const mobile = resolveMobileSession(c);
    if (mobile && (mobile.scope === "mobile:standard" || mobile.scope === "desktop:attach")) {
      return { kind: "human", id: mobile.id ?? "mobile-human" };
    }
    return undefined;
  };

  const app = new Hono();

  app.onError((error, c) => errorResponse(error, c, deps.log));

  app.use("*", async (c, next) => {
    const method = c.req.method.toUpperCase();
    const session = resolveMobileSession(c);
    if (
      session &&
      session.scope !== "mobile:standard" &&
      session.scope !== "mobile:readonly" &&
      session.scope !== "desktop:attach"
    ) {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Session scope is not permitted on studio routes.",
          },
        },
        403,
      );
    }
    if (session && isHostAdminBackupPath(c.req.path)) {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Mobile sessions cannot access raw off-host studio backups.",
          },
        },
        403,
      );
    }
    const isBotCommandDispatch = method === "POST" && isBotCommandPath(c.req.path);
    if (
      session?.scope === "mobile:readonly" &&
      !READONLY_SAFE_METHODS.has(method) &&
      !isBotCommandDispatch
    ) {
      return c.json(
        {
          error: {
            code: "mobile_scope_denied",
            message: "Read-only mobile session cannot mutate studios.",
          },
        },
        403,
      );
    }
    await next();
  });

  app.get("/", queryOf(ListStudiosQuerySchema), (c) => {
    const q = c.req.valid("query");
    const result = deps.store.listStudios({
      ...(q.category ? { category: q.category } : {}),
      ...(q.q !== undefined ? { q: q.q } : {}),
      ...(q.activeOnly !== undefined ? { activeOnly: q.activeOnly === "true" } : {}),
    });
    return c.json(result);
  });

  app.post("/", jsonBody(CreateStudioRequestSchema), (c) => {
    const body = c.req.valid("json");
    assertNoStudioPlaintextSecrets(body);
    const created = deps.store.createStudio(body);
    return c.json({ studio: created }, 201);
  });

  app.get("/recipes", queryOf(ListRecipesQuerySchema), (c) => {
    const q = c.req.valid("query");
    const list = recipes.listRecipes({
      ...(q.category ? { category: q.category } : {}),
      ...(q.platform ? { platform: q.platform } : {}),
      ...(q.locale ? { locale: q.locale } : {}),
      ...(q.q !== undefined ? { q: q.q } : {}),
    });
    return c.json({ recipes: list, totalCount: list.length });
  });

  app.post("/recipes/import", async (c) => {
    const raw = await parseJsonObject(c);
    const input = parseStrict(ImportPortableRecipeRequestSchema, raw);
    const imported = recipes.importPortableRecipe(input);
    return c.json({ recipe: imported }, 201);
  });

  app.get("/recipes/:recipeId", (c) => {
    const recipe = recipes.getRecipe(c.req.param("recipeId"));
    return c.json({ recipe });
  });

  app.post("/recipes", jsonBody(CreateBotRecipeRequestSchema), (c) => {
    const body = c.req.valid("json");
    assertNoStudioPlaintextSecrets(body);
    const created = recipes.createCustomRecipe(body);
    return c.json({ recipe: created }, 201);
  });

  app.post("/recipes/:recipeId/export", (c) => {
    const bundle = recipes.exportSanitizedRecipe(c.req.param("recipeId"));
    return c.json({ bundle });
  });

  app.post("/recipes/:recipeId/clone", jsonBody(CloneBotRecipeRequestSchema), (c) => {
    const cloned = recipes.cloneRecipe(c.req.param("recipeId"), c.req.valid("json"));
    return c.json({ recipe: cloned }, 201);
  });

  app.get("/backup/manifest", queryOf(BackupManifestQuerySchema), (c) => {
    const q = c.req.valid("query");
    const bundle = deps.store.exportBackupManifest(q.studioId);
    return c.json({ bundle });
  });

  const backupVerifyBodyLimit = bodyLimit({
    maxSize: deps.maxBackupVerifyBodyBytes ?? DEFAULT_MAX_BACKUP_VERIFY_BODY_BYTES,
    onError: (c) =>
      c.json(
        {
          error: {
            code: "payload_too_large",
            message: `Request body exceeds maximum size of ${deps.maxBackupVerifyBodyBytes ?? DEFAULT_MAX_BACKUP_VERIFY_BODY_BYTES} bytes`,
          },
        },
        413,
      ),
  });

  app.post("/backup/verify", backupVerifyBodyLimit, async (c) => {
    const raw = await parseJsonObject(c);
    const verification = deps.store.verifyBackupManifest(raw);
    return c.json({ verification }, verification.valid ? 200 : 422);
  });

  app.post("/bot/command", async (c) => {
    const raw = await parseJsonObject(c);
    const input = parseStrict(BotCommandRequestSchema, raw);
    assertNoStudioPlaintextSecrets(input);
    const session = resolveMobileSession(c);
    const readOnly =
      session !== undefined &&
      session.scope !== "mobile:standard" &&
      session.scope !== "desktop:attach";
    const verifiedActor = resolveActor(c);
    const result = dispatchBotCommand(
      { store: deps.store, recipes, readOnly, verifiedActor },
      input,
    );
    return c.json(result, result.mutating ? 201 : 200);
  });

  app.get("/vault", queryOf(ListVaultQuerySchema), (c) => {
    const q = c.req.valid("query");
    const items = deps.store.listDeliverables({
      ...(q.category ? { category: q.category } : {}),
      ...(q.verification ? { verification: q.verification } : {}),
      ...(q.studioId ? { studioId: q.studioId } : {}),
      ...(q.q !== undefined ? { q: q.q } : {}),
    });
    return c.json({ items, totalCount: items.length });
  });

  app.get("/:studioId", (c) => {
    const detail = deps.store.getStudio(c.req.param("studioId"));
    return c.json(detail);
  });

  app.patch("/:studioId", jsonBody(UpdateStudioRequestSchema), (c) => {
    const body = c.req.valid("json");
    assertNoStudioPlaintextSecrets(body);
    const updated = deps.store.updateStudio(c.req.param("studioId"), body);
    return c.json({ studio: updated });
  });

  app.get("/:studioId/sessions", (c) => {
    const sessions = deps.store.listSessions(c.req.param("studioId"));
    return c.json({ sessions });
  });

  app.post("/:studioId/sessions", jsonBody(CreateStudioSessionRequestSchema), (c) => {
    const body = c.req.valid("json");
    assertNoStudioPlaintextSecrets(body);
    const session = deps.store.createSession(c.req.param("studioId"), body);
    return c.json({ session }, 201);
  });

  app.patch("/:studioId/sessions/:sessionId", jsonBody(UpdateStudioSessionRequestSchema), (c) => {
    const body = c.req.valid("json");
    assertNoStudioPlaintextSecrets(body);
    const session = deps.store.updateSession(
      c.req.param("studioId"),
      c.req.param("sessionId"),
      body,
    );
    return c.json({ session });
  });

  app.get("/:studioId/deliverables", (c) => {
    const detail = deps.store.getStudio(c.req.param("studioId"));
    return c.json({ deliverables: detail.deliverables });
  });

  app.post("/:studioId/deliverables", async (c) => {
    const raw = await parseJsonObject(c);
    if (typeof raw.mimeType === "string" && !isAllowedDeliverableMime(raw.mimeType)) {
      return c.json(
        {
          error: {
            code: "unsupported_media_type",
            message: `Disallowed deliverable MIME type: ${raw.mimeType}`,
          },
        },
        415,
      );
    }
    const input = parseStrict(RegisterDeliverableRequestSchema, raw);
    const contentBytes =
      typeof input.contentBase64 === "string"
        ? Buffer.from(input.contentBase64, "base64")
        : undefined;
    assertNoStudioPlaintextSecrets(
      input,
      contentBytes
        ? [{ name: input.filename, content: contentBytes, mimeType: input.mimeType }]
        : undefined,
    );
    const deliverable = deps.store.registerDeliverable(c.req.param("studioId"), input);
    return c.json({ deliverable }, 201);
  });

  app.get("/:studioId/deliverables/:artifactId/content", (c) => {
    const { deliverable, bytes } = deps.store.readDeliverableContent(
      c.req.param("studioId"),
      c.req.param("artifactId"),
    );
    return new Response(new Uint8Array(bytes), {
      status: 200,
      headers: {
        "Content-Type": deliverable.mimeType,
        "Content-Length": String(bytes.length),
        "Content-Disposition": contentDispositionAttachment(deliverable.filename),
        "X-Content-Type-Options": "nosniff",
        "Content-Security-Policy": "default-src 'none'; sandbox",
      },
    });
  });

  app.post("/:studioId/deliverables/:artifactId/sign-off", async (c) => {
    const verifiedActor = resolveActor(c);
    if (verifiedActor?.kind !== "human" || !verifiedActor.id.trim()) {
      return c.json(
        {
          error: {
            code: "bot_self_approval_denied",
            message:
              "Connection-verified human identity is required for deliverable verification sign-off.",
          },
        },
        403,
      );
    }
    const raw = await parseJsonObject(c);
    if (raw.confirmedHuman !== true) {
      return c.json(
        {
          error: {
            code: "human_confirmation_required",
            message: "Explicit human confirmation (confirmedHuman: true) is required for sign-off",
          },
        },
        400,
      );
    }
    const input = parseStrict(HumanSignOffRequestSchema, {
      ...raw,
      reviewer: verifiedActor.id.trim(),
    });
    assertNoStudioPlaintextSecrets(input);
    const deliverable = deps.store.signOffDeliverable(
      c.req.param("studioId"),
      c.req.param("artifactId"),
      input,
    );
    return c.json({ deliverable });
  });

  app.get("/:studioId/sessions/:sessionId/evidence", (c) => {
    const evidence = deps.store.listVisualEvidence(
      c.req.param("studioId"),
      c.req.param("sessionId"),
    );
    return c.json({ evidence });
  });

  app.post("/:studioId/sessions/:sessionId/evidence", async (c) => {
    const raw = await parseJsonObject(c);
    if (typeof raw.mimeType !== "string" || !isAllowedVisualEvidenceMime(raw.mimeType)) {
      return c.json(
        {
          error: {
            code: "unsupported_media_type",
            message: "Visual evidence only allows image/png, image/jpeg, or image/webp",
          },
        },
        415,
      );
    }
    const input = parseStrict(AttachVisualEvidenceRequestSchema, raw);
    const evidence = deps.store.attachVisualEvidence(
      c.req.param("studioId"),
      c.req.param("sessionId"),
      input,
    );
    return c.json({ evidence }, 201);
  });

  app.get("/:studioId/evidence/:evidenceId/content", (c) => {
    const { item, bytes } = deps.store.readVisualEvidenceContent(
      c.req.param("studioId"),
      c.req.param("evidenceId"),
    );
    return new Response(new Uint8Array(bytes), {
      status: 200,
      headers: {
        "Content-Type": item.mimeType,
        "Content-Length": String(bytes.length),
        "X-Content-Type-Options": "nosniff",
        "Content-Security-Policy": "default-src 'none'; sandbox",
        "Cache-Control": "private, max-age=300",
      },
    });
  });

  return app;
}
