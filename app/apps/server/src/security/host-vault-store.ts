import { randomBytes } from "node:crypto";
import {
  chmodSync,
  closeSync,
  existsSync,
  constants as fsConstants,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import type { AnySecretKey } from "@codeden/contracts";
import type { SecretStore } from "../services/secrets";
import { type SealedVaultEnvelope, sealVaultValue, unsealVaultValue } from "./vault-crypto";

const VAULT_OWNER_ID = "provider-accounts";
const NO_FOLLOW_FLAG = typeof fsConstants.O_NOFOLLOW === "number" ? fsConstants.O_NOFOLLOW : 0;

function assertNotSymlink(filePath: string): void {
  if (!existsSync(filePath)) return;
  const st = lstatSync(filePath);
  if (st.isSymbolicLink()) {
    throw new Error(`Refusing symlink in vault path: ${filePath}`);
  }
}

function readFileNoFollow(filePath: string): Buffer {
  assertNotSymlink(filePath);
  const fd = openSync(filePath, fsConstants.O_RDONLY | NO_FOLLOW_FLAG);
  try {
    return readFileSync(fd);
  } finally {
    closeSync(fd);
  }
}

function writeAtomic0600(filePath: string, data: string | Buffer): void {
  const dir = dirname(filePath);
  assertNotSymlink(dir);
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  chmodSync(dir, 0o700);
  assertNotSymlink(filePath);
  const tmp = `${filePath}.tmp-${process.pid}-${randomBytes(4).toString("hex")}`;
  const fd = openSync(
    tmp,
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_TRUNC | NO_FOLLOW_FLAG,
    0o600,
  );
  try {
    writeFileSync(fd, data);
  } finally {
    closeSync(fd);
  }
  chmodSync(tmp, 0o600);
  renameSync(tmp, filePath);
  chmodSync(filePath, 0o600);
}

function accountVaultSecretKey(accountId: string): string {
  return `provider-account.${accountId}.apiKey`;
}

export function accountVaultRef(accountId: string): string {
  return `vault:${accountVaultSecretKey(accountId)}`;
}

export interface HostVaultOptions {
  readonly home: string;
  readonly hostId?: string;
  readonly masterKeyPath?: string;
}

interface StoredVaultFile {
  readonly entries: Record<string, SealedVaultEnvelope>;
}

export class HostEncryptedVaultSecretStore {
  readonly backend = "host_vault" as const;
  private readonly vaultFile: string;
  private readonly masterKeyPath: string;
  private readonly hostId: string;

  constructor(opts: HostVaultOptions) {
    const resolvedHome = resolve(opts.home);
    const vaultDir = join(resolvedHome, "vault");
    this.vaultFile = join(vaultDir, "provider-accounts.enc.json");
    this.masterKeyPath = resolve(opts.masterKeyPath ?? join(vaultDir, ".host-master.key"));
    this.hostId = opts.hostId ?? "local-host";
  }

  async get(secretKey: string): Promise<string | null> {
    if (!existsSync(this.vaultFile)) return null;
    const store = this.readStore();
    const envelope = store.entries[secretKey];
    if (!envelope) return null;
    const masterKey = this.loadOrCreateMasterKey();
    return unsealVaultValue(envelope, masterKey, {
      hostId: this.hostId,
      ownerId: VAULT_OWNER_ID,
      vaultId: secretKey,
      purpose: "provider_account_api_key",
    });
  }

  async set(secretKey: string, value: string): Promise<void> {
    const store = this.readStore();
    const masterKey = this.loadOrCreateMasterKey();
    const envelope = sealVaultValue(value, masterKey, {
      hostId: this.hostId,
      ownerId: VAULT_OWNER_ID,
      vaultId: secretKey,
      purpose: "provider_account_api_key",
    });
    const next: StoredVaultFile = {
      entries: { ...store.entries, [secretKey]: envelope },
    };
    writeAtomic0600(this.vaultFile, `${JSON.stringify(next, null, 2)}\n`);
  }

  async delete(secretKey: string): Promise<void> {
    if (!existsSync(this.vaultFile)) return;
    const store = this.readStore();
    if (!Object.hasOwn(store.entries, secretKey)) return;
    const entries = { ...store.entries };
    delete entries[secretKey];
    writeAtomic0600(this.vaultFile, `${JSON.stringify({ entries }, null, 2)}\n`);
  }

  listKnownValues(): string[] {
    if (!existsSync(this.vaultFile)) return [];
    const store = this.readStore();
    const masterKey = this.loadOrCreateMasterKey();
    const values: string[] = [];
    for (const [secretKey, envelope] of Object.entries(store.entries)) {
      const value = this.tryUnsealKnownEntry(secretKey, envelope, masterKey);
      if (value !== null) values.push(value);
    }
    return values;
  }

  private tryUnsealKnownEntry(
    secretKey: string,
    envelope: SealedVaultEnvelope,
    masterKey: Buffer,
  ): string | null {
    try {
      return unsealVaultValue(envelope, masterKey, {
        hostId: this.hostId,
        ownerId: VAULT_OWNER_ID,
        vaultId: secretKey,
        purpose: "provider_account_api_key",
      });
    } catch {
      return null;
    }
  }

  private loadOrCreateMasterKey(): Buffer {
    if (existsSync(this.masterKeyPath)) {
      const existing = readFileNoFollow(this.masterKeyPath);
      if (existing.length >= 32) return existing.subarray(0, 32);
    }
    const generated = randomBytes(32);
    writeAtomic0600(this.masterKeyPath, generated);
    return generated;
  }

  private readStore(): StoredVaultFile {
    if (!existsSync(this.vaultFile)) return { entries: {} };
    const raw = readFileNoFollow(this.vaultFile).toString("utf8");
    const parsed = JSON.parse(raw) as { entries?: unknown };
    if (
      !parsed ||
      typeof parsed !== "object" ||
      !parsed.entries ||
      typeof parsed.entries !== "object"
    ) {
      return { entries: {} };
    }
    return { entries: parsed.entries as Record<string, SealedVaultEnvelope> };
  }
}

export interface ProviderAccountVault {
  readonly backend: "keyring" | "host_vault";
  get(accountId: string): Promise<string | null>;
  set(accountId: string, apiKey: string): Promise<void>;
  delete(accountId: string): Promise<void>;
  listKnownValues(): Promise<string[]>;
}

export function createProviderAccountVault(opts: {
  home: string;
  secrets: SecretStore;
  hostId?: string;
  masterKeyPath?: string;
}): ProviderAccountVault {
  const hostVault = new HostEncryptedVaultSecretStore({
    home: opts.home,
    hostId: opts.hostId,
    masterKeyPath: opts.masterKeyPath,
  });

  if (opts.secrets.backend === "keyring") {
    const knownKeys = new Set<string>();
    return {
      backend: "keyring",
      async get(accountId) {
        const key = accountVaultSecretKey(accountId);
        knownKeys.add(key);
        return opts.secrets.get(key as AnySecretKey);
      },
      async set(accountId, apiKey) {
        const key = accountVaultSecretKey(accountId);
        knownKeys.add(key);
        await opts.secrets.set(key as AnySecretKey, apiKey);
      },
      async delete(accountId) {
        const key = accountVaultSecretKey(accountId);
        knownKeys.delete(key);
        await opts.secrets.delete(key as AnySecretKey);
      },
      async listKnownValues() {
        const out: string[] = [];
        for (const key of knownKeys) {
          const val = await opts.secrets.get(key as AnySecretKey);
          if (val) out.push(val);
        }
        return out;
      },
    };
  }

  return {
    backend: "host_vault",
    get: (accountId) => hostVault.get(accountVaultSecretKey(accountId)),
    set: (accountId, apiKey) => hostVault.set(accountVaultSecretKey(accountId), apiKey),
    delete: (accountId) => hostVault.delete(accountVaultSecretKey(accountId)),
    listKnownValues: async () => hostVault.listKnownValues(),
  };
}
