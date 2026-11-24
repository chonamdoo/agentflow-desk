import { createCipheriv, createDecipheriv, hkdfSync, randomBytes } from "node:crypto";
import { ServiceError } from "../services/errors";

export const VAULT_ENVELOPE_VERSION = 1;
export const VAULT_MAGIC = "afdesk.vault.v1";
export const MIN_VAULT_SECRET_LENGTH = 4;

const SALT_BYTES = 32;
const IV_BYTES = 12;
const TAG_BYTES = 16;
const KEY_BYTES = 32;

const BASE64URL_PATTERN = /^[A-Za-z0-9_-]*$/;
const VALID_ENV_NAME_PATTERN = /^[A-Za-z_][A-Za-z0-9_]*$/;

const SENSITIVE_ENV_NAME_PATTERN =
  /(?:^|_)(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASSPHRASE|CREDENTIAL|CREDENTIALS|AUTH|COOKIE|COOKIES|PRIVATE_KEY|SIGNING|CERT|VAULT|PROXY|DATABASE_URL|DSN)(?:$|_)|(?:PASSWORD|PASSWD|PASSPHRASE|APIKEY|SECRET|PRIVATE_KEY|TLS_REJECT_UNAUTHORIZED)/i;

const SENSITIVE_ENV_PREFIXES: readonly string[] = [
  "CODEDEN_",
  "AFDESK_",
  "ANTHROPIC_",
  "OPENAI_",
  "GEMINI_",
  "GOOGLE_",
  "AWS_",
  "AZURE_",
  "GH_",
  "GITHUB_",
  "STRIPE_",
  "SLACK_",
  "TELEGRAM_",
  "DYLD_",
  "LD_",
  "NODE_OPTIONS",
  "NODE_EXTRA_CA_CERTS",
  "BASH_ENV",
  "PYTHONSTARTUP",
  "PYTHONPATH",
];

const SAFE_WORKER_ENV_ALLOWLIST: ReadonlySet<string> = new Set([
  "PATH",
  "HOME",
  "USER",
  "LOGNAME",
  "SHELL",
  "TERM",
  "LANG",
  "LC_ALL",
  "LC_CTYPE",
  "TZ",
  "TMPDIR",
  "TMP",
  "TEMP",
  "NO_COLOR",
  "FORCE_COLOR",
]);

export const EXTRA_SAFE_WORKER_ENV_ALLOWLIST: ReadonlySet<string> = new Set([
  "PLAYWRIGHT_BROWSERS_PATH",
  "PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD",
  "CI",
  "COLORTERM",
  "TERM_PROGRAM",
  "XDG_CACHE_HOME",
  "XDG_CONFIG_HOME",
  "XDG_DATA_HOME",
  "XDG_STATE_HOME",
  "XDG_RUNTIME_DIR",
]);

export interface VaultAadBinding {
  readonly hostId: string;
  readonly ownerId: string;
  readonly vaultId: string;
  readonly origin?: string;
  readonly purpose?: string;
}

export interface SealedVaultEnvelope {
  readonly v: 1;
  readonly alg: "aes-256-gcm";
  readonly kdf: "hkdf-sha256";
  readonly salt: string;
  readonly iv: string;
  readonly tag: string;
  readonly ciphertext: string;
}

export class VaultCryptoError extends ServiceError {
  constructor(
    code:
      | "vault_key_invalid"
      | "vault_binding_invalid"
      | "vault_secret_too_short"
      | "vault_decrypt_failed",
    message: string,
  ) {
    super(code === "vault_decrypt_failed" ? 403 : 400, code, message);
    this.name = "VaultCryptoError";
  }
}

function assertNonEmptyField(value: string, field: string): string {
  if (value.length === 0 || value !== value.trim() || value.includes("\0")) {
    throw new VaultCryptoError("vault_binding_invalid", `Invalid vault binding field: ${field}`);
  }
  return value;
}

function normalizeOptionalOrigin(origin: string | undefined): string {
  if (origin === undefined) return "";
  const trimmed = origin.trim();
  if (trimmed.length === 0) return "";
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      throw new VaultCryptoError("vault_binding_invalid", "Vault origin must use http or https");
    }
    return parsed.origin.toLowerCase();
  } catch (error) {
    if (error instanceof VaultCryptoError) throw error;
    throw new VaultCryptoError("vault_binding_invalid", "Vault origin is not a valid URL");
  }
}

