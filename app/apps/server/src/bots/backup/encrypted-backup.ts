import {
  createCipheriv,
  createDecipheriv,
  createHash,
  randomBytes,
  scrypt,
  timingSafeEqual,
} from "node:crypto";
import { constants as fsConstants } from "node:fs";
import {
  chmod,
  lstat,
  mkdir,
  open,
  readdir,
  readFile,
  realpath,
  rename,
  unlink,
} from "node:fs/promises";
import { dirname, join, resolve, sep } from "node:path";
import { z } from "zod";

export const ENCRYPTED_BACKUP_SCHEMA_ID = "agentflow.encrypted-backup/1" as const;
export const DEFAULT_ENCRYPTED_CHUNK_BYTES = 1024 * 1024;
export const MIN_ENCRYPTED_CHUNK_BYTES = 1024;
export const MAX_ENCRYPTED_CHUNK_BYTES = 16 * 1024 * 1024;
export const MAX_ENCRYPTED_BACKUP_FILES = 4096;
export const MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES = 128 * 1024 * 1024;

const MAGIC_HEADER = Buffer.from("AFBK01\n", "utf8");
const SCRYPT_N = 16384;
const SCRYPT_R = 8;
const SCRYPT_P = 1;
const KEY_BYTES = 32;
const BUNDLE_ID_BYTES = 8;
const GCM_TAG_BYTES = 16;

const WrappedKeySlotSchema = z
  .object({
    slot: z.enum(["passphrase", "keychain"]),
    ivHex: z.string().regex(/^[0-9a-f]{24}$/),
    tagHex: z.string().regex(/^[0-9a-f]{32}$/),
    ciphertextHex: z.string().regex(/^[0-9a-f]{64}$/),
  })
  .strict();

export const EncryptedBackupHeaderSchema = z
  .object({
    schema: z.literal(ENCRYPTED_BACKUP_SCHEMA_ID),
    bundleId: z.string().regex(/^[0-9a-f]{16}$/),
    chunkSizeBytes: z.number().int().min(MIN_ENCRYPTED_CHUNK_BYTES).max(MAX_ENCRYPTED_CHUNK_BYTES),
    chunkCount: z.number().int().positive().max(1_000_000),
    plaintextBytes: z.number().int().nonnegative().max(MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES),
    manifestSha256: z.string().regex(/^[0-9a-f]{64}$/),
    createdAt: z.string().datetime(),
    vaultIncluded: z.boolean(),
    kdf: z
      .object({
        algorithm: z.literal("scrypt"),
        saltHex: z.string().regex(/^[0-9a-f]{32}$/),
        N: z.number().int().positive(),
        r: z.number().int().positive(),
        p: z.number().int().positive(),
      })
      .strict(),
    wrappedKeys: z.array(WrappedKeySlotSchema).min(1).max(2),
  })
  .strict();

export type EncryptedBackupHeader = z.infer<typeof EncryptedBackupHeaderSchema>;

const InnerManifestEntrySchema = z
  .object({
    relativePath: z.string().min(1).max(260),
    sizeBytes: z.number().int().nonnegative(),
    sha256: z.string().regex(/^[0-9a-f]{64}$/),
  })
  .strict();

const InnerBackupManifestSchema = z
  .object({
    schema: z.literal(1),
    files: z.array(InnerManifestEntrySchema).max(MAX_ENCRYPTED_BACKUP_FILES),
  })
  .strict();

export type InnerBackupManifest = z.infer<typeof InnerBackupManifestSchema>;

function deriveScryptKey(
  passphrase: string,
  salt: Buffer,
  params: { N: number; r: number; p: number },
): Promise<Buffer> {
  return new Promise((resolveKey, rejectKey) => {
    scrypt(
      passphrase,
      salt,
      KEY_BYTES,
      { N: params.N, r: params.r, p: params.p, maxmem: 64 * 1024 * 1024 },
      (err, derived) => {
        if (err) rejectKey(err);
        else resolveKey(derived);
      },
    );
  });
}

function wrapDataKey(
  kek: Buffer,
  dek: Buffer,
  slot: "passphrase" | "keychain",
  bundleIdHex: string,
): z.infer<typeof WrappedKeySlotSchema> {
  const iv = randomBytes(12);
  const aad = Buffer.from(`agentflow.backup.wrap.${slot}/1:${bundleIdHex}`, "utf8");
  const cipher = createCipheriv("aes-256-gcm", kek, iv);
  cipher.setAAD(aad);
  const ct = Buffer.concat([cipher.update(dek), cipher.final()]);
  const tag = cipher.getAuthTag();
  return {
    slot,
    ivHex: iv.toString("hex"),
    tagHex: tag.toString("hex"),
    ciphertextHex: ct.toString("hex"),
  };
}

