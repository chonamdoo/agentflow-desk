import { createDecipheriv, hkdfSync } from "node:crypto";
import type { ViewTarget } from "../browser/view-target";

export const VAULT_MAGIC = "afdesk.vault.v1" as const;
export const VAULT_ENVELOPE_VERSION = 1 as const;

const SALT_BYTES = 32;
const IV_BYTES = 12;
const TAG_BYTES = 16;
const KEY_BYTES = 32;
const BASE64URL_PATTERN = /^[A-Za-z0-9_-]*$/;

export type ElectronOpaqueFillErrorCode =
  | "E_VAULT_BINDING_INVALID"
  | "E_VAULT_KEY_UNAVAILABLE"
  | "E_VAULT_ENVELOPE_MISSING"
  | "E_VAULT_DECRYPT_FAILED"
  | "E_CDP_TARGET_UNAVAILABLE"
  | "E_CDP_FOCUS_FAILED"
  | "E_CDP_INSERT_FAILED"
  | "E_ESTOPPED"
  | "E_STALE_REDACTION_COORDS";

export class ElectronCdpOpaqueFillError extends Error {
  readonly code: ElectronOpaqueFillErrorCode;

  constructor(code: ElectronOpaqueFillErrorCode, message: string) {
    super(message);
    this.name = "ElectronCdpOpaqueFillError";
    this.code = code;
  }
}

export interface MainVaultAadBinding {
  readonly hostId: string;
  readonly ownerId: string;
  readonly vaultId: string;
  readonly origin?: string;
  readonly purpose?: string;
}

export interface MainSealedVaultEnvelope {
  readonly v: 1;
  readonly alg: "aes-256-gcm";
  readonly kdf: "hkdf-sha256";
  readonly salt: string;
  readonly iv: string;
  readonly tag: string;
  readonly ciphertext: string;
}

export interface VaultMasterKeyUnwrapper {
  unwrapMasterKey(): Promise<Buffer>;
}

export interface ElectronSafeStorageLike {
  isEncryptionAvailable(): boolean;
  decryptString(encrypted: Buffer): string;
}

export interface KeyringEntryLike {
  getPassword(): string | null | Promise<string | null>;
}

export interface CdpCommandSender {
  sendCommand(
    method: string,
    params?: Record<string, unknown>,
    childSessionId?: string,
  ): Promise<unknown>;
  isAlive(): boolean;
}

export interface MainOpaqueFillDecryptAndInsertParams {
  readonly credentialId: string;
  readonly aadBinding: MainVaultAadBinding;
  readonly aad: Buffer;
  readonly backendNodeId: number;
  readonly childSessionId?: string;
  readonly onPlaintextForRedaction?: (plaintext: Buffer) => void;
  readonly assertNotEstopped: () => void;
}

export interface MainOpaqueFillResult {
  readonly status: "filled";
  readonly backendNodeId: number;
  readonly credentialId: string;
}

export interface LiveNodeBoundingBox {
  readonly backendNodeId: number;
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

function assertNonEmptyBindingField(value: string, field: string): string {
  if (
    typeof value !== "string" ||
    value.length === 0 ||
    value !== value.trim() ||
    value.includes("\0")
  ) {
    throw new ElectronCdpOpaqueFillError(
      "E_VAULT_BINDING_INVALID",
      `Invalid vault binding field: ${field}`,
    );
  }
  return value;
}

function normalizeBindingOrigin(origin: string | undefined): string {
  if (origin === undefined) return "";
  const trimmed = origin.trim();
  if (trimmed.length === 0) return "";
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new ElectronCdpOpaqueFillError(
      "E_VAULT_BINDING_INVALID",
      "Vault origin is not a valid URL",
    );
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new ElectronCdpOpaqueFillError(
      "E_VAULT_BINDING_INVALID",
      "Vault origin must use http or https",
    );
  }
  return parsed.origin.toLowerCase();
}

