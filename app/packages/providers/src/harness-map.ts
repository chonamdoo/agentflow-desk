export type HarnessKind = "provider" | "local_endpoint" | "http_endpoint" | "external";

export type BotHarnessId =
  | "claude-code"
  | "codex"
  | "grok"
  | "cursor"
  | "agy"
  | "acp"
  | "ollama"
  | "lmstudio"
  | "openai-compat"
  | "http-media";

export type LegacyHarnessId = "claude_cli" | "codex_cli";

export type KnownProviderRegistryId =
  | "claude"
  | "codex"
  | "grok"
  | "cursor"
  | "agy"
  | "opencode"
  | "generic-acp";

export interface HarnessMappingEntry {
  readonly harness: BotHarnessId | "opencode";
  readonly providerId?: KnownProviderRegistryId;
  readonly aliases: readonly string[];
  readonly kind: HarnessKind;
  readonly spawnable: boolean;
}

export const HARNESS_MAPPINGS: readonly HarnessMappingEntry[] = Object.freeze([
  Object.freeze({
    harness: "claude-code",
    providerId: "claude",
    aliases: Object.freeze(["claude", "claude_cli"]),
    kind: "provider",
    spawnable: true,
  }),
  Object.freeze({
    harness: "codex",
    providerId: "codex",
    aliases: Object.freeze(["codex_cli"]),
    kind: "provider",
    spawnable: true,
  }),
  Object.freeze({
    harness: "grok",
    providerId: "grok",
    aliases: Object.freeze([]),
    kind: "provider",
    spawnable: true,
  }),
  Object.freeze({
    harness: "cursor",
    providerId: "cursor",
    aliases: Object.freeze([]),
    kind: "provider",
    spawnable: true,
  }),
  Object.freeze({
    harness: "agy",
    providerId: "agy",
    aliases: Object.freeze([]),
    kind: "provider",
    spawnable: true,
  }),
  Object.freeze({
    harness: "opencode",
    providerId: "opencode",
    aliases: Object.freeze([]),
    kind: "provider",
    spawnable: true,
  }),
  Object.freeze({
    harness: "acp",
    providerId: "generic-acp",
    aliases: Object.freeze(["generic-acp"]),
    kind: "provider",
    spawnable: true,
  }),
  Object.freeze({
    harness: "ollama",
    aliases: Object.freeze([]),
    kind: "local_endpoint",
    spawnable: false,
  }),
  Object.freeze({
    harness: "lmstudio",
    aliases: Object.freeze([]),
    kind: "local_endpoint",
    spawnable: false,
  }),
  Object.freeze({
    harness: "openai-compat",
    aliases: Object.freeze(["openai_compat"]),
    kind: "http_endpoint",
    spawnable: false,
  }),
  Object.freeze({
    harness: "http-media",
    aliases: Object.freeze(["http_media"]),
    kind: "http_endpoint",
    spawnable: false,
  }),
]);

const BY_HARNESS = new Map<string, HarnessMappingEntry>();
const BY_PROVIDER_ID = new Map<string, HarnessMappingEntry>();

for (const entry of HARNESS_MAPPINGS) {
  BY_HARNESS.set(entry.harness, entry);
  for (const alias of entry.aliases) {
    BY_HARNESS.set(alias, entry);
  }
  if (entry.providerId) {
    BY_PROVIDER_ID.set(entry.providerId, entry);
  }
}

function normalizeId(value: string): string {
  return value.trim().toLowerCase();
}

export function getHarnessEntry(harness: string): HarnessMappingEntry | undefined {
  const key = normalizeId(harness);
  if (!key) return undefined;
  return BY_HARNESS.get(key);
}

export function resolveProviderIdForHarness(harness: string): KnownProviderRegistryId | undefined {
  return getHarnessEntry(harness)?.providerId;
}

export function resolveHarnessForProviderId(
  providerId: string,
): HarnessMappingEntry["harness"] | undefined {
  const key = normalizeId(providerId);
  if (!key) return undefined;
  return BY_PROVIDER_ID.get(key)?.harness;
}

export function isSpawnableHarness(harness: string): boolean {
  return getHarnessEntry(harness)?.spawnable === true;
}

export function isLocalEndpointHarness(harness: string): boolean {
  return getHarnessEntry(harness)?.kind === "local_endpoint";
}

export function isHttpEndpointHarness(harness: string): boolean {
  return getHarnessEntry(harness)?.kind === "http_endpoint";
}
