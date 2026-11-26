import {
  containsShellMetacharacters,
  type McpCatalogEntry,
  type McpMarketplaceProviderTarget,
  type McpServerConfig,
  type McpServerSpec,
} from "@codeden/contracts";
import { validateHttpEndpoint } from "../../security/http-endpoint-gate";
import { SecretIngressError, scanIngressForSecrets } from "../../security/secret-ingress-guard";
import { ServiceError } from "../errors";
import type { McpVaultStore } from "./vault-store";

const CONFIG_PLACEHOLDER_RE = /\$\{([A-Za-z_][A-Za-z0-9_]*)\}/g;

export interface MarketplaceInjectionRecord {
  readonly installId: string;
  readonly name: string;
  readonly enabled: boolean;
  readonly specWithoutSecrets: McpServerSpec;
  readonly vaultRefs: Readonly<Record<string, string>>;
  readonly requiredSecrets: McpCatalogEntry["requiredSecrets"];
  readonly targetProviders: readonly McpMarketplaceProviderTarget[];
}

export interface SecretInjectorFaults {
  readonly disableNativePlaintextGuard?: boolean;
}

let activeInjectorFaults: SecretInjectorFaults | undefined;

export function withSecretInjectorFaultsForTest<T>(
  faults: SecretInjectorFaults,
  fn: () => Promise<T>,
): Promise<T> {
  if (process.env.VITEST !== "true") {
    throw new Error("Secret injector test faults are forbidden outside VITEST");
  }
  const prev = activeInjectorFaults;
  activeInjectorFaults = Object.freeze({ ...faults });
  return fn().finally(() => {
    activeInjectorFaults = prev;
  });
}

function validateConfigValue(key: string, value: string): string {
  if (containsShellMetacharacters(value)) {
    throw new ServiceError(
      400,
      "invalid_config_value",
      `Config field '${key}' contains forbidden shell characters`,
    );
  }
  return value;
}

function substituteConfigPlaceholders(raw: string, configMap: ReadonlyMap<string, string>): string {
  return raw.replace(CONFIG_PLACEHOLDER_RE, (full, key: string) => {
    const replacement = configMap.get(key);
    return replacement !== undefined ? replacement : full;
  });
}

export function resolveSpecWithoutSecrets(
  entry: McpCatalogEntry,
  configValues: Readonly<Record<string, string>> = {},
): McpServerSpec {
  const configMap = new Map<string, string>();
  for (const field of entry.configFields) {
    const raw = configValues[field.key] ?? field.defaultValue ?? "";
    const trimmed = raw.trim();
    if (field.required && trimmed.length === 0) {
      throw new ServiceError(
        400,
        "missing_required_config",
        `Missing required config field '${field.key}'`,
      );
    }
    if (trimmed.length > 0) {
      configMap.set(field.key, validateConfigValue(field.key, trimmed));
    }
  }

  if (entry.transport === "stdio") {
    const tpl = entry.commandTemplate;
    if (!tpl) {
      throw new ServiceError(400, "invalid_catalog_entry", "stdio entry missing commandTemplate");
    }
    const args = tpl.args.map((arg) => substituteConfigPlaceholders(arg, configMap));
    const env: Record<string, string> = {};
    for (const [k, v] of Object.entries(tpl.env ?? {})) {
      env[k] = substituteConfigPlaceholders(v, configMap);
    }
    return {
      type: "stdio",
      command: tpl.command,
      args,
      ...(Object.keys(env).length > 0 ? { env } : {}),
    };
  }

  if (!entry.urlTemplate) {
    throw new ServiceError(400, "invalid_catalog_entry", "HTTP/SSE entry missing urlTemplate");
  }
  const url = substituteConfigPlaceholders(entry.urlTemplate, configMap);
  return {
    type: entry.transport === "sse" ? "sse" : "http",
    url,
  };
}

export function buildSafeNativeMcpSpec(
  entry: McpCatalogEntry,
  specWithoutSecrets: McpServerSpec,
  knownSecrets: readonly string[] = [],
): McpServerSpec {
  let candidate: McpServerSpec;
  if (specWithoutSecrets.type === "stdio") {
    const env: Record<string, string> = { ...(specWithoutSecrets.env ?? {}) };
    for (const secret of entry.requiredSecrets) {
      if (secret.kind === "env") {
        env[secret.envOrHeader] = `\${${secret.envOrHeader}}`;
      }
    }
    candidate = {
      ...specWithoutSecrets,
      ...(Object.keys(env).length > 0 ? { env } : {}),
    };
  } else {
    const headers: Record<string, string> = { ...(specWithoutSecrets.headers ?? {}) };
    for (const secret of entry.requiredSecrets) {
      if (secret.kind === "bearer") {
        headers[secret.headerName ?? "Authorization"] = `Bearer \${${secret.envOrHeader}}`;
      } else if (secret.kind === "header") {
        headers[secret.headerName ?? secret.envOrHeader] = `\${${secret.envOrHeader}}`;
      }
    }
    candidate = {
      ...specWithoutSecrets,
      ...(Object.keys(headers).length > 0 ? { headers } : {}),
    };
  }

  assertNoPlaintextSecretsInSpec(candidate, knownSecrets);
  return candidate;
}