function unwrapDataKey(
  kek: Buffer,
  wrapped: z.infer<typeof WrappedKeySlotSchema>,
  bundleIdHex: string,
): Buffer {
  const iv = Buffer.from(wrapped.ivHex, "hex");
  const tag = Buffer.from(wrapped.tagHex, "hex");
  const ct = Buffer.from(wrapped.ciphertextHex, "hex");
  const aad = Buffer.from(`agentflow.backup.wrap.${wrapped.slot}/1:${bundleIdHex}`, "utf8");
  const decipher = createDecipheriv("aes-256-gcm", kek, iv);
  decipher.setAAD(aad);
  decipher.setAuthTag(tag);
  return Buffer.concat([decipher.update(ct), decipher.final()]);
}

function buildChunkNonce(bundleIdBuf: Buffer, chunkIndex: number): Buffer {
  const nonce = Buffer.alloc(12);
  bundleIdBuf.copy(nonce, 0, 0, 8);
  nonce.writeUInt32BE(chunkIndex, 8);
  return nonce;
}

function buildChunkAad(bundleIdBuf: Buffer, chunkIndex: number, isFinal: boolean): Buffer {
  const aad = Buffer.alloc(13);
  bundleIdBuf.copy(aad, 0, 0, 8);
  aad.writeUInt32BE(chunkIndex, 8);
  aad.writeUInt8(isFinal ? 1 : 0, 12);
  return aad;
}

function sha256Hex(buf: Uint8Array): string {
  return createHash("sha256").update(buf).digest("hex");
}

function safeHexEqual(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  return timingSafeEqual(Buffer.from(a, "utf8"), Buffer.from(b, "utf8"));
}

