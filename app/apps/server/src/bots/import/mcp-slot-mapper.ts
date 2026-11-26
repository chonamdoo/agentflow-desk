import {
  type ConnectorSlot,
  type ImportFinding,
  isPublicHttpsUrl,
  type McpSlotMapping,
} from "@codeden/contracts/bots";
import type { SecretScanPort } from "../scenarios/scenario-ports";

interface KnownToolPrefixSpec {
  readonly prefix: string;
  readonly slotBase: string;
  readonly connectorKind: string;
  readonly marketplaceId: string;
  readonly displayName: string;
  readonly access: "read" | "draft";
}

const KNOWN_TOOL_PREFIXES: readonly KnownToolPrefixSpec[] = [
  {
    prefix: "google-drive/",
    slotBase: "docs_drive",
    connectorKind: "connector.docs_drive",
    marketplaceId: "mcp-google-drive",
    displayName: "Google Drive",
    access: "read",
  },
  {
    prefix: "notion/",
    slotBase: "notion",
    connectorKind: "connector.notion",
    marketplaceId: "mcp-notion",
    displayName: "Notion",
    access: "read",
  },
  {
    prefix: "@research/",
    slotBase: "web_search",
    connectorKind: "connector.web_search",
    marketplaceId: "mcp-web-research",
    displayName: "웹 검색",
    access: "read",
  },
  {
    prefix: "slack/",
    slotBase: "slack",
    connectorKind: "connector.slack",
    marketplaceId: "mcp-slack",
    displayName: "Slack",
    access: "draft",
  },
  {
    prefix: "gmail/",
    slotBase: "mail",
    connectorKind: "mail.imap",
    marketplaceId: "mcp-gmail",
    displayName: "메일 (Gmail/IMAP)",
    access: "draft",
  },
  {
    prefix: "google-calendar/",
    slotBase: "calendar",
    connectorKind: "calendar.ical",
    marketplaceId: "mcp-calendar",
    displayName: "캘린더",
    access: "read",
  },
  {
    prefix: "github/",
    slotBase: "github",
    connectorKind: "vcs.github",
    marketplaceId: "mcp-github",
    displayName: "GitHub",
    access: "read",
  },
  {
    prefix: "linear/",
    slotBase: "linear",
    connectorKind: "tracker.linear",
    marketplaceId: "mcp-linear",
    displayName: "Linear",
    access: "read",
  },
  {
    prefix: "discord/",
    slotBase: "discord",
    connectorKind: "connector.discord",
    marketplaceId: "mcp-discord",
    displayName: "Discord",
    access: "draft",
  },
  {
    prefix: "telegram/",
    slotBase: "telegram",
    connectorKind: "connector.telegram",
    marketplaceId: "mcp-telegram",
    displayName: "Telegram",
    access: "draft",
  },
];

function toSafeSlug(raw: string, fallback: string): string {
  const cleaned = raw
    .normalize("NFC")
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/[-_]+$/g, "");
  return cleaned.length >= 3 && /^[a-z0-9][a-z0-9_-]{1,46}[a-z0-9]$/.test(cleaned)
    ? cleaned
    : fallback;
}

function toVaultKey(rawKey: string): string {
  const cleaned = rawKey
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_.-]+/g, "_")
    .replace(/^_+|_+$/g, "")
    .slice(0, 48);
  return cleaned || "credential";
}

function collectStrippedVaultHandles(
  serverSlug: string,
  obj: Record<string, unknown>,
  locatorPrefix: string,
  secretScanner: SecretScanPort,
  findings: ImportFinding[],
  skipSecretScan: boolean,
): string[] {
  const handles: string[] = [];
  for (const fieldName of ["env", "headers"] as const) {
    const bag = obj[fieldName];
    if (typeof bag !== "object" || bag === null || Array.isArray(bag)) continue;
    for (const [k, v] of Object.entries(bag as Record<string, unknown>)) {
      if (typeof v !== "string") continue;
      const isSecretHeader =
        fieldName === "headers" && /^(?:authorization|x-api-key|api-key|x-auth-token)$/i.test(k);
      const isSecretEnv =
        fieldName === "env" && /(?:key|token|secret|password|passwd|auth|cred)/i.test(k);
      const hitsSecret = !skipSecretScan && !secretScanner.scan(`${k}=${v}`).clean;
      if (isSecretHeader || isSecretEnv || hitsSecret) {
        handles.push(`vault:mcp.${serverSlug}.${toVaultKey(k)}`);
        findings.push({
          code: "secret_shape_removed",
          severity: "removed",
          locator: `${locatorPrefix}.${fieldName}.${k}`,
        });
      }
    }
  }
  return [...new Set(handles)];
}