export function buildStaticVaultAad(binding: MainVaultAadBinding): Buffer {
  const hostId = assertNonEmptyBindingField(binding.hostId, "hostId");
  const ownerId = assertNonEmptyBindingField(binding.ownerId, "ownerId");
  const vaultId = assertNonEmptyBindingField(binding.vaultId, "vaultId");
  const origin = normalizeBindingOrigin(binding.origin);
  const purpose = binding.purpose ? assertNonEmptyBindingField(binding.purpose, "purpose") : "";
  return Buffer.from(
    JSON.stringify([VAULT_MAGIC, hostId, ownerId, vaultId, origin, purpose]),
    "utf8",
  );
}

function decodeCanonicalBase64Url(encoded: string): Buffer | null {
  if (typeof encoded !== "string" || !BASE64URL_PATTERN.test(encoded)) return null;
  const buf = Buffer.from(encoded, "base64url");
  if (buf.toString("base64url") !== encoded) return null;
  return buf;
}

export function decodeMasterKeyString(raw: string): Buffer {
  const trimmed = raw.trim();
  if (/^[0-9a-f]{64}$/i.test(trimmed)) {
    return Buffer.from(trimmed, "hex");
  }
  if (BASE64URL_PATTERN.test(trimmed)) {
    const b64u = Buffer.from(trimmed, "base64url");
    if (b64u.length === KEY_BYTES) {
      return b64u;
    }
  }
  const b64 = Buffer.from(trimmed, "base64");
  if (b64.length === KEY_BYTES) {
    return b64;
  }
  throw new ElectronCdpOpaqueFillError(
    "E_VAULT_KEY_UNAVAILABLE",
    "Unwrapped master key did not decode to 32 bytes",
  );
}

export function createSafeStorageVaultKeyUnwrapper(opts: {
  readonly safeStorage: ElectronSafeStorageLike;
  readonly readWrappedKey: () => Promise<Buffer | null>;
}): VaultMasterKeyUnwrapper {
  return {
    async unwrapMasterKey(): Promise<Buffer> {
      if (!opts.safeStorage.isEncryptionAvailable()) {
        throw new ElectronCdpOpaqueFillError(
          "E_VAULT_KEY_UNAVAILABLE",
          "Electron safeStorage encryption is unavailable",
        );
      }
      const wrapped = await opts.readWrappedKey();
      if (!wrapped || wrapped.length === 0) {
        throw new ElectronCdpOpaqueFillError(
          "E_VAULT_KEY_UNAVAILABLE",
          "Wrapped vault master key is missing",
        );
      }
      let decryptedHexOrB64: string;
      try {
        decryptedHexOrB64 = opts.safeStorage.decryptString(wrapped);
      } catch {
        throw new ElectronCdpOpaqueFillError(
          "E_VAULT_KEY_UNAVAILABLE",
          "Failed to unwrap vault master key via safeStorage",
        );
      }
      return decodeMasterKeyString(decryptedHexOrB64);
    },
  };
}

export function createKeyringVaultKeyUnwrapper(opts: {
  readonly createEntry: () => Promise<KeyringEntryLike> | KeyringEntryLike;
}): VaultMasterKeyUnwrapper {
  return {
    async unwrapMasterKey(): Promise<Buffer> {
      let secret: string | null;
      try {
        const entry = await opts.createEntry();
        secret = await entry.getPassword();
      } catch {
        throw new ElectronCdpOpaqueFillError(
          "E_VAULT_KEY_UNAVAILABLE",
          "Failed to unwrap vault master key from OS keyring",
        );
      }
      if (!secret) {
        throw new ElectronCdpOpaqueFillError(
          "E_VAULT_KEY_UNAVAILABLE",
          "Vault master key not found in OS keyring",
        );
      }
      return decodeMasterKeyString(secret);
    },
  };
}

