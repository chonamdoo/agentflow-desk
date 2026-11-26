import { createHash, randomBytes } from "node:crypto";
import {
  closeSync,
  existsSync,
  constants as fsConstants,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readdirSync,
  readFileSync,
  readSync,
  renameSync,
  unlinkSync,
  writeSync,
} from "node:fs";
import { join, resolve } from "node:path";
import type { SecretStore } from "../services/secrets";
import {
  MIN_VAULT_SECRET_LENGTH,
  redactVaultSecrets,
  type SealedVaultEnvelope,
  sealVaultValue,
  unsealVaultValue,
  type VaultAadBinding,
  VaultCryptoError,
} from "./vault-crypto";

const CONNECTOR_VAULT_PREFIX = "vault:connector.";
const SAFE_CONNECTOR_KEY_RE = /^[a-zA-Z0-9._:-]{1,128}$/;
const MASTER_KEY_BYTES = 32;
const KEYRING_MASTER_ACCOUNT = "connector-vault-master-key";

export interface ConnectorSecretVaultOptions {
  readonly homeDir: string;
  readonly hostId?: string;
  readonly ownerId?: string;
  readonly secretStore?: SecretStore;
  readonly disableSealForTests?: boolean;
}

export interface ConnectorSecretMetadata {
  readonly vaultRef: string;
  readonly fingerprint: string;
}

function normalizeConnectorKey(rawKey: string): string {
  const trimmed = rawKey.trim().replace(/^vault:connector\./, "");
  if (!SAFE_CONNECTOR_KEY_RE.test(trimmed) || trimmed.includes("..")) {
    throw new VaultCryptoError("vault_binding_invalid", "Invalid connector vault key");
  }
  return trimmed;
}

function safeFileStem(key: string): string {
  return createHash("sha256").update(key, "utf8").digest("hex");
}

function writeAtomic0600(targetPath: string, data: Buffer): void {
  const tmpPath = `${targetPath}.tmp-${process.pid}-${randomBytes(6).toString("hex")}`;
  const flags =
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | (fsConstants.O_NOFOLLOW ?? 0);
  const fd = openSync(tmpPath, flags, 0o600);
  try {
    writeSync(fd, data, 0, data.length, 0);
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
  try {
    renameSync(tmpPath, targetPath);
  } catch (error) {
    try {
      unlinkSync(tmpPath);
    } catch {
      // ignore cleanup error
    }
    throw error;
  }
}

function readRegularNoFollow(filePath: string): Buffer {
  const flags = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0);
  const fd = openSync(filePath, flags);
  try {
    const chunks: Buffer[] = [];
    const buf = Buffer.allocUnsafe(4096);
    let bytesRead = 0;
    do {
      bytesRead = readSync(fd, buf, 0, buf.length, null);
      if (bytesRead > 0) {
        chunks.push(Buffer.from(buf.subarray(0, bytesRead)));
      }
    } while (bytesRead > 0);
    return Buffer.concat(chunks);
  } finally {
    closeSync(fd);
  }
}

/**
 * AES-256-GCM encrypted vault for messenger, email, social, and MCP connector secrets.
 * Stored under `<home>/vault/connectors/` so backups with `!includeVault` exclude it automatically.
 */
export class ConnectorSecretVault {
  private readonly vaultDir: string;
  private readonly connectorsDir: string;
  private readonly masterKeyPath: string;
  private readonly hostId: string;
  private readonly ownerId: string;
  private readonly secretStore: SecretStore | undefined;
  private readonly disableSealForTests: boolean;
  private cachedMasterKey: Buffer | null = null;

  constructor(opts: ConnectorSecretVaultOptions) {
    if (opts.disableSealForTests && process.env.VITEST !== "true") {
      throw new Error("disableSealForTests is forbidden outside VITEST");
    }
    this.vaultDir = resolve(opts.homeDir, "vault");
    this.connectorsDir = join(this.vaultDir, "connectors");
    this.masterKeyPath = join(this.vaultDir, "master.key");
    this.hostId = opts.hostId?.trim() || "local-host";
    this.ownerId = opts.ownerId?.trim() || "owner";
    this.secretStore = opts.secretStore;
    this.disableSealForTests = opts.disableSealForTests === true;
    mkdirSync(this.vaultDir, { recursive: true, mode: 0o700 });
    mkdirSync(this.connectorsDir, { recursive: true, mode: 0o700 });
  }

  private getBinding(key: string): VaultAadBinding {
    return {
      hostId: this.hostId,
      ownerId: this.ownerId,
      vaultId: `connector.${key}`,
      purpose: "external-connector-secret",
    };
  }

  private envelopePath(key: string): string {
    return join(this.connectorsDir, `${safeFileStem(key)}.enc.json`);
  }

