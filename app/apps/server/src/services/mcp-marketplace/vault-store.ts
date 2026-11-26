import { createHash, randomBytes } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { McpVaultRefSchema, type SecretKey } from "@codeden/contracts";
import {
  MIN_VAULT_SECRET_LENGTH,
  type SealedVaultEnvelope,
  sealVaultValue,
  unsealVaultValue,
  type VaultAadBinding,
  VaultCryptoError,
} from "../../security/vault-crypto";
import type { SecretStore } from "../secrets";

const MCP_MASTER_KEY_SECRET_KEY = "mcp_marketplace_master_key_v1" as SecretKey;
const VAULT_FILE_VERSION = 1;

interface PersistedMcpVaultFile {
  readonly v: 1;
  readonly entries: Record<string, SealedVaultEnvelope>;
}

export interface McpVaultStoreOptions {
  readonly homeDir: string;
  readonly hostId: string;
  readonly ownerId?: string;
  readonly secretStore?: SecretStore;
}

export function buildMcpVaultRef(installId: string, secretKey: string): string {
  const ref = `vault:mcp.${installId}.${secretKey}`;
  return McpVaultRefSchema.parse(ref);
}

export function parseMcpVaultRef(
  vaultRef: string,
): { readonly installId: string; readonly secretKey: string } | null {
  const parsed = McpVaultRefSchema.safeParse(vaultRef);
  if (!parsed.success) return null;
  const body = parsed.data.slice("vault:mcp.".length);
  const dot = body.indexOf(".");
  if (dot <= 0) return null;
  return {
    installId: body.slice(0, dot),
    secretKey: body.slice(dot + 1),
  };
}

function ignoreUnsupportedChmod(fn: () => void): void {
  try {
    fn();
  } catch (error) {
    const code = (error as { code?: unknown })?.code;
    if (code !== "ENOSYS" && code !== "EPERM" && code !== "ENOTSUP") {
      throw error;
    }
  }
}

function ensurePrivateDir(dirPath: string): void {
  mkdirSync(dirPath, { recursive: true, mode: 0o700 });
  ignoreUnsupportedChmod(() => chmodSync(dirPath, 0o700));
}

function writeAtomicPrivateFile(filePath: string, data: string | Buffer): void {
  const dir = dirname(filePath);
  ensurePrivateDir(dir);
  const tmpPath = join(dir, `.tmp-${process.pid}-${Date.now()}-${randomBytes(4).toString("hex")}`);
  writeFileSync(tmpPath, data, { mode: 0o600 });
  ignoreUnsupportedChmod(() => chmodSync(tmpPath, 0o600));
  renameSync(tmpPath, filePath);
  ignoreUnsupportedChmod(() => chmodSync(filePath, 0o600));
}

export class McpVaultStore {
  readonly vaultDir: string;
  readonly vaultFilePath: string;
  readonly masterKeyFilePath: string;
  private readonly hostId: string;
  private readonly ownerId: string;
  private readonly secretStore?: SecretStore;
  private cachedMasterKey: Buffer | null = null;

  constructor(opts: McpVaultStoreOptions) {
    this.vaultDir = join(opts.homeDir, "vault");
    this.vaultFilePath = join(this.vaultDir, "mcp-secrets.v1.enc");
    this.masterKeyFilePath = join(this.vaultDir, "mcp-master.v1.key");
    this.hostId = opts.hostId.trim() || "local-host";
    this.ownerId = opts.ownerId?.trim() || "local-human";
    this.secretStore = opts.secretStore;
  }

  private aadFor(vaultRef: string): VaultAadBinding {
    return {
      hostId: this.hostId,
      ownerId: this.ownerId,
      vaultId: vaultRef.slice("vault:".length),
      purpose: "mcp_secret",
    };
  }

  private async getOrCreateMasterKey(): Promise<Buffer> {
    if (this.cachedMasterKey) return this.cachedMasterKey;

    if (this.secretStore && this.secretStore.backend === "keyring") {
      const existing = await this.secretStore.get(MCP_MASTER_KEY_SECRET_KEY);
      if (existing) {
        const decoded = Buffer.from(existing, "base64url");
        if (decoded.length === 32) {
          this.cachedMasterKey = decoded;
          return decoded;
        }
      }
      const generated = randomBytes(32);
      await this.secretStore.set(MCP_MASTER_KEY_SECRET_KEY, generated.toString("base64url"));
      this.cachedMasterKey = generated;
      return generated;
    }

    if (existsSync(this.masterKeyFilePath)) {
      const raw = readFileSync(this.masterKeyFilePath, "utf8").trim();
      const decoded = Buffer.from(raw, "base64url");
      if (decoded.length === 32) {
        this.cachedMasterKey = decoded;
        return decoded;
      }
    }

    const generated = randomBytes(32);
    writeAtomicPrivateFile(this.masterKeyFilePath, generated.toString("base64url"));
    this.cachedMasterKey = generated;
    return generated;
  }

