import { randomBytes } from "node:crypto";
import { z } from "zod";
import { badRequest, forbidden, ServiceError } from "../services/errors";
import {
  type BotRecipe,
  type BotRecipeCatalog,
  type BotTargetPlatform,
  BotTargetPlatformSchema,
  LocaleCodeSchema,
} from "./bot-recipes";
import type { StudioStore } from "./studio-store";
import {
  type DeliverableArtifact,
  hasControlChars,
  type RegisterDeliverableRequest,
  StudioCategorySchema,
  type StudioChannel,
  StudioIdSchema,
  type StudioSession,
  type VaultDeliverableEntry,
} from "./studio-types";

export const BOT_COMMAND_VERBS = [
  "recipes",
  "create",
  "run",
  "status",
  "vault",
  "approve",
] as const;

export type BotCommandVerb = (typeof BOT_COMMAND_VERBS)[number];

const READONLY_VERBS = new Set<BotCommandVerb>(["recipes", "status", "vault"]);

export interface VerifiedStudioActor {
  readonly kind: "human" | "bot";
  readonly id: string;
}

export const BotCommandRequestSchema = z
  .object({
    command: z
      .string()
      .trim()
      .min(1)
      .max(1000)
      .refine((v) => !hasControlChars(v), "Command must not contain control characters"),
    confirmedHuman: z.boolean().optional(),
    expectedSha256: z
      .string()
      .regex(/^[0-9a-f]{64}$/)
      .optional(),
    note: z
      .string()
      .trim()
      .min(1)
      .max(500)
      .refine((v) => !hasControlChars(v, true), "Note must not contain control characters")
      .optional(),
  })
  .strict();

export type BotCommandRequest = z.infer<typeof BotCommandRequestSchema>;

export interface ParsedBotCommand {
  verb: BotCommandVerb;
  args: string[];
  flags: Record<string, string>;
  mutating: boolean;
}

export type BotDispatchResult =
  | { verb: "recipes"; mutating: false; recipes: BotRecipe[] }
  | {
      verb: "create";
      mutating: true;
      recipeId: string;
      studio: StudioChannel;
      locales: string[];
      platforms: BotTargetPlatform[];
    }
  | {
      verb: "run";
      mutating: true;
      studioId: string;
      session: StudioSession;
      artifacts: DeliverableArtifact[];
    }
  | {
      verb: "status";
      mutating: false;
      studios?: StudioChannel[];
      studio?: StudioChannel;
      sessions?: StudioSession[];
      session?: StudioSession;
    }
  | {
      verb: "vault";
      mutating: false;
      items: VaultDeliverableEntry[];
    }
  | {
      verb: "approve";
      mutating: true;
      deliverable: DeliverableArtifact;
    };

function tokenizeCommand(raw: string): string[] {
  const tokens: string[] = [];
  let current = "";
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i] as string;
    if (quote !== null) {
      if (ch === quote) {
        quote = null;
      } else {
        current += ch;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (/\s/.test(ch)) {
      if (current.length > 0) {
        tokens.push(current);
        current = "";
      }
      continue;
    }
    current += ch;
  }
  if (quote !== null) {
    throw badRequest("Unterminated quote in bot command", "invalid_bot_command");
  }
  if (current.length > 0) {
    tokens.push(current);
  }
  return tokens;
}

