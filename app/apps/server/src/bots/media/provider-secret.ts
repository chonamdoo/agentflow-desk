import type { ProviderSecretKey } from "@codeden/contracts";
import { canStoreRemoteProviderSecrets, type SecretStore } from "../../services/secrets";

const PROVIDER_VAULT_REF_CAPTURE_RE = /^vault:(provider\.[a-z0-9][a-z0-9-]{0,62}\.apiKey)$/;

export type ProviderSecretErrorCode =
  | "missing_secret_ref"
  | "invalid_secret_ref"
  | "provider_keychain_unavailable"
  | "secret_not_configured";

export interface ResolveProviderApiKeyOptions {
  readonly required: boolean;
  readonly allowInMemoryFallback?: boolean;
}

export class ProviderSecretError extends Error {
  readonly code: ProviderSecretErrorCode;
  readonly secretKey: ProviderSecretKey | null;

  constructor(
    code: ProviderSecretErrorCode,
    message: string,
    secretKey: ProviderSecretKey | null = null,
  ) {
    super(message);
    this.name = "ProviderSecretError";
    this.code = code;
    this.secretKey = secretKey;
  }
}

export function parseProviderVaultRef(vaultRef: string): ProviderSecretKey | null {
  if (typeof vaultRef !== "string") return null;
  const match = PROVIDER_VAULT_REF_CAPTURE_RE.exec(vaultRef);
  if (!match?.[1]) return null;
  return match[1] as ProviderSecretKey;
}

export async function resolveProviderApiKey(
  secretStore: SecretStore,
  vaultRef: string | null | undefined,
  opts: ResolveProviderApiKeyOptions,
): Promise<string | null> {
  if (vaultRef === null || vaultRef === undefined) {
    if (!opts.required) return null;
    throw new ProviderSecretError(
      "missing_secret_ref",
      "Provider API key vaultRef is required for this endpoint",
    );
  }

  const secretKey = parseProviderVaultRef(vaultRef);
  if (secretKey === null) {
    throw new ProviderSecretError(
      "invalid_secret_ref",
      "Provider vaultRef must use the vault:provider.<slug>.apiKey namespace",
    );
  }

  if (!canStoreRemoteProviderSecrets(secretStore) && opts.allowInMemoryFallback !== true) {
    throw new ProviderSecretError(
      "provider_keychain_unavailable",
      "OS keychain is required to resolve provider API keys",
      secretKey,
    );
  }

  const secretValue = await secretStore.get(secretKey);
  if (secretValue === null || secretValue.trim().length === 0) {
    throw new ProviderSecretError(
      "secret_not_configured",
      `Provider secret '${secretKey}' is not configured in keychain`,
      secretKey,
    );
  }

  return secretValue;
}