export function buildVaultAad(binding: VaultAadBinding): Buffer {
  const hostId = assertNonEmptyField(binding.hostId, "hostId");
  const ownerId = assertNonEmptyField(binding.ownerId, "ownerId");
  const vaultId = assertNonEmptyField(binding.vaultId, "vaultId");
  const origin = normalizeOptionalOrigin(binding.origin);
  const purpose = binding.purpose ? assertNonEmptyField(binding.purpose, "purpose") : "";
  return Buffer.from(
    JSON.stringify([VAULT_MAGIC, hostId, ownerId, vaultId, origin, purpose]),
    "utf8",
  );
}

export function deriveHostVaultKey(masterKey: Buffer, hostId: string, salt: Buffer): Buffer {
  if (!Buffer.isBuffer(masterKey) || masterKey.length < KEY_BYTES) {
    throw new VaultCryptoError("vault_key_invalid", "Master key must be at least 32 bytes");
  }
  if (!Buffer.isBuffer(salt) || salt.length !== SALT_BYTES) {
    throw new VaultCryptoError("vault_key_invalid", "Vault salt must be 32 bytes");
  }
  const normalizedHostId = assertNonEmptyField(hostId, "hostId");
  const info = Buffer.from(`${VAULT_MAGIC}:${normalizedHostId}`, "utf8");
  return Buffer.from(hkdfSync("sha256", masterKey, salt, info, KEY_BYTES));
}

export function sealVaultValue(
  plaintext: string,
  masterKey: Buffer,
  binding: VaultAadBinding,
): SealedVaultEnvelope {
  if (typeof plaintext !== "string" || plaintext.length < MIN_VAULT_SECRET_LENGTH) {
    throw new VaultCryptoError(
      "vault_secret_too_short",
      `Vault secret must be at least ${MIN_VAULT_SECRET_LENGTH} characters`,
    );
  }
  const aad = buildVaultAad(binding);
  const salt = randomBytes(SALT_BYTES);
  const iv = randomBytes(IV_BYTES);
  const key = deriveHostVaultKey(masterKey, binding.hostId, salt);
  try {
    const cipher = createCipheriv("aes-256-gcm", key, iv);
    cipher.setAAD(aad);
    const encrypted = Buffer.concat([cipher.update(plaintext, "utf8"), cipher.final()]);
    const tag = cipher.getAuthTag();
    return {
      v: VAULT_ENVELOPE_VERSION,
      alg: "aes-256-gcm",
      kdf: "hkdf-sha256",
      salt: salt.toString("base64url"),
      iv: iv.toString("base64url"),
      tag: tag.toString("base64url"),
      ciphertext: encrypted.toString("base64url"),
    };
  } finally {
    key.fill(0);
  }
}

function decodeCanonicalBase64Url(encoded: string): Buffer | null {
  if (!BASE64URL_PATTERN.test(encoded)) return null;
  const buf = Buffer.from(encoded, "base64url");
  if (buf.toString("base64url") !== encoded) return null;
  return buf;
}

export function unsealVaultValue(
  envelope: SealedVaultEnvelope,
  masterKey: Buffer,
  binding: VaultAadBinding,
): string {
  if (
    !envelope ||
    envelope.v !== VAULT_ENVELOPE_VERSION ||
    envelope.alg !== "aes-256-gcm" ||
    envelope.kdf !== "hkdf-sha256" ||
    typeof envelope.salt !== "string" ||
    typeof envelope.iv !== "string" ||
    typeof envelope.tag !== "string" ||
    typeof envelope.ciphertext !== "string"
  ) {
    throw new VaultCryptoError("vault_decrypt_failed", "Failed to decrypt vault entry");
  }
  const aad = buildVaultAad(binding);
  const salt = decodeCanonicalBase64Url(envelope.salt);
  const iv = decodeCanonicalBase64Url(envelope.iv);
  const tag = decodeCanonicalBase64Url(envelope.tag);
  const ciphertext = decodeCanonicalBase64Url(envelope.ciphertext);
  if (
    !salt ||
    !iv ||
    !tag ||
    !ciphertext ||
    salt.length !== SALT_BYTES ||
    iv.length !== IV_BYTES ||
    tag.length !== TAG_BYTES
  ) {
    throw new VaultCryptoError("vault_decrypt_failed", "Failed to decrypt vault entry");
  }
  const key = deriveHostVaultKey(masterKey, binding.hostId, salt);
  try {
    const decipher = createDecipheriv("aes-256-gcm", key, iv);
    decipher.setAAD(aad);
    decipher.setAuthTag(tag);
    const decrypted = Buffer.concat([decipher.update(ciphertext), decipher.final()]);
    try {
      return decrypted.toString("utf8");
    } finally {
      decrypted.fill(0);
    }
  } catch {
    throw new VaultCryptoError("vault_decrypt_failed", "Failed to decrypt vault entry");
  } finally {
    key.fill(0);
  }
}

