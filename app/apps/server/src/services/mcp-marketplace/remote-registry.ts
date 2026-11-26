import { createHash } from "node:crypto";
import {
  containsShellMetacharacters,
  isPinnedExactVersion,
  type McpCatalogEntry,
  McpCatalogEntrySchema,
  McpMarketplaceRemoteCatalogPayload,
} from "@codeden/contracts";
import { validateHttpEndpoint } from "../../security/http-endpoint-gate";
import { type PinnedHttpTransport, pinnedHttpsRequest } from "../../security/pinned-https-stream";
import type { SsrfPolicyOptions } from "../../security/ssrf-policy";
import { CURATED_MCP_CATALOG } from "./curated-catalog";

export const MAX_REMOTE_REGISTRY_BYTES = 512 * 1024;
const REMOTE_FETCH_TIMEOUT_MS = 15_000;
const CURL_PIPE_SHELL_RE = /\b(?:curl|wget)\b[\s\S]*\|\s*(?:sh|bash|zsh)\b/i;

export interface RemoteRegistryValidatorFaults {
  readonly disablePinnedAndShellValidator?: boolean;
}

let activeFaults: RemoteRegistryValidatorFaults | undefined;

export function withRemoteRegistryFaultsForTest<T>(
  faults: RemoteRegistryValidatorFaults,
  fn: () => Promise<T>,
): Promise<T> {
  if (process.env.VITEST !== "true") {
    throw new Error("Remote registry test faults are forbidden outside VITEST");
  }
  const prev = activeFaults;
  activeFaults = Object.freeze({ ...faults });
  return fn().finally(() => {
    activeFaults = prev;
  });
}

export interface RemoteRegistryRefreshInput {
  readonly url: string;
  readonly allowedHosts: readonly string[];
  readonly expectedSha256?: string;
  readonly transport?: PinnedHttpTransport;
  readonly ssrfOptions?: SsrfPolicyOptions;
}

export interface RemoteRegistryState {
  readonly entries: readonly McpCatalogEntry[];
  readonly source: "builtin" | "remote_cached";
  readonly updatedAt: number | null;
}

class RemoteRegistryValidationError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "RemoteRegistryValidationError";
    this.code = code;
  }
}

function validateRemoteEntrySecurity(rawEntry: unknown): McpCatalogEntry {
  const entry = McpCatalogEntrySchema.parse(rawEntry);
  if (activeFaults?.disablePinnedAndShellValidator === true) {
    return entry;
  }
  if (entry.pinnedPackage) {
    if (!isPinnedExactVersion(entry.pinnedPackage.exactVersion)) {
      throw new RemoteRegistryValidationError(
        "unpinned_package_version",
        `Catalog entry '${entry.id}' has unpinned version '${entry.pinnedPackage.exactVersion}'`,
      );
    }
    if (containsShellMetacharacters(entry.pinnedPackage.name)) {
      throw new RemoteRegistryValidationError(
        "shell_metacharacter_rejected",
        `Catalog entry '${entry.id}' package name contains shell metacharacters`,
      );
    }
  }
  if (entry.commandTemplate) {
    const joined = [entry.commandTemplate.command, ...entry.commandTemplate.args].join(" ");
    if (
      containsShellMetacharacters(entry.commandTemplate.command) ||
      entry.commandTemplate.args.some((arg) => containsShellMetacharacters(arg)) ||
      CURL_PIPE_SHELL_RE.test(joined)
    ) {
      throw new RemoteRegistryValidationError(
        "shell_metacharacter_rejected",
        `Catalog entry '${entry.id}' command contains forbidden shell operators`,
      );
    }
    for (const [k, v] of Object.entries(entry.commandTemplate.env ?? {})) {
      if (containsShellMetacharacters(k) || containsShellMetacharacters(v)) {
        throw new RemoteRegistryValidationError(
          "shell_metacharacter_rejected",
          `Catalog entry '${entry.id}' env contains forbidden shell characters`,
        );
      }
    }
  }
  if (entry.urlTemplate) {
    const parsed = new URL(entry.urlTemplate);
    if (parsed.protocol !== "https:") {
      throw new RemoteRegistryValidationError(
        "non_https_endpoint",
        `Catalog entry '${entry.id}' must use https://`,
      );
    }
  }
  return entry;
}