  private async resolveMasterKey(): Promise<Buffer> {
    if (this.cachedMasterKey) {
      return this.cachedMasterKey;
    }

    if (this.secretStore?.backend === "keyring") {
      try {
        const existingHex = await this.secretStore.get(KEYRING_MASTER_ACCOUNT as never);
        if (existingHex && /^[0-9a-f]{64}$/i.test(existingHex.trim())) {
          this.cachedMasterKey = Buffer.from(existingHex.trim(), "hex");
          return this.cachedMasterKey;
        }
      } catch {
        // fall back to 0600 master.key file
      }
    }

    if (existsSync(this.masterKeyPath)) {
      const st = lstatSync(this.masterKeyPath);
      if (st.isSymbolicLink() || !st.isFile()) {
        throw new VaultCryptoError("vault_key_invalid", "Vault master.key must be a regular file");
      }
      const raw = readRegularNoFollow(this.masterKeyPath).toString("utf8").trim();
      if (!/^[0-9a-f]{64}$/i.test(raw)) {
        throw new VaultCryptoError("vault_key_invalid", "Invalid vault master.key format");
      }
      this.cachedMasterKey = Buffer.from(raw, "hex");
      return this.cachedMasterKey;
    }

    const generated = randomBytes(MASTER_KEY_BYTES);
    const hex = generated.toString("hex");
    if (this.secretStore?.backend === "keyring") {
      try {
        await this.secretStore.set(KEYRING_MASTER_ACCOUNT as never, hex);
      } catch {
        writeAtomic0600(this.masterKeyPath, Buffer.from(`${hex}\n`, "utf8"));
      }
    } else {
      writeAtomic0600(this.masterKeyPath, Buffer.from(`${hex}\n`, "utf8"));
    }
    this.cachedMasterKey = generated;
    return this.cachedMasterKey;
  }

  async putJson<T extends Record<string, unknown>>(
    rawKey: string,
    payload: T,
  ): Promise<ConnectorSecretMetadata> {
    const key = normalizeConnectorKey(rawKey);
    const serialized = JSON.stringify(payload);
    if (serialized.length < MIN_VAULT_SECRET_LENGTH) {
      throw new VaultCryptoError("vault_secret_too_short", "Connector payload is too short");
    }
    if (this.disableSealForTests) {
      throw new VaultCryptoError("vault_key_invalid", "Sealing disabled for test");
    }
    const masterKey = await this.resolveMasterKey();
    const envelope = sealVaultValue(serialized, masterKey, this.getBinding(key));
    const envelopeRecord = {
      key,
      envelope,
    };
    writeAtomic0600(
      this.envelopePath(key),
      Buffer.from(`${JSON.stringify(envelopeRecord)}\n`, "utf8"),
    );
    const digest = createHash("sha256").update(serialized, "utf8").digest("hex").slice(0, 8);
    return {
      vaultRef: `${CONNECTOR_VAULT_PREFIX}${key}`,
      fingerprint: `sha256:${digest}`,
    };
  }

  async getJson<T extends Record<string, unknown>>(vaultRefOrKey: string): Promise<T | null> {
    const key = normalizeConnectorKey(vaultRefOrKey);
    const target = this.envelopePath(key);
    if (!existsSync(target)) {
      return null;
    }
    const st = lstatSync(target);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new VaultCryptoError("vault_decrypt_failed", "Refusing symlink vault entry");
    }
    const raw = readRegularNoFollow(target).toString("utf8");
    const parsed = JSON.parse(raw) as { key?: string; envelope?: SealedVaultEnvelope };
    if (!parsed?.envelope || parsed.key !== key) {
      throw new VaultCryptoError("vault_decrypt_failed", "Vault entry binding mismatch");
    }
    const masterKey = await this.resolveMasterKey();
    const plaintext = unsealVaultValue(parsed.envelope, masterKey, this.getBinding(key));
    return JSON.parse(plaintext) as T;
  }

  async delete(vaultRefOrKey: string): Promise<boolean> {
    const key = normalizeConnectorKey(vaultRefOrKey);
    const target = this.envelopePath(key);
    if (!existsSync(target)) {
      return false;
    }
    unlinkSync(target);
    return true;
  }

  listStoredKeys(): string[] {
    if (!existsSync(this.connectorsDir)) return [];
    const out: string[] = [];
    for (const file of readdirSync(this.connectorsDir)) {
      if (!file.endsWith(".enc.json")) continue;
      try {
        const raw = readFileSync(join(this.connectorsDir, file), "utf8");
        const parsed = JSON.parse(raw) as { key?: string };
        if (typeof parsed.key === "string") {
          out.push(parsed.key);
        }
      } catch {
        // ignore unreadable file
      }
    }
    return out;
  }

  redact(text: string, secrets: readonly (string | undefined)[]): string {
    const valid = secrets.filter(
      (s): s is string => typeof s === "string" && s.length >= MIN_VAULT_SECRET_LENGTH,
    );
    return redactVaultSecrets(text, valid);
  }
}

export function isConnectorVaultRef(vaultRef: string | null | undefined): boolean {
  return typeof vaultRef === "string" && vaultRef.startsWith(CONNECTOR_VAULT_PREFIX);
}