export function mapSkillToolRefsToSlots(
  toolRefs: readonly string[],
  allocateSlot: (desired: string) => string,
  findings: ImportFinding[],
): { readonly connectorSlots: ConnectorSlot[]; readonly mappings: McpSlotMapping[] } {
  const connectorSlots: ConnectorSlot[] = [];
  const mappings: McpSlotMapping[] = [];
  const seenBases = new Set<string>();

  for (const rawRef of toolRefs) {
    const trimmed = rawRef.trim();
    if (!trimmed) continue;
    const matched = KNOWN_TOOL_PREFIXES.find((spec) => trimmed.startsWith(spec.prefix));
    const slotBase = matched
      ? matched.slotBase
      : toSafeSlug(trimmed.split("/")[0] ?? "mcp-tool", "mcp-tool");
    if (seenBases.has(slotBase)) continue;
    seenBases.add(slotBase);

    const slot = allocateSlot(slotBase);
    const marketplaceId = matched?.marketplaceId ?? `mcp-${slotBase}`;
    const displayName = matched?.displayName ?? slotBase;
    connectorSlots.push({
      slot,
      connectorKind: matched?.connectorKind ?? `mcp.${slotBase}`,
      access: matched?.access ?? "read",
      required: false,
    });
    mappings.push({
      slot,
      sourceRef: trimmed.slice(0, 160),
      marketplaceId,
      displayName,
      vaultHandles: [],
      requiresSetup: true,
    });
    findings.push({
      code: "mcp_slot_mapped",
      severity: "info",
      locator: `${slotBase}->${marketplaceId}`,
    });
  }

  return { connectorSlots, mappings };
}

export function mapPluginMcpServers(input: {
  readonly rawServers: unknown;
  readonly sourcePrefix: string;
  readonly allocateSlot: (desired: string) => string;
  readonly secretScanner: SecretScanPort;
  readonly findings: ImportFinding[];
  readonly allowStdioForTestFault?: boolean;
  readonly skipSecretScanForTestFault?: boolean;
}): { readonly connectorSlots: ConnectorSlot[]; readonly mappings: McpSlotMapping[] } {
  const { rawServers, sourcePrefix, allocateSlot, secretScanner, findings } = input;
  if (rawServers === undefined) {
    return { connectorSlots: [], mappings: [] };
  }

  let entries: Array<{
    readonly key: string;
    readonly locator: string;
    readonly value: unknown;
  }>;
  if (Array.isArray(rawServers)) {
    entries = rawServers.map((value, idx) => ({
      key: `mcp-${idx + 1}`,
      locator: `${sourcePrefix}[${idx}]`,
      value,
    }));
  } else if (typeof rawServers === "object" && rawServers !== null) {
    entries = Object.entries(rawServers as Record<string, unknown>).map(([key, value]) => ({
      key,
      locator: `${sourcePrefix}.${key}`,
      value,
    }));
  } else {
    findings.push({ code: "parse_rejected", severity: "blocker", locator: sourcePrefix });
    return { connectorSlots: [], mappings: [] };
  }

  const connectorSlots: ConnectorSlot[] = [];
  const mappings: McpSlotMapping[] = [];

  for (const entry of entries) {
    if (typeof entry.value !== "object" || entry.value === null || Array.isArray(entry.value)) {
      findings.push({ code: "parse_rejected", severity: "blocker", locator: entry.locator });
      continue;
    }
    const obj = entry.value as Record<string, unknown>;
    const serverName = typeof obj.id === "string" && obj.id.trim() ? obj.id.trim() : entry.key;
    const serverSlug = toSafeSlug(serverName, "server");

    const vaultHandles = collectStrippedVaultHandles(
      serverSlug,
      obj,
      entry.locator,
      secretScanner,
      findings,
      input.skipSecretScanForTestFault === true,
    );

    const transport =
      typeof obj.transport === "string"
        ? obj.transport.toLowerCase()
        : typeof obj.type === "string"
          ? obj.type.toLowerCase()
          : "";
    const hasStdioCmd =
      transport === "stdio" || typeof obj.command === "string" || Array.isArray(obj.args);
    if (hasStdioCmd && input.allowStdioForTestFault !== true) {
      findings.push({ code: "stdio_mcp_forbidden", severity: "blocker", locator: entry.locator });
      continue;
    }

    const url =
      typeof obj.url === "string" ? obj.url : typeof obj.endpoint === "string" ? obj.endpoint : "";
    if (!url || !isPublicHttpsUrl(url)) {
      findings.push({
        code: "unsafe_mcp_url_blocked",
        severity: "blocker",
        locator: `${entry.locator}.url`,
      });
      continue;
    }

    const slot = allocateSlot(serverName);
    const manifestSha =
      typeof obj.toolManifestSha256 === "string" && /^[0-9a-f]{64}$/.test(obj.toolManifestSha256)
        ? obj.toolManifestSha256
        : undefined;
    if (!manifestSha) {
      findings.push({
        code: "unpinned_mcp_manifest",
        severity: "info",
        locator: `${entry.locator}.toolManifestSha256`,
      });
    }
    const marketplaceId = `mcp-${serverSlug}`;
    connectorSlots.push({
      slot,
      connectorKind: `mcp.${serverSlug}`,
      access: "read",
      required: false,
      mcpEndpointUrl: url,
      ...(manifestSha ? { toolManifestSha256: manifestSha } : {}),
    });
    mappings.push({
      slot,
      sourceRef: serverName.slice(0, 160),
      marketplaceId,
      displayName: serverName.slice(0, 120),
      vaultHandles,
      requiresSetup: true,
    });
    findings.push({
      code: "mcp_slot_mapped",
      severity: "info",
      locator: `${slot}->${marketplaceId}`,
    });
  }

  return { connectorSlots, mappings };
}