function htmlEscapeSecret(raw: string, apostropheEntity: string): string {
  return raw
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", apostropheEntity);
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export function redactVaultSecrets(text: string, secrets: readonly string[]): string {
  const variants = new Set<string>();
  for (const raw of secrets) {
    if (typeof raw !== "string" || raw.length < MIN_VAULT_SECRET_LENGTH) continue;
    variants.add(raw);
    const jsonEscaped = JSON.stringify(raw).slice(1, -1);
    if (jsonEscaped !== raw) variants.add(jsonEscaped);
    const urlEncoded = encodeURIComponent(raw);
    if (urlEncoded !== raw) variants.add(urlEncoded);
    const formEncoded = new URLSearchParams([["v", raw]]).toString().slice(2);
    if (formEncoded !== raw) variants.add(formEncoded);
    const htmlNumeric = htmlEscapeSecret(raw, "&#39;");
    if (htmlNumeric !== raw) variants.add(htmlNumeric);
    const htmlHex = htmlEscapeSecret(raw, "&#x27;");
    if (htmlHex !== raw) variants.add(htmlHex);
    if (raw.length >= 6) {
      const buf = Buffer.from(raw, "utf8");
      variants.add(buf.toString("base64"));
      variants.add(buf.toString("base64url"));
      const hexLower = buf.toString("hex");
      variants.add(hexLower);
      variants.add(hexLower.toUpperCase());
    }
  }
  const ordered = [...variants].sort((a, b) => b.length - a.length);
  if (ordered.length === 0) return text;
  const pattern = new RegExp(ordered.map(escapeRegExp).join("|"), "g");
  return text.replace(pattern, "[vault-redacted]");
}

export function isSensitiveEnvName(name: string): boolean {
  const upper = name.toUpperCase();
  if (SENSITIVE_ENV_NAME_PATTERN.test(upper)) return true;
  for (const prefix of SENSITIVE_ENV_PREFIXES) {
    if (upper === prefix || upper.startsWith(prefix)) return true;
  }
  return false;
}

function valueContainsKnownSecret(value: string, knownSecrets: readonly string[]): boolean {
  for (const secret of knownSecrets) {
    if (typeof secret !== "string" || secret.length === 0) continue;
    if (value === secret) return true;
    if (secret.length >= MIN_VAULT_SECRET_LENGTH && value.includes(secret)) return true;
  }
  return false;
}

export function buildSafeWorkerEnv(
  hostEnv: Readonly<Record<string, string | undefined>>,
  extraSafe: Readonly<Record<string, string>> = {},
  knownSecrets: readonly string[] = [],
): Record<string, string> {
  const safe: Record<string, string> = {};
  const isWindows = process.platform === "win32";
  for (const [key, value] of Object.entries(hostEnv)) {
    if (value === undefined) continue;
    const allowKey = isWindows ? key.toUpperCase() : key;
    if (!SAFE_WORKER_ENV_ALLOWLIST.has(allowKey)) continue;
    if (isSensitiveEnvName(key)) continue;
    if (valueContainsKnownSecret(value, knownSecrets)) continue;
    safe[key] = value;
  }
  for (const [key, value] of Object.entries(extraSafe)) {
    if (
      !VALID_ENV_NAME_PATTERN.test(key) ||
      SAFE_WORKER_ENV_ALLOWLIST.has(key.toUpperCase()) ||
      !EXTRA_SAFE_WORKER_ENV_ALLOWLIST.has(key) ||
      isSensitiveEnvName(key)
    ) {
      throw new VaultCryptoError(
        "vault_binding_invalid",
        `Refusing to inject disallowed env variable into worker: ${key}`,
      );
    }
    if (valueContainsKnownSecret(value, knownSecrets)) {
      throw new VaultCryptoError(
        "vault_binding_invalid",
        `Refusing to inject vault secret value into worker env: ${key}`,
      );
    }
    safe[key] = value;
  }
  return safe;
}
