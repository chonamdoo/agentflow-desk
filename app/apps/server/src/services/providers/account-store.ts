import { randomUUID } from "node:crypto";
import type {
  AccountAuthMode,
  ProfileIsolation,
  ProviderAccount,
  ReasoningEffort,
} from "@codeden/contracts";
import { asc, eq, isNull } from "drizzle-orm";
import type { Db } from "../../db/client";
import { providerAccounts, providerBindings } from "../../db/schema";
import { accountVaultRef } from "../../security/host-vault-store";
import { badRequest, conflict, notFound } from "../errors";
import { isHttpLocalProviderKind } from "./account-env";
import { ensureIsolatedProfileDir, removeIsolatedProfileDir } from "./profile-isolation";

export const DEFAULT_SEEDED_KINDS = [
  "claude",
  "codex",
  "agy",
  "opencode",
  "cursor",
  "grok",
] as const;

const DEFAULT_KIND_LABELS: Readonly<Record<string, string>> = {
  claude: "Claude (기본)",
  codex: "Codex (기본)",
  agy: "Antigravity (기본)",
  opencode: "OpenCode (기본)",
  cursor: "Cursor (기본)",
  grok: "Grok (기본)",
};

function rowToAccount(row: typeof providerAccounts.$inferSelect): ProviderAccount {
  return {
    id: row.id,
    providerKind: row.providerKind,
    label: row.label,
    authMode: row.authMode,
    profileIsolation: row.profileIsolation,
    profileDir: row.profileDir ?? null,
    vaultSecretRef: row.vaultSecretRef ?? null,
    endpointUrl: row.endpointUrl ?? null,
    enabled: Boolean(row.enabled),
    priority: row.priority,
    defaultModel: row.defaultModel ?? null,
    defaultEffort: (row.defaultEffort as ReasoningEffort | null) ?? null,
    createdAt: row.createdAt,
    updatedAt: row.updatedAt,
    archivedAt: row.archivedAt ?? null,
  };
}

function validateAccountEndpointUrl(raw: string | null | undefined): string | null {
  if (raw === null || raw === undefined) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw badRequest("Invalid endpoint URL", "invalid_endpoint_url");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw badRequest("Endpoint URL must use http or https", "invalid_endpoint_url");
  }
  if (parsed.username || parsed.password || parsed.search || parsed.hash) {
    throw badRequest(
      "Endpoint URL cannot include credentials, query strings, or fragments",
      "invalid_endpoint_url",
    );
  }
  return trimmed;
}

export class ProviderAccountStore {
  constructor(
    private readonly db: Db,
    private readonly home: string,
    private readonly now: () => string = () => new Date().toISOString(),
  ) {}

  ensureDefaults(kinds: readonly string[] = DEFAULT_SEEDED_KINDS): void {
    const ts = this.now();
    const existing = this.db.select({ id: providerAccounts.id }).from(providerAccounts).all();
    const existingIds = new Set(existing.map((r) => r.id));
    let nextPriority = existing.length;

    for (const kind of kinds) {
      const id = `default:${kind}`;
      if (existingIds.has(id)) continue;
      const authMode: AccountAuthMode = isHttpLocalProviderKind(kind)
        ? "local_none"
        : "subscription_cli";
      this.db
        .insert(providerAccounts)
        .values({
          id,
          providerKind: kind,
          label: DEFAULT_KIND_LABELS[kind] ?? `${kind} (기본)`,
          authMode,
          profileIsolation: "host_default",
          profileDir: null,
          vaultSecretRef: null,
          endpointUrl: null,
          enabled: true,
          priority: nextPriority++,
          defaultModel: null,
          defaultEffort: null,
          createdAt: ts,
          updatedAt: ts,
          archivedAt: null,
        })
        .onConflictDoNothing()
        .run();
    }
  }

  list(opts: { includeArchived?: boolean } = {}): ProviderAccount[] {
    const query = opts.includeArchived
      ? this.db
          .select()
          .from(providerAccounts)
          .orderBy(asc(providerAccounts.priority), asc(providerAccounts.createdAt))
      : this.db
          .select()
          .from(providerAccounts)
          .where(isNull(providerAccounts.archivedAt))
          .orderBy(asc(providerAccounts.priority), asc(providerAccounts.createdAt));
    return query.all().map(rowToAccount);
  }

  listEnabledForProvider(providerKind: string): ProviderAccount[] {
    return this.list().filter((a) => a.providerKind === providerKind && a.enabled);
  }

  get(id: string): ProviderAccount | undefined {
    const row = this.db.select().from(providerAccounts).where(eq(providerAccounts.id, id)).get();
    return row ? rowToAccount(row) : undefined;
  }