export function unsealVaultEnvelopeToBuffer(
  envelope: MainSealedVaultEnvelope,
  masterKey: Buffer,
  binding: MainVaultAadBinding,
): Buffer {
  if (!Buffer.isBuffer(masterKey) || masterKey.length < KEY_BYTES) {
    throw new ElectronCdpOpaqueFillError(
      "E_VAULT_KEY_UNAVAILABLE",
      "Master key must be at least 32 bytes",
    );
  }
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
    throw new ElectronCdpOpaqueFillError("E_VAULT_DECRYPT_FAILED", "Invalid vault envelope format");
  }
  const aad = buildStaticVaultAad(binding);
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
    throw new ElectronCdpOpaqueFillError(
      "E_VAULT_DECRYPT_FAILED",
      "Malformed vault envelope bytes",
    );
  }
  const hostId = assertNonEmptyBindingField(binding.hostId, "hostId");
  const info = Buffer.from(`${VAULT_MAGIC}:${hostId}`, "utf8");
  const derivedKey = Buffer.from(hkdfSync("sha256", masterKey, salt, info, KEY_BYTES));
  let firstChunk: Buffer | null = null;
  let finalChunk: Buffer | null = null;
  try {
    const decipher = createDecipheriv("aes-256-gcm", derivedKey, iv);
    decipher.setAAD(aad);
    decipher.setAuthTag(tag);
    firstChunk = decipher.update(ciphertext);
    finalChunk = decipher.final();
    return Buffer.concat([firstChunk, finalChunk]);
  } catch {
    throw new ElectronCdpOpaqueFillError(
      "E_VAULT_DECRYPT_FAILED",
      "Vault envelope authentication or decryption failed",
    );
  } finally {
    firstChunk?.fill(0);
    finalChunk?.fill(0);
    derivedKey.fill(0);
  }
}

export function createViewTargetCdpSender(
  target: Pick<ViewTarget, "send" | "gone">,
): CdpCommandSender {
  return {
    isAlive: () => !target.gone,
    sendCommand: (method, params, childSessionId) => target.send(method, params, childSessionId),
  };
}

export interface ElectronMainCdpOpaqueFillOptions {
  readonly keyUnwrapper: VaultMasterKeyUnwrapper;
  readonly loadEnvelope: (
    vaultId: string,
  ) => Promise<MainSealedVaultEnvelope | null> | MainSealedVaultEnvelope | null;
  readonly cdp: CdpCommandSender;
  readonly log?: (sanitizedMessage: string) => void;
}

export class ElectronMainCdpOpaqueFillExecutor {
  private readonly keyUnwrapper: VaultMasterKeyUnwrapper;
  private readonly loadEnvelope: ElectronMainCdpOpaqueFillOptions["loadEnvelope"];
  private readonly cdp: CdpCommandSender;
  private readonly log?: (sanitizedMessage: string) => void;

  constructor(options: ElectronMainCdpOpaqueFillOptions) {
    this.keyUnwrapper = options.keyUnwrapper;
    this.loadEnvelope = options.loadEnvelope;
    this.cdp = options.cdp;
    this.log = options.log;
  }

  async decryptAndInsert(params: MainOpaqueFillDecryptAndInsertParams): Promise<void> {
    await this.executeFill(params);
  }

