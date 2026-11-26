import { randomUUID } from "node:crypto";
import {
  createReadStream,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { Readable } from "node:stream";
import {
  AnySecretKey,
  FileReadQuery,
  FileWriteRequest,
  HideProviderHistoryRequest,
  type HideProviderHistoryResponse,
  LoginToolId,
  type ProviderHistoryResponse,
  ProviderId,
  ProviderSecretKey,
  type RefreshModelsResponse,
  SecretKey,
  type SecretsStatus,
  SetSecretRequest,
} from "@codeden/contracts";
import { isNotNull } from "drizzle-orm";
import { Hono } from "hono";
import { z } from "zod";
import { parseProviderVaultRef } from "../bots/media/provider-secret";
import { providerBindings } from "../db/schema";
import type { AppServices } from "../services/container";
import { badRequest } from "../services/errors";
import { buildDiffWalkthrough } from "../services/file-review/diff-walkthrough";
import { listDirectories } from "../services/files/fs-browser";
import { refreshProviderModels } from "../services/runner-port";
import { canStoreRemoteProviderSecrets } from "../services/secrets";
import { contentDisposition } from "./content-disposition";
import { jsonBody, queryOf } from "./validate";

/** `/api/setup`: first-run detection, login commands, Claude Code support, completion (§14). */
export function setupRoutes(s: AppServices) {
  return new Hono()
    .get("/status", queryOf(z.object({ refresh: z.enum(["1", "true"]).optional() })), async (c) =>
      c.json(await s.setup.status({ refresh: c.req.valid("query").refresh !== undefined })),
    )
    .post("/login/:tool", (c) => {
      const tool = LoginToolId.safeParse(c.req.param("tool"));
      if (!tool.success) throw badRequest("Unknown tool", "unknown_tool");
      return c.json(s.setup.loginCommand(tool.data));
    })
    .get("/claude-sdk", (c) => c.json(s.claudeSdk.status()))
    .post("/claude-sdk/install", (c) => c.json(s.claudeSdk.install()))
    .post("/complete", (c) => {
      const setupCompleted = s.setup.complete();
      // Other tabs and fresh snapshots learn about it like any other settings change.
      s.store.append([
        { type: "settings.updated", sessionId: null, payload: { settings: s.settings.get() } },
      ]);
      return c.json({ setupCompleted });
    });
}

/**
 * `/api/providers`: the runner's providers. Their model lists arrive with the runner status.
 * `history` finds and hides CodeDen's conversations in a provider's own apps.
 */
export function providerRoutes(s: AppServices) {
  return new Hono()
    .patch("/:id", jsonBody(z.object({ enabled: z.boolean() })), (c) => {
      const parsedId = ProviderId.safeParse(c.req.param("id"));
      if (!parsedId.success) throw badRequest("Unknown provider", "unknown_provider");
      const id = parsedId.data;
      const { enabled } = c.req.valid("json");
      const before = s.settings.get().providers;
      const nextDisabled = enabled
        ? before.disabled.filter((entry) => entry !== id)
        : before.disabled.includes(id)
          ? before.disabled
          : [...before.disabled, id];
      const settings = s.settings.update({ providers: { disabled: nextDisabled } });
      s.store.append([{ type: "settings.updated", sessionId: null, payload: { settings } }]);
      void s.orchestration.roles.applyProviderSettings(before);
      return c.json({ id, enabled, disabled: settings.providers.disabled });
    })
    .post("/:id/refresh-models", async (c) => {
      const body: RefreshModelsResponse = await refreshProviderModels(s.runner, c.req.param("id"));
      return c.json(body);
    })
    .get("/:id/history", async (c) => {
      const body: ProviderHistoryResponse = await s.providerHistory.preview(c.req.param("id"));
      return c.json(body);
    })
    .post("/:id/history/hide", jsonBody(HideProviderHistoryRequest), async (c) => {
      const body: HideProviderHistoryResponse = await s.providerHistory.hide(
        c.req.param("id"),
        c.req.valid("json"),
      );
      return c.json(body);
    });
}

const DiffWalkthroughRequest = z
  .object({
    numstat: z.string().min(1),
    fileContents: z.record(z.string(), z.string()).optional(),
    knownRepoFiles: z.array(z.string()).max(20_000).optional(),
    maxLocThreshold: z.number().int().min(1).max(1_000_000).optional(),
    maxFilesThreshold: z.number().int().min(1).max(10_000).optional(),
  })
  .strict();

/** `/api/fs` (folder picker) and `/api/files` (config editors). */
export function fileRoutes(s: AppServices) {
  return new Hono()
    .get(
      "/fs/list",
      queryOf(
        z.object({ path: z.string().optional(), showHidden: z.enum(["1", "true"]).optional() }),
      ),
      (c) => {
        const q = c.req.valid("query");
        return c.json(
          listDirectories(q.path, { showHidden: q.showHidden !== undefined, home: s.userHome }),
        );
      },
    )
    .get("/files", queryOf(FileReadQuery), (c) => c.json(s.configFiles.read(c.req.valid("query"))))
    .put("/files", jsonBody(FileWriteRequest), (c) =>
      c.json(s.configFiles.write(c.req.valid("json"))),
    )
    .post("/files/walkthrough", jsonBody(DiffWalkthroughRequest), (c) =>
      c.json(buildDiffWalkthrough(c.req.valid("json"))),
    );
}

/** `/api/artifacts`: list and serve stored files safely. */
export function artifactRoutes(s: AppServices) {
  return new Hono()
    .get(
      "/",
      queryOf(z.object({ sessionId: z.string().optional(), projectId: z.string().optional() })),
      (c) => c.json(s.artifacts.list(c.req.valid("query"))),
    )
    .get("/:id/meta", (c) => c.json(s.artifacts.get(c.req.param("id"))))
    .get("/:id", (c) => {
      const artifact = s.artifacts.get(c.req.param("id"));
      const file = s.artifacts.filePath(artifact);
      const size = statSync(file).size;
      const inline = /^image\/(png|jpeg|gif|webp)$/.test(artifact.mediaType);
      const stream = Readable.toWeb(createReadStream(file)) as ReadableStream;
      return c.body(stream, 200, {
        "content-type": inline ? artifact.mediaType : "application/octet-stream",
        "content-length": String(size),
        "content-disposition": contentDisposition(inline ? "inline" : "attachment", artifact.name),
        "x-content-type-options": "nosniff",
        "content-security-policy": "default-src 'none'; sandbox",
        "cache-control": "private, max-age=31536000, immutable",
      });
    });
}

export interface SecretRoutesOptions {
  readonly listProviderSecretKeys?: () => readonly ProviderSecretKey[];
  readonly registeredKeysFilePath?: string;
}

class ProviderSecretKeyRegistry {
  private readonly keys = new Set<ProviderSecretKey>();

  constructor(private readonly filePath?: string) {
    this.loadFromDisk();
  }

  list(): ProviderSecretKey[] {
    return [...this.keys].sort();
  }

  add(key: ProviderSecretKey): void {
    if (this.keys.has(key)) return;
    const candidate = new Set(this.keys);
    candidate.add(key);
    this.writeRegisteredProviderKeys(candidate);
    this.keys.add(key);
  }

  remove(key: ProviderSecretKey): void {
    if (!this.keys.has(key)) return;
    const candidate = new Set(this.keys);
    candidate.delete(key);
    this.writeRegisteredProviderKeys(candidate);
    this.keys.delete(key);
  }

  private loadFromDisk(): void {
    if (!this.filePath || !existsSync(this.filePath)) return;
    try {
      const parsed = JSON.parse(readFileSync(this.filePath, "utf8")) as { keys?: unknown };
      if (!Array.isArray(parsed.keys)) return;
      for (const entry of parsed.keys) {
        const valid = ProviderSecretKey.safeParse(entry);
        if (valid.success) this.keys.add(valid.data);
      }
    } catch {
      return;
    }
  }

  private writeRegisteredProviderKeys(candidate: ReadonlySet<ProviderSecretKey>): void {
    if (!this.filePath) return;
    mkdirSync(dirname(this.filePath), { recursive: true });
    const tmpPath = `${this.filePath}.${randomUUID()}.tmp`;
    const sortedKeys = [...candidate].sort();
    try {
      writeFileSync(tmpPath, `${JSON.stringify({ keys: sortedKeys }, null, 2)}\n`, { mode: 0o600 });
      renameSync(tmpPath, this.filePath);
    } catch (err) {
      try {
        rmSync(tmpPath, { force: true });
      } catch {
        throw err;
      }
      throw err;
    }
  }
}

function readReferencedProviderSecretKeys(s: AppServices): ProviderSecretKey[] {
  const rawRefs: string[] = [];
  if (s.botDb?.isOpen) {
    const tableExists = s.botDb
      .prepare(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'provider_bindings' LIMIT 1",
      )
      .get();
    if (tableExists) {
      const rows = s.botDb
        .prepare("SELECT DISTINCT vault_ref FROM provider_bindings WHERE vault_ref IS NOT NULL")
        .all() as Array<{ readonly vault_ref?: unknown }>;
      for (const row of rows) {
        if (typeof row.vault_ref === "string") rawRefs.push(row.vault_ref);
      }
    }
  } else if (s.db) {
    try {
      const rows = s.db
        .select({ vaultRef: providerBindings.vaultRef })
        .from(providerBindings)
        .where(isNotNull(providerBindings.vaultRef))
        .all();
      for (const row of rows) {
        if (typeof row.vaultRef === "string") rawRefs.push(row.vaultRef);
      }
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      if (!message.includes("no such table")) {
        throw err;
      }
    }
  }
  const keys = new Set<ProviderSecretKey>();
  for (const ref of rawRefs) {
    const parsed = parseProviderVaultRef(ref);
    if (parsed !== null) keys.add(parsed);
  }
  return [...keys].sort();
}

/** `/api/secrets`: which keychain secrets are set; set and delete. Values are never returned. */
export function secretRoutes(s: AppServices, opts?: SecretRoutesOptions) {
  const registeredKeysFilePath =
    opts?.registeredKeysFilePath ??
    (s.paths?.home ? join(s.paths.home, "provider-secret-keys.json") : undefined);
  const registry = new ProviderSecretKeyRegistry(registeredKeysFilePath);

  const keyParam = (raw: string): AnySecretKey => {
    const key = AnySecretKey.safeParse(raw);
    if (!key.success) throw badRequest("Unknown secret", "unknown_secret");
    return key.data;
  };
  return new Hono()
    .get("/", async (c) => {
      const keys = await Promise.all(
        SecretKey.options.map(async (key) => ({ key, set: (await s.secrets.get(key)) !== null })),
      );
      const referencedProviderKeys = opts?.listProviderSecretKeys
        ? opts.listProviderSecretKeys()
        : readReferencedProviderSecretKeys(s);
      const uniqueProviderKeys = [...new Set([...referencedProviderKeys, ...registry.list()])]
        .filter((key): key is ProviderSecretKey => ProviderSecretKey.safeParse(key).success)
        .sort();
      const providerKeys = await Promise.all(
        uniqueProviderKeys.map(async (key) => ({ key, set: (await s.secrets.get(key)) !== null })),
      );
      const body: SecretsStatus = { backend: s.secrets.backend, keys, providerKeys };
      return c.json(body);
    })
    .put("/:key", jsonBody(SetSecretRequest), async (c) => {
      const key = keyParam(c.req.param("key"));
      const parsedProviderKey = ProviderSecretKey.safeParse(key);
      if (parsedProviderKey.success && !canStoreRemoteProviderSecrets(s.secrets)) {
        return c.json(
          {
            error: {
              code: "keychain_unavailable",
              message: "OS keychain is required for provider API keys",
            },
          },
          503,
        );
      }
      await s.secrets.set(key, c.req.valid("json").value);
      if (parsedProviderKey.success) {
        registry.add(parsedProviderKey.data);
      }
      s.images.invalidate();
      return c.json({ ok: true as const });
    })
    .delete("/:key", async (c) => {
      const key = keyParam(c.req.param("key"));
      await s.secrets.delete(key);
      const parsedProviderKey = ProviderSecretKey.safeParse(key);
      if (parsedProviderKey.success) {
        registry.remove(parsedProviderKey.data);
      }
      s.images.invalidate();
      return c.json({ ok: true as const });
    });
}