  create(input: {
    providerKind: string;
    label: string;
    authMode: AccountAuthMode;
    endpointUrl?: string | null;
    defaultModel?: string | null;
    defaultEffort?: ReasoningEffort | null;
    enabled?: boolean;
  }): ProviderAccount {
    if (isHttpLocalProviderKind(input.providerKind) && input.authMode === "subscription_cli") {
      throw badRequest(
        `Provider ${input.providerKind} does not support subscription CLI accounts`,
        "unsupported_auth_mode",
      );
    }
    const id = `acct_${randomUUID().replace(/-/g, "").slice(0, 16)}`;
    const endpointUrl = validateAccountEndpointUrl(input.endpointUrl);
    const useIsolatedDir = !isHttpLocalProviderKind(input.providerKind);
    const profileIsolation: ProfileIsolation = useIsolatedDir ? "isolated_dir" : "host_default";
    const profileDir = useIsolatedDir ? ensureIsolatedProfileDir(this.home, id) : null;
    const vaultSecretRef = input.authMode === "api_key" ? accountVaultRef(id) : null;
    const ts = this.now();
    const maxPriority = this.list({ includeArchived: true }).reduce(
      (max, acc) => Math.max(max, acc.priority),
      -1,
    );

    const row: typeof providerAccounts.$inferInsert = {
      id,
      providerKind: input.providerKind,
      label: input.label.trim(),
      authMode: input.authMode,
      profileIsolation,
      profileDir,
      vaultSecretRef,
      endpointUrl,
      enabled: input.enabled ?? true,
      priority: maxPriority + 1,
      defaultModel: input.defaultModel?.trim() || null,
      defaultEffort: input.defaultEffort ?? null,
      createdAt: ts,
      updatedAt: ts,
      archivedAt: null,
    };

    try {
      this.db.insert(providerAccounts).values(row).run();
    } catch (err) {
      if (profileDir) removeIsolatedProfileDir(this.home, profileDir);
      throw err;
    }

    const created = this.get(id);
    if (!created) throw new Error("Failed to read created provider account");
    return created;
  }

  update(
    id: string,
    patch: {
      label?: string;
      enabled?: boolean;
      defaultModel?: string | null;
      defaultEffort?: ReasoningEffort | null;
      endpointUrl?: string | null;
    },
  ): ProviderAccount {
    const existing = this.get(id);
    if (!existing) throw notFound(`Provider account '${id}' not found`, "account_not_found");
    const nextEndpoint =
      patch.endpointUrl !== undefined
        ? validateAccountEndpointUrl(patch.endpointUrl)
        : existing.endpointUrl;
    const nextLabel = patch.label !== undefined ? patch.label.trim() : existing.label;
    if (!nextLabel) throw badRequest("Account label cannot be empty", "invalid_label");

    this.db
      .update(providerAccounts)
      .set({
        label: nextLabel,
        enabled: patch.enabled ?? existing.enabled,
        defaultModel: patch.defaultModel !== undefined ? patch.defaultModel : existing.defaultModel,
        defaultEffort:
          patch.defaultEffort !== undefined ? patch.defaultEffort : existing.defaultEffort,
        endpointUrl: nextEndpoint,
        updatedAt: this.now(),
      })
      .where(eq(providerAccounts.id, id))
      .run();

    const updated = this.get(id);
    if (!updated) throw notFound(`Provider account '${id}' not found`, "account_not_found");
    return updated;
  }

  reorder(orderedIds: readonly string[]): ProviderAccount[] {
    const all = this.list();
    const byId = new Map(all.map((a) => [a.id, a]));
    const nextOrder: string[] = [];
    const seen = new Set<string>();
    for (const id of orderedIds) {
      if (!byId.has(id)) {
        throw badRequest(`Unknown provider account '${id}'`, "account_not_found");
      }
      if (!seen.has(id)) {
        seen.add(id);
        nextOrder.push(id);
      }
    }
    for (const acc of all) {
      if (!seen.has(acc.id)) nextOrder.push(acc.id);
    }

    const ts = this.now();
    this.db.transaction((tx) => {
      nextOrder.forEach((id, index) => {
        tx.update(providerAccounts)
          .set({ priority: index, updatedAt: ts })
          .where(eq(providerAccounts.id, id))
          .run();
      });
    });
    return this.list();
  }

  deleteOrArchive(id: string): { deleted: boolean; archived: boolean; account: ProviderAccount } {
    const existing = this.get(id);
    if (!existing) throw notFound(`Provider account '${id}' not found`, "account_not_found");
    if (id.startsWith("default:")) {
      throw conflict(
        "Default host provider profile cannot be deleted; disable it instead",
        "default_account_locked",
      );
    }

    const bound = this.db
      .select({ bindingId: providerBindings.bindingId })
      .from(providerBindings)
      .where(eq(providerBindings.accountId, id))
      .get();
    const ts = this.now();
    if (bound) {
      this.db
        .update(providerAccounts)
        .set({ enabled: false, archivedAt: ts, updatedAt: ts })
        .where(eq(providerAccounts.id, id))
        .run();
      return { deleted: false, archived: true, account: this.get(id) ?? existing };
    }

    this.db.delete(providerAccounts).where(eq(providerAccounts.id, id)).run();
    removeIsolatedProfileDir(this.home, existing.profileDir);
    return { deleted: true, archived: false, account: existing };
  }
}