export function parseBotCommand(rawCommand: string): ParsedBotCommand {
  const trimmed = rawCommand.trim();
  if (!trimmed || hasControlChars(trimmed)) {
    throw badRequest(
      "Bot command is empty or contains forbidden characters",
      "invalid_bot_command",
    );
  }
  const tokens = tokenizeCommand(trimmed);
  if (tokens[0] !== "/bot") {
    throw badRequest("Bot command must start with /bot", "invalid_bot_command");
  }
  const rawVerb = tokens[1];
  if (!rawVerb || !(BOT_COMMAND_VERBS as readonly string[]).includes(rawVerb)) {
    throw badRequest(
      `Unsupported bot command verb: ${rawVerb ?? "(missing)"}`,
      "invalid_bot_command",
    );
  }
  const verb = rawVerb as BotCommandVerb;
  const args: string[] = [];
  const flags: Record<string, string> = {};
  const allowedFlags = new Set(["locales", "platforms", "recipe"]);
  for (let i = 2; i < tokens.length; i += 1) {
    const tok = tokens[i] as string;
    if (tok.startsWith("--")) {
      const eqIndex = tok.indexOf("=");
      let key: string;
      let val: string | undefined;
      if (eqIndex > 2) {
        key = tok.slice(2, eqIndex);
        val = tok.slice(eqIndex + 1);
      } else {
        key = tok.slice(2);
        val = tokens[i + 1];
        i += 1;
      }
      if (!allowedFlags.has(key) || !val || val.startsWith("--")) {
        throw badRequest(`Invalid bot command flag: --${key}`, "invalid_bot_command");
      }
      flags[key] = val;
      continue;
    }
    args.push(tok);
  }
  return {
    verb,
    args,
    flags,
    mutating: !READONLY_VERBS.has(verb),
  };
}

function parseCsvLocales(raw: string): string[] {
  const parts = raw
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (parts.length === 0 || parts.length > 12) {
    throw badRequest("Invalid --locales list", "invalid_bot_command");
  }
  return parts.map((code) => {
    const parsed = LocaleCodeSchema.safeParse(code);
    if (!parsed.success) {
      throw badRequest(`Invalid locale code: ${code}`, "invalid_bot_command");
    }
    return parsed.data;
  });
}

function parseCsvPlatforms(raw: string): BotTargetPlatform[] {
  const parts = raw
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (parts.length === 0 || parts.length > 12) {
    throw badRequest("Invalid --platforms list", "invalid_bot_command");
  }
  return parts.map((platform) => {
    const parsed = BotTargetPlatformSchema.safeParse(platform);
    if (!parsed.success) {
      throw badRequest(`Unsupported target platform: ${platform}`, "invalid_bot_command");
    }
    return parsed.data;
  });
}

function buildBoundedStudioDescription(
  recipeDescription: string,
  platforms: readonly BotTargetPlatform[],
  locales: readonly string[],
): string {
  const suffix = ` [${platforms.join(", ")} · ${locales.join("/")}]`;
  const maxBaseLen = Math.max(1, 500 - suffix.length);
  const trimmedBase = recipeDescription.trim().slice(0, maxBaseLen).trim();
  return `${trimmedBase}${suffix}`.slice(0, 500);
}

function buildBoundedTags(
  recipeId: string,
  platforms: readonly BotTargetPlatform[],
  locales: readonly string[],
): string[] {
  const rawTags = [recipeId, ...platforms, ...locales];
  const out: string[] = [];
  const seen = new Set<string>();
  for (const raw of rawTags) {
    const clamped = raw.trim().slice(0, 40);
    if (!clamped || seen.has(clamped)) continue;
    seen.add(clamped);
    out.push(clamped);
    if (out.length >= 20) break;
  }
  return out;
}

export interface BotCommandDispatchDeps {
  store: StudioStore;
  recipes: BotRecipeCatalog;
  readOnly?: boolean;
  verifiedActor?: VerifiedStudioActor;
}

