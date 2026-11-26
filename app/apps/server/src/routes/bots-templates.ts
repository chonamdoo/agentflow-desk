import { homedir } from "node:os";
import type { DatabaseSync } from "node:sqlite";
import {
  BotCreateOptionsSchema,
  type BotDraftSuggestion,
  BotDraftSuggestionResponseSchema,
  BringItOverSourceSchema,
  FromALinkPreviewRequestSchema,
  ImportBundlePreviewRequestSchema,
  WorkBoardBucketSchema,
} from "@codeden/contracts";
import type { ImportBundleFile, ImportFormat } from "@codeden/contracts/bots";
import { scopeTierForProvider } from "@codeden/providers";
import { type Context, Hono } from "hono";
import { z } from "zod";
import type { ProjectionDb } from "../af/projection-db";
import {
  buildWorkBoardSnapshot,
  listDeclaredNonExternalProviders,
} from "../bots/board/work-board-service";
import { listExecHosts, registerRemoteExecHost } from "../bots/hosts/exec-hosts";
import {
  type BringItOverFsPort,
  detectBringItOverCandidates,
  previewBringItOver,
} from "../bots/import/bring-it-over";
import { type LinkFetchFn, previewFromLink } from "../bots/import/from-link";
import { detectFormatFromBundleFiles } from "../bots/import/zip-bundle-reader";
import {
  BUILTIN_ROLE_PACKS,
  BUILTIN_TEMPLATE_CATALOG,
  BUILTIN_TEMPLATE_CATEGORIES,
  getBuiltinTemplate,
  resolveTemplateListingWithConnections,
} from "../bots/scenarios/builtin-template-catalog";
import type { ScenarioImporter } from "../bots/scenarios/scenario-importer";
import type { SsrfPolicyOptions } from "../security/ssrf-policy";
import type { RunnerPort } from "../services/runner-port";

export interface BotsTemplatesActor {
  readonly kind: "desktop_owner" | "mobile_owner" | "mobile_readonly";
  readonly id: string;
}

export interface BotsTemplatesRoutesDeps {
  readonly db?: DatabaseSync;
  readonly runner?: RunnerPort;
  readonly homeDir?: string;
  readonly projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  readonly resolveActor: (c: Context) => BotsTemplatesActor | undefined;
  readonly buildImporter: (db: DatabaseSync, targetBotId?: string | null) => ScenarioImporter;
  readonly linkFetchFn?: LinkFetchFn;
  readonly linkSsrfOptions?: SsrfPolicyOptions;
  readonly bringItOverFsPort?: BringItOverFsPort;
  readonly nowMs?: () => number;
}

const TemplatePreviewBodySchema = z
  .object({
    packVersion: z.number().int().positive(),
    botId: z.string().trim().min(1).max(128).optional(),
  })
  .strict();

const DraftBotBodySchema = z
  .object({
    text: z.string().trim().min(1).max(4_000),
  })
  .strict();

const BringItOverPreviewBodySchema = z
  .object({
    sourceId: BringItOverSourceSchema.shape.sourceId,
  })
  .strict();

const RegisterHostBodySchema = z
  .object({
    kind: z.enum(["ssh", "remote_agentflow"]),
    label: z.string().trim().min(1).max(120),
    address: z.string().trim().min(1).max(512),
  })
  .strict();

const PROVIDER_DISPLAY_NAMES: Readonly<Record<string, string>> = {
  claude: "Claude",
  codex: "Codex",
  agy: "Antigravity (agy)",
  cursor: "Cursor",
  grok: "Grok",
  opencode: "OpenCode",
  "generic-acp": "Local ACP",
};

function hasTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

function isEstopActive(db: DatabaseSync): boolean {
  try {
    if (!hasTable(db, "desk_flags")) return false;
    const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { readonly value?: string }
      | undefined;
    return row?.value === "1";
  } catch {
    return true;
  }
}