export function parseAndValidateRemoteCatalog(rawJsonText: string): McpCatalogEntry[] {
  const byteLength = Buffer.byteLength(rawJsonText, "utf8");
  if (byteLength > MAX_REMOTE_REGISTRY_BYTES) {
    throw new RemoteRegistryValidationError(
      "registry_too_large",
      `Remote registry exceeds ${MAX_REMOTE_REGISTRY_BYTES} bytes`,
    );
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawJsonText);
  } catch (error) {
    throw new RemoteRegistryValidationError(
      "invalid_registry_json",
      `Invalid remote registry JSON: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
  if (activeFaults?.disablePinnedAndShellValidator === true) {
    const loose = parsed as { entries?: McpCatalogEntry[] };
    if (!loose || !Array.isArray(loose.entries) || loose.entries.length === 0) {
      throw new RemoteRegistryValidationError("invalid_registry_schema", "Missing entries");
    }
    return loose.entries;
  }
  const envelope = McpMarketplaceRemoteCatalogPayload.parse(parsed);
  const seenIds = new Set<string>();
  const validated: McpCatalogEntry[] = [];
  for (const rawEntry of envelope.entries) {
    const entry = validateRemoteEntrySecurity(rawEntry);
    if (seenIds.has(entry.id)) {
      throw new RemoteRegistryValidationError(
        "duplicate_catalog_id",
        `Duplicate catalog id '${entry.id}'`,
      );
    }
    seenIds.add(entry.id);
    validated.push(entry);
  }
  return validated;
}

export class McpMarketplaceCatalogRegistry {
  private cachedRemote: {
    readonly entries: readonly McpCatalogEntry[];
    readonly updatedAt: number;
  } | null = null;

  getCatalog(): RemoteRegistryState {
    if (this.cachedRemote) {
      return {
        entries: this.cachedRemote.entries,
        source: "remote_cached",
        updatedAt: this.cachedRemote.updatedAt,
      };
    }
    return {
      entries: CURATED_MCP_CATALOG,
      source: "builtin",
      updatedAt: null,
    };
  }

  findEntry(catalogId: string): McpCatalogEntry | undefined {
    return this.getCatalog().entries.find((e) => e.id === catalogId);
  }

  async refreshFromRemote(input: RemoteRegistryRefreshInput): Promise<{
    readonly ok: boolean;
    readonly count: number;
    readonly source: "builtin" | "remote_cached";
    readonly updatedAt: number;
    readonly error?: string;
  }> {
    const previous = this.getCatalog();
    try {
      const normalizedAllowed = input.allowedHosts
        .map((h) => h.trim().toLowerCase())
        .filter((h) => h.length > 0);
      if (normalizedAllowed.length === 0) {
        throw new RemoteRegistryValidationError(
          "remote_registry_host_not_allowlisted",
          "No remote registry hosts are allowlisted in settings.mcp.remoteRegistryHosts",
        );
      }

      await validateHttpEndpoint(input.url, {
        mode: "external_download",
        allowLoopback: false,
        allowedHosts: normalizedAllowed,
        ssrfOptions: input.ssrfOptions,
        hasMockTransport: Boolean(input.transport),
      });

      const response = await pinnedHttpsRequest(input.url, {
        method: "GET",
        allowedHosts: normalizedAllowed,
        allowLoopback: false,
        maxJsonBytes: MAX_REMOTE_REGISTRY_BYTES,
        maxBytes: MAX_REMOTE_REGISTRY_BYTES,
        timeoutMs: REMOTE_FETCH_TIMEOUT_MS,
        ssrfOptions: input.ssrfOptions,
        transport: input.transport,
      });

      if (response.kind !== "json") {
        throw new RemoteRegistryValidationError(
          "invalid_registry_content_type",
          "Remote registry response must be JSON",
        );
      }

      const rawText = JSON.stringify(response.body);
      const byteLength = Buffer.byteLength(rawText, "utf8");
      if (byteLength > MAX_REMOTE_REGISTRY_BYTES) {
        throw new RemoteRegistryValidationError(
          "registry_too_large",
          `Remote registry exceeds ${MAX_REMOTE_REGISTRY_BYTES} bytes`,
        );
      }

      if (input.expectedSha256) {
        const canonicalBytes = Buffer.from(rawText, "utf8");
        const actualSha256 = createHash("sha256").update(canonicalBytes).digest("hex");
        if (actualSha256 !== input.expectedSha256.toLowerCase()) {
          throw new RemoteRegistryValidationError(
            "registry_integrity_mismatch",
            "Remote registry SHA-256 integrity check failed",
          );
        }
      }

      const validatedEntries = parseAndValidateRemoteCatalog(rawText);
      const updatedAt = Date.now();
      this.cachedRemote = {
        entries: Object.freeze(validatedEntries),
        updatedAt,
      };
      return {
        ok: true,
        count: validatedEntries.length,
        source: "remote_cached",
        updatedAt,
      };
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      return {
        ok: false,
        count: previous.entries.length,
        source: previous.source,
        updatedAt: previous.updatedAt ?? 0,
        error: message,
      };
    }
  }
}