export function assertNoPlaintextSecretsInSpec(
  spec: McpServerSpec,
  knownSecrets: readonly string[] = [],
): void {
  if (activeInjectorFaults?.disableNativePlaintextGuard === true) {
    return;
  }
  const serialized = JSON.stringify(spec);
  const scan = scanIngressForSecrets(
    { text: serialized },
    {
      knownSecrets,
      minKnownSecretLength: 4,
    },
  );
  if (!scan.allowed) {
    throw new SecretIngressError(scan.matches, scan.totalMatches);
  }
}

export async function resolveEphemeralSpecWithSecrets(input: {
  readonly specWithoutSecrets: McpServerSpec;
  readonly vaultRefs: Readonly<Record<string, string>>;
  readonly requiredSecrets: McpCatalogEntry["requiredSecrets"];
  readonly vault: McpVaultStore;
  readonly inlineSecrets?: Readonly<Record<string, string>>;
}): Promise<{ readonly spec: McpServerSpec; readonly resolvedSecretValues: string[] }> {
  const secretByKey = new Map<string, string>();
  const resolvedValues: string[] = [];

  for (const [key, vaultRef] of Object.entries(input.vaultRefs)) {
    const plaintext = await input.vault.getSecret(vaultRef);
    if (plaintext !== null) {
      secretByKey.set(key, plaintext);
      resolvedValues.push(plaintext);
    }
  }
  for (const [key, val] of Object.entries(input.inlineSecrets ?? {})) {
    if (typeof val === "string" && val.length > 0) {
      secretByKey.set(key, val);
      resolvedValues.push(val);
    }
  }

  if (input.specWithoutSecrets.type === "stdio") {
    const env: Record<string, string> = { ...(input.specWithoutSecrets.env ?? {}) };
    for (const req of input.requiredSecrets) {
      const val = secretByKey.get(req.envOrHeader);
      if (val !== undefined) {
        env[req.envOrHeader] = val;
      }
    }
    for (const [k, val] of secretByKey.entries()) {
      if (!(k in env)) env[k] = val;
    }
    return {
      spec: {
        ...input.specWithoutSecrets,
        ...(Object.keys(env).length > 0 ? { env } : {}),
      },
      resolvedSecretValues: resolvedValues,
    };
  }

  const headers: Record<string, string> = { ...(input.specWithoutSecrets.headers ?? {}) };
  for (const req of input.requiredSecrets) {
    const val = secretByKey.get(req.envOrHeader);
    if (val === undefined) continue;
    if (req.kind === "bearer") {
      headers[req.headerName ?? "Authorization"] = val.startsWith("Bearer ")
        ? val
        : `Bearer ${val}`;
    } else {
      headers[req.headerName ?? req.envOrHeader] = val;
    }
  }
  return {
    spec: {
      ...input.specWithoutSecrets,
      ...(Object.keys(headers).length > 0 ? { headers } : {}),
    },
    resolvedSecretValues: resolvedValues,
  };
}

export async function resolveSessionMcpServerConfigs(input: {
  readonly provider: string;
  readonly records: readonly MarketplaceInjectionRecord[];
  readonly vault: McpVaultStore;
  readonly skipEndpointDnsCheck?: boolean;
}): Promise<McpServerConfig[]> {
  if (input.provider !== "claude" && input.provider !== "codex" && input.provider !== "agy") {
    return [];
  }
  const targetProvider = input.provider as McpMarketplaceProviderTarget;
  const configs: McpServerConfig[] = [];

  for (const record of input.records) {
    if (!record.enabled) continue;
    if (!record.targetProviders.includes(targetProvider)) continue;
    const { spec } = await resolveEphemeralSpecWithSecrets({
      specWithoutSecrets: record.specWithoutSecrets,
      vaultRefs: record.vaultRefs,
      requiredSecrets: record.requiredSecrets,
      vault: input.vault,
    });
    if (spec.type === "stdio") {
      configs.push({
        transport: "stdio",
        name: record.name,
        command: spec.command,
        args: spec.args ?? [],
        ...(spec.env && Object.keys(spec.env).length > 0 ? { env: spec.env } : {}),
      });
    } else if (spec.type === "http") {
      if (!input.skipEndpointDnsCheck) {
        await validateHttpEndpoint(spec.url, {
          mode: "external_download",
          allowLoopback: false,
        });
      }
      configs.push({
        transport: "http",
        name: record.name,
        url: spec.url,
        ...(spec.headers && Object.keys(spec.headers).length > 0 ? { headers: spec.headers } : {}),
      });
    }
  }
  return configs;
}