function recordInstallOriginFlag(
  db: DatabaseSync,
  intentId: string,
  origin: "builtin_catalog" | "external_link",
): void {
  if (!hasTable(db, "desk_flags")) return;
  db.prepare(
    `INSERT INTO desk_flags(key, value, updated_at) VALUES (?, ?, ?)
     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
  ).run(`install_origin:${intentId}`, origin, Date.now());
}

function readPolicyEpoch(db?: DatabaseSync): number {
  if (!db || !hasTable(db, "desk_flags")) return 1;
  const row = db
    .prepare(
      "SELECT value FROM desk_flags WHERE key IN ('policy_epoch', 'estop_epoch') ORDER BY CASE key WHEN 'policy_epoch' THEN 0 ELSE 1 END LIMIT 1",
    )
    .get() as { readonly value?: string } | undefined;
  const parsed = row?.value ? Number.parseInt(row.value, 10) : 1;
  return Number.isInteger(parsed) && parsed >= 1 ? parsed : 1;
}

function readConnectedSlots(db?: DatabaseSync, botId?: string | null): Set<string> {
  const connected = new Set<string>();
  const targetBotId = botId?.trim();
  if (!db || !targetBotId || !hasTable(db, "bot_connections")) return connected;
  const rows = db
    .prepare("SELECT connector_id FROM bot_connections WHERE bot_id = ? AND vault_ref IS NOT NULL")
    .all(targetBotId) as Array<{
    readonly connector_id: string;
  }>;
  for (const r of rows) {
    connected.add(r.connector_id);
  }
  return connected;
}

function readGrantedCapabilities(db?: DatabaseSync, botId?: string | null): Set<string> {
  const granted = new Set<string>();
  const targetBotId = botId?.trim();
  if (!db || !targetBotId || !hasTable(db, "bot_capabilities")) return granted;
  const rows = db
    .prepare("SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?")
    .all(targetBotId) as Array<{
    readonly capability: string;
    readonly scope_json: string;
  }>;
  for (const r of rows) {
    try {
      const parsed = JSON.parse(r.scope_json) as Record<string, unknown> | null;
      if (
        parsed &&
        typeof parsed === "object" &&
        (parsed.allowed === false ||
          parsed.granted === false ||
          parsed.enabled === false ||
          parsed.revoked === true)
      ) {
        continue;
      }
      granted.add(r.capability);
    } catch (err) {
      console.error("Failed to parse bot capability scope_json", err);
    }
  }
  return granted;
}

function synthesizeDraftFromSentence(text: string): BotDraftSuggestion {
  const normalized = text.trim();
  const lower = normalized.toLowerCase();
  const suggestedTools: string[] = [];
  if (
    lower.includes("pr") ||
    lower.includes("github") ||
    lower.includes("코드") ||
    lower.includes("버그")
  ) {
    suggestedTools.push("fs.read.inspect");
  }
  if (lower.includes("메일") || lower.includes("이메일") || lower.includes("답장")) {
    suggestedTools.push("connector.mail.read", "connector.mail.draft");
  }
  if (
    lower.includes("릴리스") ||
    lower.includes("스펙") ||
    lower.includes("노트") ||
    lower.includes("초안")
  ) {
    suggestedTools.push("fs.write.scratch");
  }
  if (lower.includes("ci") || lower.includes("장애") || lower.includes("알림")) {
    suggestedTools.push("connector.ops.read");
  }
  const hasScheduleHint =
    lower.includes("매일") ||
    lower.includes("평일") ||
    lower.includes("매주") ||
    lower.includes("시") ||
    lower.includes("morning") ||
    lower.includes("weekday");
  const suggestedTriggers: BotDraftSuggestion["suggestedTriggers"] = hasScheduleHint
    ? [{ label: "예약 초안 (초기 일시정지)", cron: "0 9 * * 1-5", scheduleMode: "weekly" }]
    : [{ label: "직접 요청 또는 첫 채팅", scheduleMode: "first_chat" }];
  const firstSentence = normalized.split(/[.!?\n]/)[0]?.trim() || normalized;
  const displayName = firstSentence.slice(0, 32) || "새 도우미 봇";
  const suggestedPermission: 0 | 1 | 2 | 3 = suggestedTools.some(
    (t) => t.includes("write") || t.includes("draft"),
  )
    ? 1
    : 0;
  return {
    displayName,
    role: firstSentence.slice(0, 400),
    instructionsMd: `${normalized}\n\n기본 원칙: 항상 초안과 분석을 먼저 작성하고, 외부 쓰기·발송·삭제 전에는 반드시 소유자 확인을 요청합니다.`,
    suggestedTriggers,
    suggestedTools: [...new Set(suggestedTools)],
    suggestedPermission,
  };
}

export function createBotsTemplatesRoutes(deps: BotsTemplatesRoutesDeps) {
  const nowFn = deps.nowMs ?? (() => Date.now());

  const requireReadActor = (c: Context): BotsTemplatesActor | Response => {
    const actor = deps.resolveActor(c);
    if (!actor) {
      return c.json({ error: { code: "unauthorized", message: "Authentication required" } }, 401);
    }
    return actor;
  };

  const requireDesktopOwner = (c: Context): BotsTemplatesActor | Response => {
    const actor = requireReadActor(c);
    if (actor instanceof Response) return actor;
    if (actor.kind !== "desktop_owner") {
      return c.json(
        {
          error: {
            code: "desktop_owner_required",
            message: "This privileged bot operation is blocked on mobile sessions",
          },
        },
        403,
      );
    }
    return actor;
  };

  return new Hono()
    .get("/templates", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const botId = c.req.query("botId")?.trim() || null;
      const connectedSlots = readConnectedSlots(deps.db, botId);
      const grantedCapabilities = readGrantedCapabilities(deps.db, botId);
      const templates = BUILTIN_TEMPLATE_CATALOG.map((entry) =>
        resolveTemplateListingWithConnections(
          entry.listing,
          connectedSlots,
          grantedCapabilities,
          entry.pack.requestedCapabilities,
        ),
      );
      return c.json({
        asOf: nowFn(),
        categories: BUILTIN_TEMPLATE_CATEGORIES,
        templates,
      });
    })
    .get("/role-packs", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      return c.json({ packs: BUILTIN_ROLE_PACKS.map((p) => ({ ...p })) });
    })
    .post("/templates/link/preview", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = FromALinkPreviewRequestSchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            ok: false as const,
            code: "invalid_pack" as const,
            messageKo: "올바른 링크 미리보기 요청 형식이 아닙니다.",
          },
          400,
        );
      }
      const importer = deps.buildImporter(deps.db);
      const outcome = await previewFromLink({
        url: parsed.data.url,
        expectedSha256: parsed.data.expectedSha256,
        selectedAgentSlug: parsed.data.selectedAgentSlug,
        ownerId: actor.id,
        importer,
        db: deps.db,
        fetchFn: deps.linkFetchFn,
        ssrfOptions: deps.linkSsrfOptions,
      });
      if (!outcome.ok) {
        return c.json(
          {
            ...outcome.result,
            ...(outcome.installPreview ? { installPreview: outcome.installPreview } : {}),
          },
          400,
        );
      }
      if (outcome.installPreview?.intentId) {
        recordInstallOriginFlag(deps.db, outcome.installPreview.intentId, "external_link");
      }
      return c.json({
        ...outcome.result,
        installPreview: outcome.installPreview,
        files: outcome.files,
      });
    })
    .post("/import/bundle/preview", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = ImportBundlePreviewRequestSchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            ok: false as const,
            code: "invalid_pack" as const,
            messageKo: "올바른 가져오기 요청 형식이 아닙니다.",
          },
          400,
        );
      }

      const files: ImportBundleFile[] = [];
      let resolvedFormat: ImportFormat | null =
        parsed.data.format && parsed.data.format !== "auto" ? parsed.data.format : null;

      if (parsed.data.zipBase64) {
        const cleanName = (parsed.data.fileName ?? "bundle.zip").replace(/^.*[/\\]/, "");
        files.push({
          relPath: cleanName.toLowerCase().endsWith(".zip") ? cleanName : "bundle.zip",
          contentBase64: parsed.data.zipBase64,
        });
        resolvedFormat = "bot_pack_zip_v1";
      } else if (parsed.data.files && parsed.data.files.length > 0) {
        for (const f of parsed.data.files) {
          files.push({
            relPath: f.relPath,
            ...(f.contentUtf8 !== undefined ? { contentUtf8: f.contentUtf8 } : {}),
            ...(f.contentBase64 !== undefined ? { contentBase64: f.contentBase64 } : {}),
          });
        }
      } else if (parsed.data.rawText && parsed.data.rawText.trim().length > 0) {
        const rawText = parsed.data.rawText;
        const rawName = (parsed.data.fileName ?? "").replace(/^.*[/\\]/, "");
        const trimmed = rawText.trimStart();
        const inferredRelPath =
          rawName ||
          (trimmed.startsWith("{")
            ? "bot.json"
            : trimmed.startsWith("---") || trimmed.startsWith("#")
              ? "BOT.md"
              : "agent.yaml");
        files.push({ relPath: inferredRelPath, contentUtf8: rawText });
      } else {
        return c.json(
          {
            ok: false as const,
            code: "invalid_pack" as const,
            messageKo: "가져올 파일이나 본문을 입력해 주세요.",
          },
          400,
        );
      }

      if (!resolvedFormat) {
        resolvedFormat = detectFormatFromBundleFiles(files);
      }
      const importer = deps.buildImporter(deps.db);
      const policyEpoch = readPolicyEpoch(deps.db);
      const preview = importer.previewInstall({
        ownerId: actor.id,
        format: resolvedFormat,
        files,
        gitCommit: parsed.data.gitCommit,
        policyEpoch,
        selectedAgentSlug: parsed.data.selectedAgentSlug,
      });

      if (preview.hasBlockers || !preview.pack) {
        const blockers = preview.findings
          .filter((f) => f.severity === "blocker")
          .map((f) => `${f.code}: ${f.locator}`);
        return c.json(
          {
            ok: false as const,
            code: "invalid_pack" as const,
            messageKo: "보안 검사에서 차단 항목이 발견되어 가져올 수 없습니다.",
            blockers,
            installPreview: preview,
            files,
          },
          400,
        );
      }

      recordInstallOriginFlag(deps.db, preview.intentId, "external_link");
      return c.json({
        ok: true as const,
        result: {
          ok: true as const,
          intentId: preview.intentId,
          packId: preview.pack.packId,
          packVersion: preview.pack.packVersion,
          bundleSha256: preview.bundleSha256,
          previewSha256: preview.previewSha256,
          policyEpoch,
          titleKo: preview.pack.title,
          summaryKo: preview.pack.summary,
          autonomyLevel: 0 as const,
          routinesPaused: true as const,
          scriptsInert: true as const,
          warnings: preview.findings.map((f) => `${f.code}: ${f.locator}`),
        },
        installPreview: preview,
        files,
      });
    })
    .post("/templates/:templateId/preview", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const templateId = c.req.param("templateId");
      const entry = getBuiltinTemplate(templateId);
      if (!entry) {
        return c.json(
          { error: { code: "template_not_found", message: "Template not found" } },
          404,
        );
      }
      const rawBody = (await c.req.json().catch(() => ({}))) as unknown;
      const parsed = TemplatePreviewBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_preview_request",
              message: parsed.error.issues[0]?.message ?? "Invalid template preview payload",
            },
          },
          400,
        );
      }
      if (parsed.data.packVersion !== entry.pack.packVersion) {
        return c.json(
          {
            error: {
              code: "template_changed",
              message: `Template version mismatch: expected ${entry.pack.packVersion}, got ${parsed.data.packVersion}`,
            },
          },
          409,
        );
      }

      const targetBotId = parsed.data.botId ?? null;
      const pack = entry.pack;
      const files = [
        { relPath: `${pack.packId}.scenario-pack.json`, contentUtf8: JSON.stringify(pack) },
      ];
      const importer = deps.buildImporter(deps.db, targetBotId);
      const policyEpoch = readPolicyEpoch(deps.db);
      const preview = importer.previewInstall({
        ownerId: actor.id,
        format: "native_recipe_v2",
        files,
        policyEpoch,
      });
      recordInstallOriginFlag(deps.db, preview.intentId, "builtin_catalog");
      const connectedSlots = readConnectedSlots(deps.db, targetBotId);
      const grantedCapabilities = readGrantedCapabilities(deps.db, targetBotId);
      return c.json({
        templateId,
        policyEpoch,
        listing: resolveTemplateListingWithConnections(
          entry.listing,
          connectedSlots,
          grantedCapabilities,
          entry.pack.requestedCapabilities,
        ),
        preview,
        files,
      });
    })
    .get("/create-options", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const hosts = listExecHosts(deps.db);
      const declared = listDeclaredNonExternalProviders();
      const installedSet = new Set<string>();
      const runnerProviders = deps.runner?.providers() ?? [];
      for (const p of runnerProviders) {
        if (scopeTierForProvider(p.id) !== "external") {
          installedSet.add(p.id);
        }
      }
      const agents = declared.map((item) => ({
        harness: item.harness,
        label: PROVIDER_DISPLAY_NAMES[item.harness] ?? item.harness,
        tier: item.tier,
        installed: installedSet.has(item.harness),
      }));
      const home = deps.homeDir ?? homedir();
      const importCandidates = detectBringItOverCandidates(home, deps.bringItOverFsPort);
      const payload = BotCreateOptionsSchema.parse({
        asOf: nowFn(),
        hosts,
        agents,
        importCandidates,
      });
      return c.json(payload);
    })
    .post("/draft", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (deps.db && isEstopActive(deps.db)) {
        return c.json(
          {
            error: { code: "E_ESTOP", message: "Draft generation blocked while E-Stop is active" },
          },
          409,
        );
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = DraftBotBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_draft_request",
              message: parsed.error.issues[0]?.message ?? "Invalid draft request payload",
            },
          },
          400,
        );
      }
      return c.json(
        BotDraftSuggestionResponseSchema.parse({
          draft: synthesizeDraftFromSentence(parsed.data.text),
        }),
      );
    })
    .post("/import/local/preview", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = BringItOverPreviewBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_import_request",
              message: parsed.error.issues[0]?.message ?? "Invalid import source",
            },
          },
          400,
        );
      }
      const home = deps.homeDir ?? homedir();
      const outcome = previewBringItOver({
        homeDir: home,
        sourceId: parsed.data.sourceId,
        ownerId: actor.id,
        importer: deps.buildImporter(deps.db),
        fsPort: deps.bringItOverFsPort,
      });
      if (!outcome.ok) {
        const status = outcome.code === "source_not_found" ? 404 : 400;
        return c.json(
          {
            ok: false as const,
            code: outcome.code,
            messageKo: outcome.messageKo,
            skippedPaths: outcome.skippedPaths,
          },
          status,
        );
      }
      return c.json({
        ok: true as const,
        ...outcome.importPreview,
        installPreview: outcome.installPreview,
        files: outcome.files,
        suggestedName: outcome.suggestedName,
        suggestedSummary: outcome.suggestedSummary,
        suggestedInstructionsMd: outcome.suggestedInstructionsMd,
      });
    })
    .get("/hosts", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      return c.json({ hosts: listExecHosts(deps.db) });
    })
    .post("/hosts", async (c) => {
      const actor = requireDesktopOwner(c);
      if (actor instanceof Response) return actor;
      if (!deps.db) {
        return c.json({ error: { code: "db_unavailable", message: "Bot DB unavailable" } }, 503);
      }
      const rawBody = (await c.req.json().catch(() => null)) as unknown;
      const parsed = RegisterHostBodySchema.safeParse(rawBody);
      if (!parsed.success) {
        return c.json(
          {
            error: {
              code: "invalid_host_request",
              message: parsed.error.issues[0]?.message ?? "Invalid host payload",
            },
          },
          400,
        );
      }
      const host = registerRemoteExecHost(deps.db, {
        kind: parsed.data.kind,
        label: parsed.data.label,
        address: parsed.data.address,
        nowMs: nowFn(),
      });
      return c.json({ host }, 201);
    })
    .get("/board", (c) => {
      const actor = requireReadActor(c);
      if (actor instanceof Response) return actor;
      const botId = c.req.query("botId")?.trim() || undefined;
      const rawBucket = c.req.query("bucket")?.trim();
      const parsedBucket = rawBucket ? WorkBoardBucketSchema.safeParse(rawBucket) : null;
      if (parsedBucket && !parsedBucket.success) {
        return c.json({ error: { code: "invalid_bucket", message: "Invalid board bucket" } }, 400);
      }
      const search = c.req.query("search")?.trim() || undefined;
      const cursor = c.req.query("cursor")?.trim() || undefined;
      const rawLimit = c.req.query("limit");
      const limit = rawLimit ? Number.parseInt(rawLimit, 10) : undefined;
      const resolvedProjectionDb =
        typeof deps.projectionDb === "function" ? deps.projectionDb() : deps.projectionDb;
      const snapshot = buildWorkBoardSnapshot({
        db: deps.db,
        projectionDb: resolvedProjectionDb ?? null,
        homeDir: deps.homeDir,
        nowMs: nowFn(),
        botId,
        bucket: parsedBucket?.success ? parsedBucket.data : undefined,
        search,
        cursor,
        limit: Number.isFinite(limit) ? limit : undefined,
      });
      return c.json(snapshot);
    });
}