  async executeFill(params: MainOpaqueFillDecryptAndInsertParams): Promise<MainOpaqueFillResult> {
    if (!Number.isInteger(params.backendNodeId) || params.backendNodeId <= 0) {
      throw new ElectronCdpOpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "backendNodeId must be a positive integer",
      );
    }
    if (params.aadBinding.vaultId !== params.credentialId) {
      throw new ElectronCdpOpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "Vault AAD binding vaultId must match credentialId",
      );
    }
    const expectedAad = buildStaticVaultAad(params.aadBinding);
    if (!Buffer.isBuffer(params.aad) || !params.aad.equals(expectedAad)) {
      throw new ElectronCdpOpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "Supplied AAD does not match static at-rest VaultAadBinding",
      );
    }
    if (!this.cdp.isAlive()) {
      throw new ElectronCdpOpaqueFillError(
        "E_CDP_TARGET_UNAVAILABLE",
        "CDP browser target is closed or detached",
      );
    }

    params.assertNotEstopped();
    const envelope = await this.loadEnvelope(params.credentialId);
    if (!envelope) {
      throw new ElectronCdpOpaqueFillError(
        "E_VAULT_ENVELOPE_MISSING",
        `Sealed vault envelope not found for credential ${params.credentialId}`,
      );
    }

    let masterKey: Buffer | null = null;
    let plaintext: Buffer | null = null;
    try {
      masterKey = await this.keyUnwrapper.unwrapMasterKey();
      params.assertNotEstopped();
      plaintext = unsealVaultEnvelopeToBuffer(envelope, masterKey, params.aadBinding);
      masterKey.fill(0);
      masterKey = null;

      if (params.onPlaintextForRedaction) {
        const redactionCopy = Buffer.from(plaintext);
        try {
          params.onPlaintextForRedaction(redactionCopy);
        } finally {
          redactionCopy.fill(0);
        }
      }

      params.assertNotEstopped();
      if (!this.cdp.isAlive()) {
        throw new ElectronCdpOpaqueFillError(
          "E_CDP_TARGET_UNAVAILABLE",
          "CDP browser target closed before focus",
        );
      }

      try {
        await this.cdp.sendCommand(
          "DOM.focus",
          { backendNodeId: params.backendNodeId },
          params.childSessionId,
        );
      } catch {
        throw new ElectronCdpOpaqueFillError(
          "E_CDP_FOCUS_FAILED",
          `CDP DOM.focus failed for backendNodeId ${params.backendNodeId}`,
        );
      }

      params.assertNotEstopped();
      try {
        await this.cdp.sendCommand(
          "Input.insertText",
          { text: plaintext.toString("utf8") },
          params.childSessionId,
        );
      } catch {
        throw new ElectronCdpOpaqueFillError(
          "E_CDP_INSERT_FAILED",
          `CDP Input.insertText failed for backendNodeId ${params.backendNodeId}`,
        );
      }

      this.log?.(
        `opaque-fill: completed CDP insertion for credential ${params.credentialId} on node ${params.backendNodeId}`,
      );
      return {
        status: "filled",
        backendNodeId: params.backendNodeId,
        credentialId: params.credentialId,
      };
    } finally {
      if (plaintext) {
        plaintext.fill(0);
      }
      if (masterKey) {
        masterKey.fill(0);
      }
    }
  }

  async setScriptExecutionDisabled(disabled: boolean, childSessionId?: string): Promise<void> {
    if (!this.cdp.isAlive()) {
      throw new ElectronCdpOpaqueFillError(
        "E_CDP_TARGET_UNAVAILABLE",
        "CDP browser target is closed or detached",
      );
    }
    await this.cdp.sendCommand(
      "Emulation.setScriptExecutionDisabled",
      { value: disabled },
      childSessionId,
    );
  }

  async resolveLiveNodeBoundingBoxes(
    backendNodeIds: readonly number[],
    childSessionId?: string,
  ): Promise<LiveNodeBoundingBox[]> {
    if (!this.cdp.isAlive()) {
      throw new ElectronCdpOpaqueFillError(
        "E_CDP_TARGET_UNAVAILABLE",
        "CDP browser target is closed or detached",
      );
    }
    const boxes: LiveNodeBoundingBox[] = [];
    for (const backendNodeId of backendNodeIds) {
      const raw = (await this.cdp
        .sendCommand("DOM.getBoxModel", { backendNodeId }, childSessionId)
        .catch(() => null)) as {
        model?: { border?: number[]; content?: number[] };
      } | null;
      const quad = raw?.model?.border ?? raw?.model?.content;
      if (!Array.isArray(quad) || quad.length < 8) {
        throw new ElectronCdpOpaqueFillError(
          "E_STALE_REDACTION_COORDS",
          `Unable to resolve live box model for sensitive node ${backendNodeId}`,
        );
      }
      const xs = [quad[0] ?? 0, quad[2] ?? 0, quad[4] ?? 0, quad[6] ?? 0];
      const ys = [quad[1] ?? 0, quad[3] ?? 0, quad[5] ?? 0, quad[7] ?? 0];
      const minX = Math.min(...xs);
      const maxX = Math.max(...xs);
      const minY = Math.min(...ys);
      const maxY = Math.max(...ys);
      const width = maxX - minX;
      const height = maxY - minY;
      if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0) {
        throw new ElectronCdpOpaqueFillError(
          "E_STALE_REDACTION_COORDS",
          `Invalid live bounding box dimensions for sensitive node ${backendNodeId}`,
        );
      }
      boxes.push({ backendNodeId, x: minX, y: minY, width, height });
    }
    return boxes;
  }
}

export function createElectronMainOpaqueFillExecutor(
  options: ElectronMainCdpOpaqueFillOptions,
): ElectronMainCdpOpaqueFillExecutor {
  return new ElectronMainCdpOpaqueFillExecutor(options);
}