  private readVaultFile(): PersistedMcpVaultFile {
    if (!existsSync(this.vaultFilePath)) {
      return { v: VAULT_FILE_VERSION, entries: {} };
    }
    const raw = readFileSync(this.vaultFilePath, "utf8");
    const parsed = JSON.parse(raw) as Partial<PersistedMcpVaultFile>;
    if (parsed?.v !== VAULT_FILE_VERSION || !parsed.entries || typeof parsed.entries !== "object") {
      return { v: VAULT_FILE_VERSION, entries: {} };
    }
    return {
      v: VAULT_FILE_VERSION,
      entries: { ...parsed.entries },
    };
  }

  private writeVaultFile(doc: PersistedMcpVaultFile): void {
    writeAtomicPrivateFile(this.vaultFilePath, JSON.stringify(doc));
  }

  async setSecret(installId: string, secretKey: string, plaintext: string): Promise<string> {
    if (plaintext.length < MIN_VAULT_SECRET_LENGTH) {
      throw new VaultCryptoError(
        "vault_secret_too_short",
        `Secret '${secretKey}' must be at least ${MIN_VAULT_SECRET_LENGTH} characters`,
      );
    }
    const vaultRef = buildMcpVaultRef(installId, secretKey);
    const masterKey = await this.getOrCreateMasterKey();
    const envelope = sealVaultValue(plaintext, masterKey, this.aadFor(vaultRef));
    const doc = this.readVaultFile();
    doc.entries[vaultRef] = envelope;
    this.writeVaultFile(doc);
    return vaultRef;
  }

  async getSecret(vaultRef: string): Promise<string | null> {
    if (!McpVaultRefSchema.safeParse(vaultRef).success) {
      return null;
    }
    const doc = this.readVaultFile();
    const envelope = doc.entries[vaultRef];
    if (!envelope) return null;
    const masterKey = await this.getOrCreateMasterKey();
    return unsealVaultValue(envelope, masterKey, this.aadFor(vaultRef));
  }

  hasSecret(vaultRef: string): boolean {
    if (!McpVaultRefSchema.safeParse(vaultRef).success) return false;
    const doc = this.readVaultFile();
    return Boolean(doc.entries[vaultRef]);
  }

  deleteInstallSecrets(installId: string): number {
    const prefix = `vault:mcp.${installId}.`;
    const doc = this.readVaultFile();
    let deleted = 0;
    for (const key of Object.keys(doc.entries)) {
      if (key.startsWith(prefix)) {
        delete doc.entries[key];
        deleted += 1;
      }
    }
    if (deleted > 0) {
      this.writeVaultFile(doc);
    }
    return deleted;
  }

  async resolveInstallSecrets(
    vaultRefs: Readonly<Record<string, string>>,
  ): Promise<Record<string, string>> {
    const out: Record<string, string> = {};
    for (const [envOrHeader, vaultRef] of Object.entries(vaultRefs)) {
      const value = await this.getSecret(vaultRef);
      if (value !== null) {
        out[envOrHeader] = value;
      }
    }
    return out;
  }

  async listKnownSecretValues(): Promise<string[]> {
    const doc = this.readVaultFile();
    const refs = Object.keys(doc.entries);
    if (refs.length === 0) return [];
    const masterKey = await this.getOrCreateMasterKey();
    const secrets: string[] = [];
    for (const ref of refs) {
      const envelope = doc.entries[ref];
      if (!envelope) continue;
      try {
        secrets.push(unsealVaultValue(envelope, masterKey, this.aadFor(ref)));
      } catch {
        // Ignore entries bound to another host/owner.
      }
    }
    return secrets;
  }

  verifyFilePermissions(): {
    readonly vaultMode: number | null;
    readonly masterMode: number | null;
  } {
    const modeOf = (path: string): number | null => {
      if (!existsSync(path)) return null;
      return statSync(path).mode & 0o777;
    };
    return {
      vaultMode: modeOf(this.vaultFilePath),
      masterMode: modeOf(this.masterKeyFilePath),
    };
  }

  fingerprint(vaultRef: string): string {
    return createHash("sha256").update(vaultRef, "utf8").digest("hex").slice(0, 12);
  }
}