function compareAscii(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function hasUnsafeChars(value: string): boolean {
  for (const ch of value) {
    const cp = ch.codePointAt(0) ?? 0;
    if (
      cp <= 0x1f ||
      cp === 0x7f ||
      (cp >= 0x80 && cp <= 0x9f) ||
      (cp >= 0x202a && cp <= 0x202e) ||
      (cp >= 0x2066 && cp <= 0x2069)
    ) {
      return true;
    }
  }
  return false;
}

export function isSafeEncryptedBackupRelPath(relativePath: string): boolean {
  if (
    relativePath.length === 0 ||
    relativePath.length > 260 ||
    relativePath.startsWith("/") ||
    relativePath.endsWith("/") ||
    relativePath.includes("\\") ||
    relativePath.includes(":") ||
    relativePath.includes("..") ||
    hasUnsafeChars(relativePath)
  ) {
    return false;
  }
  const segments = relativePath.split("/");
  for (const seg of segments) {
    if (!seg || seg === "." || seg === ".." || seg === ".agent-flow" || seg === ".git") {
      return false;
    }
  }
  return true;
}

async function collectSourceFiles(
  rootDir: string,
  includeVault: boolean,
): Promise<Array<{ relativePath: string; bytes: Buffer; sha256: string }>> {
  const realRoot = await realpath(rootDir);
  const collected: Array<{ relativePath: string; bytes: Buffer; sha256: string }> = [];
  let totalPlaintext = 0;

  const walk = async (relPrefix: string, absDir: string): Promise<void> => {
    const entries = await readdir(absDir);
    entries.sort(compareAscii);
    for (const name of entries) {
      if (name === ".agent-flow" || name === ".git") continue;
      if (!includeVault && relPrefix === "" && name === "vault") continue;
      const rel = relPrefix ? `${relPrefix}/${name}` : name;
      if (!isSafeEncryptedBackupRelPath(rel)) {
        throw new Error(`Unsafe relative path in backup source: ${rel}`);
      }
      const abs = join(absDir, name);
      const st = await lstat(abs);
      if (st.isSymbolicLink()) {
        throw new Error(`Refusing to follow symbolic link during backup: ${rel}`);
      }
      if (st.isDirectory()) {
        await walk(rel, abs);
      } else if (st.isFile()) {
        if (collected.length >= MAX_ENCRYPTED_BACKUP_FILES) {
          throw new Error(`Backup source exceeds ${MAX_ENCRYPTED_BACKUP_FILES} files`);
        }
        const resolved = await realpath(abs);
        if (!resolved.startsWith(`${realRoot}${sep}`)) {
          throw new Error(`File escaped backup source root: ${rel}`);
        }
        const bytes = await readFile(abs);
        totalPlaintext += bytes.length;
        if (totalPlaintext > MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES) {
          throw new Error(`Backup plaintext exceeds ${MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES} bytes`);
        }
        collected.push({ relativePath: rel, bytes, sha256: sha256Hex(bytes) });
      }
    }
  };

  await walk("", realRoot);
  collected.sort((a, b) => compareAscii(a.relativePath, b.relativePath));
  return collected;
}

export interface CreateEncryptedBackupOptions {
  sourceDir: string;
  outputFilePath: string;
  passphrase: string;
  keychainKey?: Buffer;
  includeVault?: boolean;
  chunkSizeBytes?: number;
  now?: () => Date;
}

export interface CreateEncryptedBackupResult {
  header: EncryptedBackupHeader;
  manifest: InnerBackupManifest;
  bundleBytes: number;
}

export async function createEncryptedBackup(
  options: CreateEncryptedBackupOptions,
): Promise<CreateEncryptedBackupResult> {
  if (options.passphrase.length < 8) {
    throw new RangeError("Backup passphrase must be at least 8 characters");
  }
  if (options.keychainKey && options.keychainKey.length !== KEY_BYTES) {
    throw new RangeError("keychainKey must be exactly 32 bytes");
  }
  const chunkSize = options.chunkSizeBytes ?? DEFAULT_ENCRYPTED_CHUNK_BYTES;
  if (
    !Number.isSafeInteger(chunkSize) ||
    chunkSize < MIN_ENCRYPTED_CHUNK_BYTES ||
    chunkSize > MAX_ENCRYPTED_CHUNK_BYTES
  ) {
    throw new RangeError("Invalid chunkSizeBytes");
  }
  const includeVault = options.includeVault === true;
  const files = await collectSourceFiles(options.sourceDir, includeVault);
  const manifest: InnerBackupManifest = InnerBackupManifestSchema.parse({
    schema: 1,
    files: files.map((f) => ({
      relativePath: f.relativePath,
      sizeBytes: f.bytes.length,
      sha256: f.sha256,
    })),
  });
  const manifestBuf = Buffer.from(JSON.stringify(manifest), "utf8");
  const manifestSha256 = sha256Hex(manifestBuf);

  const manifestLenBuf = Buffer.alloc(4);
  manifestLenBuf.writeUInt32BE(manifestBuf.length, 0);
  const plaintextParts: Buffer[] = [manifestLenBuf, manifestBuf, ...files.map((f) => f.bytes)];
  const plaintext = Buffer.concat(plaintextParts);

  const bundleIdBuf = randomBytes(BUNDLE_ID_BYTES);
  const bundleIdHex = bundleIdBuf.toString("hex");
  const dek = randomBytes(KEY_BYTES);
  const salt = randomBytes(16);
  const passphraseKek = await deriveScryptKey(options.passphrase, salt, {
    N: SCRYPT_N,
    r: SCRYPT_R,
    p: SCRYPT_P,
  });

  const wrappedKeys: Array<z.infer<typeof WrappedKeySlotSchema>> = [
    wrapDataKey(passphraseKek, dek, "passphrase", bundleIdHex),
  ];
  if (options.keychainKey) {
    wrappedKeys.push(wrapDataKey(options.keychainKey, dek, "keychain", bundleIdHex));
  }

  const chunkCount = Math.max(1, Math.ceil(plaintext.length / chunkSize));
  const header: EncryptedBackupHeader = EncryptedBackupHeaderSchema.parse({
    schema: ENCRYPTED_BACKUP_SCHEMA_ID,
    bundleId: bundleIdHex,
    chunkSizeBytes: chunkSize,
    chunkCount,
    plaintextBytes: plaintext.length,
    manifestSha256,
    createdAt: (options.now ?? (() => new Date()))().toISOString(),
    vaultIncluded: includeVault,
    kdf: {
      algorithm: "scrypt",
      saltHex: salt.toString("hex"),
      N: SCRYPT_N,
      r: SCRYPT_R,
      p: SCRYPT_P,
    },
    wrappedKeys,
  });

  const headerBuf = Buffer.from(JSON.stringify(header), "utf8");
  const headerLenBuf = Buffer.alloc(4);
  headerLenBuf.writeUInt32BE(headerBuf.length, 0);

  const outDir = dirname(resolve(options.outputFilePath));
  await mkdir(outDir, { recursive: true, mode: 0o700 });
  const tmpPath = join(outDir, `.af-backup-${randomBytes(8).toString("hex")}.tmp`);
  const flags =
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | (fsConstants.O_NOFOLLOW ?? 0);
  const fh = await open(tmpPath, flags, 0o600);
  let totalWritten = 0;
  try {
    await fh.writeFile(MAGIC_HEADER);
    await fh.writeFile(headerLenBuf);
    await fh.writeFile(headerBuf);
    totalWritten += MAGIC_HEADER.length + headerLenBuf.length + headerBuf.length;

    for (let i = 0; i < chunkCount; i++) {
      const start = i * chunkSize;
      const end = Math.min(plaintext.length, start + chunkSize);
      const slice = plaintext.subarray(start, end);
      const isFinal = i === chunkCount - 1;
      const nonce = buildChunkNonce(bundleIdBuf, i);
      const aad = buildChunkAad(bundleIdBuf, i, isFinal);
      const cipher = createCipheriv("aes-256-gcm", dek, nonce);
      cipher.setAAD(aad);
      const ct = Buffer.concat([cipher.update(slice), cipher.final()]);
      const tag = cipher.getAuthTag();
      const frameHead = Buffer.alloc(9);
      frameHead.writeUInt32BE(i, 0);
      frameHead.writeUInt8(isFinal ? 1 : 0, 4);
      frameHead.writeUInt32BE(ct.length, 5);
      await fh.writeFile(frameHead);
      await fh.writeFile(tag);
      await fh.writeFile(ct);
      totalWritten += frameHead.length + tag.length + ct.length;
    }
    await fh.sync();
  } catch (error) {
    await fh.close().catch(() => undefined);
    await unlink(tmpPath).catch(() => undefined);
    throw error;
  }
  await fh.close();
  await chmod(tmpPath, 0o600).catch(() => undefined);
  await rename(tmpPath, options.outputFilePath);
  return { header, manifest, bundleBytes: totalWritten };
}

export interface RestoreSafetySnapshot {
  bots: Array<{ botId: string; policyEpoch: number }>;
  approvals: Array<{ approvalId: string; status: "pending" | "consumed" | "void" }>;
  tickets: Array<{ ticketId: string; status: "pending" | "consumed" | "void" }>;
  vaultUses: Array<{
    useId: string;
    status: "pending" | "claimed" | "committed" | "uncertain" | "failed";
  }>;
  routines: Array<{ routineId: string; status: "active" | "paused" }>;
}

export function applyPostRestoreSafetyState(
  snapshot: RestoreSafetySnapshot,
): RestoreSafetySnapshot {
  return {
    bots: snapshot.bots.map((bot) => ({
      ...bot,
      policyEpoch: bot.policyEpoch + 1,
    })),
    approvals: snapshot.approvals.map((approval) => ({
      ...approval,
      status: approval.status === "pending" ? "void" : approval.status,
    })),
    tickets: snapshot.tickets.map((ticket) => ({
      ...ticket,
      status: ticket.status === "pending" ? "void" : ticket.status,
    })),
    vaultUses: snapshot.vaultUses.map((use) => ({
      ...use,
      status: use.status === "pending" || use.status === "claimed" ? "uncertain" : use.status,
    })),
    routines: snapshot.routines.map((routine) => ({
      ...routine,
      status: "paused",
    })),
  };
}

export interface RestoreEncryptedBackupOptions {
  bundleFilePath: string;
  targetDir: string;
  passphrase?: string;
  keychainKey?: Buffer;
  postRestoreState?: RestoreSafetySnapshot;
}

export interface RestoreEncryptedBackupResult {
  header: EncryptedBackupHeader;
  manifest: InnerBackupManifest;
  restoredFileCount: number;
  postRestoreState?: RestoreSafetySnapshot;
}

export async function restoreEncryptedBackup(
  options: RestoreEncryptedBackupOptions,
): Promise<RestoreEncryptedBackupResult> {
  if (!options.passphrase && !options.keychainKey) {
    throw new Error("Either passphrase or keychainKey is required to restore backup");
  }
  const absTarget = resolve(options.targetDir);
  await mkdir(absTarget, { recursive: true, mode: 0o700 });
  const existingTargetEntries = await readdir(absTarget);
  if (existingTargetEntries.length > 0) {
    throw new Error("Refusing to restore into non-empty target directory");
  }
  const realTarget = await realpath(absTarget);

  const rawBundle = await readFile(options.bundleFilePath);
  if (
    rawBundle.length < MAGIC_HEADER.length + 4 ||
    !rawBundle.subarray(0, MAGIC_HEADER.length).equals(MAGIC_HEADER)
  ) {
    throw new Error("Invalid encrypted backup magic header");
  }
  let cursor = MAGIC_HEADER.length;
  const headerLen = rawBundle.readUInt32BE(cursor);
  cursor += 4;
  if (headerLen === 0 || headerLen > 64 * 1024 || cursor + headerLen > rawBundle.length) {
    throw new Error("Invalid encrypted backup header length");
  }
  let headerJson: unknown;
  try {
    headerJson = JSON.parse(rawBundle.subarray(cursor, cursor + headerLen).toString("utf8"));
  } catch {
    throw new Error("Encrypted backup header is not valid JSON");
  }
  cursor += headerLen;
  const parsedHeader = EncryptedBackupHeaderSchema.safeParse(headerJson);
  if (!parsedHeader.success) {
    throw new Error(`Invalid encrypted backup header: ${z.prettifyError(parsedHeader.error)}`);
  }
  const header = parsedHeader.data;
  const bundleIdBuf = Buffer.from(header.bundleId, "hex");

  let dek: Buffer | null = null;
  if (options.passphrase) {
    const slot = header.wrappedKeys.find((w) => w.slot === "passphrase");
    if (slot) {
      const salt = Buffer.from(header.kdf.saltHex, "hex");
      const kek = await deriveScryptKey(options.passphrase, salt, {
        N: header.kdf.N,
        r: header.kdf.r,
        p: header.kdf.p,
      });
      try {
        dek = unwrapDataKey(kek, slot, header.bundleId);
      } catch {
        throw new Error("Failed to unwrap backup key with passphrase");
      }
    }
  }
  if (!dek && options.keychainKey) {
    const slot = header.wrappedKeys.find((w) => w.slot === "keychain");
    if (slot) {
      try {
        dek = unwrapDataKey(options.keychainKey, slot, header.bundleId);
      } catch {
        throw new Error("Failed to unwrap backup key with keychain key");
      }
    }
  }
  if (!dek) {
    throw new Error("No matching wrapped key slot found for provided credentials");
  }

  const decryptedChunks: Buffer[] = [];
  let totalDecryptedBytes = 0;
  for (let expectedIndex = 0; expectedIndex < header.chunkCount; expectedIndex++) {
    if (cursor + 9 + GCM_TAG_BYTES > rawBundle.length) {
      throw new Error(`Truncated backup chunk at index ${expectedIndex}`);
    }
    const chunkIndex = rawBundle.readUInt32BE(cursor);
    const isFinalFlag = rawBundle.readUInt8(cursor + 4);
    const ctLen = rawBundle.readUInt32BE(cursor + 5);
    cursor += 9;
    const expectedFinal = expectedIndex === header.chunkCount - 1;
    if (chunkIndex !== expectedIndex) {
      throw new Error(`Chunk reorder detected: expected ${expectedIndex}, got ${chunkIndex}`);
    }
    if ((isFinalFlag === 1) !== expectedFinal) {
      throw new Error(`Chunk finality mismatch at index ${expectedIndex}`);
    }
    if (ctLen > header.chunkSizeBytes || cursor + GCM_TAG_BYTES + ctLen > rawBundle.length) {
      throw new Error(`Truncated or oversized ciphertext at chunk ${expectedIndex}`);
    }
    const tag = rawBundle.subarray(cursor, cursor + GCM_TAG_BYTES);
    cursor += GCM_TAG_BYTES;
    const ct = rawBundle.subarray(cursor, cursor + ctLen);
    cursor += ctLen;

    const nonce = buildChunkNonce(bundleIdBuf, expectedIndex);
    const aad = buildChunkAad(bundleIdBuf, expectedIndex, expectedFinal);
    const decipher = createDecipheriv("aes-256-gcm", dek, nonce);
    decipher.setAAD(aad);
    decipher.setAuthTag(tag);
    let plainChunk: Buffer;
    try {
      plainChunk = Buffer.concat([decipher.update(ct), decipher.final()]);
    } catch {
      throw new Error(`AES-256-GCM authentication failed at chunk ${expectedIndex}`);
    }
    totalDecryptedBytes += plainChunk.length;
    if (totalDecryptedBytes > header.plaintextBytes) {
      throw new Error("Decrypted plaintext exceeds header plaintextBytes");
    }
    decryptedChunks.push(plainChunk);
  }
  if (cursor !== rawBundle.length) {
    throw new Error("Trailing unauthenticated data after final backup chunk");
  }
  if (totalDecryptedBytes !== header.plaintextBytes) {
    throw new Error("Decrypted plaintext size does not match header plaintextBytes");
  }

  const plaintext = Buffer.concat(decryptedChunks);
  if (plaintext.length < 4) {
    throw new Error("Decrypted backup payload is missing manifest length");
  }
  const manifestLen = plaintext.readUInt32BE(0);
  if (4 + manifestLen > plaintext.length) {
    throw new Error("Decrypted backup payload has truncated manifest");
  }
  const manifestBuf = plaintext.subarray(4, 4 + manifestLen);
  if (!safeHexEqual(sha256Hex(manifestBuf), header.manifestSha256)) {
    throw new Error("Inner backup manifest SHA-256 does not match header");
  }
  let manifestJson: unknown;
  try {
    manifestJson = JSON.parse(manifestBuf.toString("utf8"));
  } catch {
    throw new Error("Inner backup manifest is not valid JSON");
  }
  const parsedManifest = InnerBackupManifestSchema.safeParse(manifestJson);
  if (!parsedManifest.success) {
    throw new Error(`Invalid inner backup manifest: ${z.prettifyError(parsedManifest.error)}`);
  }
  const manifest = parsedManifest.data;

  const stagedWrites: Array<{ relativePath: string; destPath: string; bytes: Buffer }> = [];
  const seenPaths = new Set<string>();
  let prevPath: string | null = null;
  let dataCursor = 4 + manifestLen;
  for (const entry of manifest.files) {
    if (!isSafeEncryptedBackupRelPath(entry.relativePath)) {
      throw new Error(`Unsafe path in backup manifest: ${entry.relativePath}`);
    }
    if (seenPaths.has(entry.relativePath)) {
      throw new Error(`Duplicate path in backup manifest: ${entry.relativePath}`);
    }
    seenPaths.add(entry.relativePath);
    if (prevPath !== null && compareAscii(prevPath, entry.relativePath) >= 0) {
      throw new Error("Backup manifest paths are not strictly sorted");
    }
    prevPath = entry.relativePath;
    if (dataCursor + entry.sizeBytes > plaintext.length) {
      throw new Error(`Truncated file data in backup for ${entry.relativePath}`);
    }
    const fileBytes = plaintext.subarray(dataCursor, dataCursor + entry.sizeBytes);
    dataCursor += entry.sizeBytes;
    if (!safeHexEqual(sha256Hex(fileBytes), entry.sha256)) {
      throw new Error(`File SHA-256 mismatch in backup for ${entry.relativePath}`);
    }
    const destPath = resolve(realTarget, entry.relativePath);
    if (!destPath.startsWith(`${realTarget}${sep}`)) {
      throw new Error(`Restore path escaped target root: ${entry.relativePath}`);
    }
    stagedWrites.push({ relativePath: entry.relativePath, destPath, bytes: fileBytes });
  }
  if (dataCursor !== plaintext.length) {
    throw new Error("Backup payload has unreferenced trailing bytes");
  }

  for (const item of stagedWrites) {
    await mkdir(dirname(item.destPath), { recursive: true, mode: 0o700 });
    const writeFlags =
      fsConstants.O_WRONLY |
      fsConstants.O_CREAT |
      fsConstants.O_EXCL |
      (fsConstants.O_NOFOLLOW ?? 0);
    const fh = await open(item.destPath, writeFlags, 0o600);
    try {
      await fh.writeFile(item.bytes);
      await fh.sync();
    } finally {
      await fh.close();
    }
  }

  return {
    header,
    manifest,
    restoredFileCount: stagedWrites.length,
    ...(options.postRestoreState
      ? { postRestoreState: applyPostRestoreSafetyState(options.postRestoreState) }
      : {}),
  };
}