export function dispatchBotCommand(
  deps: BotCommandDispatchDeps,
  rawRequest: BotCommandRequest,
): BotDispatchResult {
  const parsedReq = BotCommandRequestSchema.safeParse(rawRequest);
  if (!parsedReq.success) {
    throw badRequest(z.prettifyError(parsedReq.error), "invalid_bot_command");
  }
  const req = parsedReq.data;
  const parsed = parseBotCommand(req.command);

  if (deps.readOnly && parsed.mutating) {
    throw forbidden(
      `Read-only mobile session cannot execute mutating bot command: /bot ${parsed.verb}`,
      "mobile_scope_denied",
    );
  }

  switch (parsed.verb) {
    case "recipes": {
      const categoryArg = parsed.args[0];
      if (categoryArg) {
        const validCategory = StudioCategorySchema.safeParse(categoryArg);
        if (!validCategory.success) {
          throw badRequest(`Invalid studio category: ${categoryArg}`, "invalid_bot_command");
        }
        return {
          verb: "recipes",
          mutating: false,
          recipes: deps.recipes.listRecipes({ category: validCategory.data }),
        };
      }
      return {
        verb: "recipes",
        mutating: false,
        recipes: deps.recipes.listRecipes(),
      };
    }

    case "create": {
      const recipeId = parsed.args[0];
      const studioName = parsed.args.slice(1).join(" ").trim();
      if (!recipeId || !studioName) {
        throw badRequest(
          "Usage: /bot create <recipeId> <studioName> [--locales ko,ja] [--platforms instagram,threads]",
          "invalid_bot_command",
        );
      }
      if (studioName.length > 120) {
        throw badRequest(
          "Studio name exceeds maximum length of 120 characters",
          "invalid_bot_command",
        );
      }
      const recipe = deps.recipes.getRecipe(recipeId);
      const locales = parsed.flags.locales ? parseCsvLocales(parsed.flags.locales) : recipe.locales;
      const platforms = parsed.flags.platforms
        ? parseCsvPlatforms(parsed.flags.platforms)
        : recipe.targetPlatforms;
      const studio = deps.store.createStudio({
        name: studioName,
        category: recipe.category,
        description: buildBoundedStudioDescription(recipe.description, platforms, locales),
        channelCount: platforms.length,
        tags: buildBoundedTags(recipe.id, platforms, locales),
      });
      return {
        verb: "create",
        mutating: true,
        recipeId: recipe.id,
        studio,
        locales,
        platforms,
      };
    }

    case "run": {
      const studioId = parsed.args[0];
      const topic = parsed.args.slice(1).join(" ").trim();
      if (!studioId || !topic) {
        throw badRequest("Usage: /bot run <studioId> <topic>", "invalid_bot_command");
      }
      const detail = deps.store.getStudio(studioId);
      const recipeFromFlag = parsed.flags.recipe
        ? deps.recipes.getRecipe(parsed.flags.recipe)
        : detail.studio.tags
            .map((tag) => {
              try {
                return deps.recipes.getRecipe(tag);
              } catch {
                return null;
              }
            })
            .find((r): r is BotRecipe => r !== null);
      const stages = recipeFromFlag?.pipelineStages ?? [
        "스카우트",
        "초안 생성",
        "육안·근거 검수",
        "게시 승인",
      ];
      const criteriaBody =
        recipeFromFlag?.criteriaMarkdown ??
        `# 기준표 — ${detail.studio.name}\n\n- 주제: ${topic}\n- 자동 생성 항목은 사람 확인 전까지 미검증 상태입니다.\n`;
      const progressBody = [
        `# 진행 현황 — ${topic}`,
        "",
        ...stages.map((stage, idx) => `- [${idx === 0 ? "x" : " "}] ${stage}`),
        "",
      ].join("\n");

      const runSuffix = randomBytes(3).toString("hex");
      const deliverableRequests: RegisterDeliverableRequest[] = [
        {
          id: `art-criteria-${runSuffix}`,
          filename: "기준표.md",
          kind: "criteria",
          mimeType: "text/markdown",
          contentBase64: Buffer.from(criteriaBody, "utf8").toString("base64"),
          unverifiedReason: "봇이 생성한 기준표: 게시 기준·라이선스를 사람이 직접 확인해야 합니다.",
        },
        {
          id: `art-progress-${runSuffix}`,
          filename: "진행.md",
          kind: "report",
          mimeType: "text/markdown",
          contentBase64: Buffer.from(progressBody, "utf8").toString("base64"),
          unverifiedReason: "파이프라인 단계 진행 상태: 검수 단계 완료 전까지 미검증입니다.",
        },
      ];
      if (recipeFromFlag) {
        for (const tpl of recipeFromFlag.artifactTemplates) {
          if (tpl.filename === "기준표.md" || tpl.filename === "진행.md") continue;
          deliverableRequests.push({
            id: `art-tpl-${randomBytes(4).toString("hex")}`,
            filename: tpl.filename,
            kind: tpl.kind,
            mimeType: tpl.mimeType,
            contentBase64: Buffer.from(tpl.initialContent, "utf8").toString("base64"),
            unverifiedReason: tpl.unverifiedReason,
          });
        }
      }

      const { session, deliverables } = deps.store.createSessionWithDeliverables(
        detail.studio.id,
        {
          title: topic.slice(0, 160),
          status: "running",
          model: "claude-sonnet-4-6",
          provider: "anthropic",
          effort: "medium",
          contextUsedPct: 12,
          activeCount: 1,
        },
        deliverableRequests,
      );

      return {
        verb: "run",
        mutating: true,
        studioId: detail.studio.id,
        session,
        artifacts: deliverables,
      };
    }

    case "status": {
      const targetId = parsed.args[0];
      if (!targetId) {
        const list = deps.store.listStudios();
        return { verb: "status", mutating: false, studios: list.studios };
      }
      const validTarget = StudioIdSchema.safeParse(targetId);
      if (!validTarget.success) {
        throw badRequest("Invalid studio or session identifier", "invalid_studio_id");
      }
      try {
        const detail = deps.store.getStudio(validTarget.data);
        return {
          verb: "status",
          mutating: false,
          studio: detail.studio,
          sessions: detail.sessions,
        };
      } catch (err) {
        if (!(err instanceof ServiceError) || err.status !== 404) throw err;
      }
      const allStudios = deps.store.listStudios().studios;
      for (const studio of allStudios) {
        const sessions = deps.store.listSessions(studio.id);
        const match = sessions.find((s) => s.id === validTarget.data);
        if (match) {
          return { verb: "status", mutating: false, studio, session: match };
        }
      }
      throw new ServiceError(
        404,
        "status_target_not_found",
        `Studio or session not found: ${targetId}`,
      );
    }

    case "vault": {
      const studioId = parsed.args[0];
      if (studioId) {
        const detail = deps.store.getStudio(studioId);
        const items = deps.store.listDeliverables({ studioId: detail.studio.id });
        return { verb: "vault", mutating: false, items };
      }
      return { verb: "vault", mutating: false, items: deps.store.listDeliverables() };
    }

    case "approve": {
      const studioId = parsed.args[0];
      const artifactId = parsed.args[1];
      if (!studioId || !artifactId) {
        throw badRequest("Usage: /bot approve <studioId> <artifactId>", "invalid_bot_command");
      }
      if (deps.verifiedActor?.kind !== "human" || !deps.verifiedActor.id.trim()) {
        throw forbidden(
          "Bot self-approval is forbidden: connection-verified human identity is required.",
          "bot_self_approval_denied",
        );
      }
      if (req.confirmedHuman !== true) {
        throw badRequest(
          "Explicit human confirmation (confirmedHuman: true) is required for /bot approve",
          "human_confirmation_required",
        );
      }
      if (!req.expectedSha256) {
        throw badRequest(
          "expectedSha256 is required to confirm the reviewed deliverable digest",
          "expected_sha256_required",
        );
      }
      const deliverable = deps.store.signOffDeliverable(studioId, artifactId, {
        decision: "approved",
        confirmedHuman: true,
        reviewer: deps.verifiedActor.id.trim(),
        expectedSha256: req.expectedSha256,
        ...(req.note ? { note: req.note } : {}),
      });
      return {
        verb: "approve",
        mutating: true,
        deliverable,
      };
    }
  }
}
