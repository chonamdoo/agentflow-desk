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
  type FileHandle,
  lstat,
  mkdir,
  open,
  readdir,
  realpath,
  rename,
  rmdir,
  unlink,
} from "node:fs/promises";
import { dirname, join, resolve, sep } from "node:path";
import { z } from "zod";

export const ENCRYPTED_BACKUP_SCHEMA_ID = "agentflow.encrypted-backup/1" as const;
export const BOT_RUNTIME_STATE_FILENAME = "bot-runtime-state.json" as const;
export const DEFAULT_ENCRYPTED_CHUNK_BYTES = 1024 * 1024;
export const MIN_ENCRYPTED_CHUNK_BYTES = 1024;
export const MAX_ENCRYPTED_CHUNK_BYTES = 16 * 1024 * 1024;
export const MAX_ENCRYPTED_BACKUP_FILES = 4096;
export const MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES = 128 * 1024 * 1024;

const MAGIC_HEADER = Buffer.from("AFBK01\n", "utf8");
const STREAM_READ_BYTES = 64 * 1024;
const SCRYPT_N = 32_768;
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
        N: z.literal(SCRYPT_N),
        r: z.literal(SCRYPT_R),
        p: z.literal(SCRYPT_P),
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

export const RestoreSafetySnapshotSchema = z
  .object({
    bots: z.array(
      z
        .object({
          botId: z.string().min(1),
          policyEpoch: z.number().int().nonnegative(),
        })
        .strict(),
    ),
    approvals: z.array(
      z
        .object({
          approvalId: z.string().min(1),
          status: z.enum(["pending", "consumed", "void"]),
        })
        .strict(),
    ),
    tickets: z.array(
      z
        .object({
          ticketId: z.string().min(1),
          status: z.enum(["pending", "consumed", "void"]),
        })
        .strict(),
    ),
    vaultUses: z.array(
      z
        .object({
          useId: z.string().min(1),
          status: z.enum(["pending", "claimed", "committed", "uncertain", "failed"]),
        })
        .strict(),
    ),
    routines: z.array(
      z
        .object({
          routineId: z.string().min(1),
          status: z.enum(["active", "paused"]),
        })
        .strict(),
    ),
  })
  .strict();

export type RestoreSafetySnapshot = z.infer<typeof RestoreSafetySnapshotSchema>;

function deriveScryptKey(passphrase: string, salt: Buffer): Promise<Buffer> {
  return new Promise((resolveKey, rejectKey) => {
    scrypt(
      passphrase,
      salt,
      KEY_BYTES,
      { N: SCRYPT_N, r: SCRYPT_R, p: SCRYPT_P, maxmem: 64 * 1024 * 1024 },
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

function buildChunkAad(
  bundleIdBuf: Buffer,
  chunkIndex: number,
  isFinal: boolean,
  headerSha256Buf: Buffer,
): Buffer {
  const aad = Buffer.alloc(13 + headerSha256Buf.length);
  bundleIdBuf.copy(aad, 0, 0, 8);
  aad.writeUInt32BE(chunkIndex, 8);
  aad.writeUInt8(isFinal ? 1 : 0, 12);
  headerSha256Buf.copy(aad, 13);
  return aad;
}

function sha256Buf(buf: Uint8Array): Buffer {
  return createHash("sha256").update(buf).digest();
}

function sha256Hex(buf: Uint8Array): string {
  return sha256Buf(buf).toString("hex");
}

function safeTextEqual(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  if (bufA.length !== bufB.length) return false;
  return timingSafeEqual(bufA, bufB);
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
    hasUnsafeChars(relativePath)
  ) {
    return false;
  }
  const segments = relativePath.split("/");
  for (const seg of segments) {
    const lower = seg.toLowerCase();
    if (!seg || seg === "." || seg === ".." || lower === ".agent-flow" || lower === ".git") {
      return false;
    }
  }
  return true;
}

function validateManifestPathsStrict(paths: readonly string[]): void {
  const exactSeen = new Set<string>();
  const foldedSeen = new Set<string>();
  const filePathSet = new Set<string>();
  let prev: string | null = null;
  for (const rel of paths) {
    if (!isSafeEncryptedBackupRelPath(rel)) {
      throw new Error(`Unsafe path in backup manifest: ${rel}`);
    }
    if (exactSeen.has(rel)) {
      throw new Error(`Duplicate path in backup manifest: ${rel}`);
    }
    exactSeen.add(rel);
    const folded = rel.normalize("NFC").toLowerCase();
    if (foldedSeen.has(folded)) {
      throw new Error(`Case or Unicode-normalization path collision in backup manifest: ${rel}`);
    }
    foldedSeen.add(folded);
    if (prev !== null && compareAscii(prev, rel) >= 0) {
      throw new Error("Backup manifest paths are not strictly sorted");
    }
    prev = rel;
    filePathSet.add(folded);
  }
  for (const rel of paths) {
    const parts = rel.normalize("NFC").toLowerCase().split("/");
    let prefix = "";
    for (let i = 0; i < parts.length - 1; i++) {
      prefix = prefix ? `${prefix}/${parts[i]}` : (parts[i] ?? "");
      if (filePathSet.has(prefix)) {
        throw new Error(`File/directory path conflict in backup manifest: ${rel}`);
      }
    }
  }
}

async function streamRegularFileNoFollow(
  absPath: string,
  onChunk: (slice: Buffer) => Promise<void> | void,
): Promise<void> {
  const flags = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0);
  const fh = await open(absPath, flags);
  try {
    const st = await fh.stat();
    if (!st.isFile()) {
      throw new Error(`Refusing to read non-regular file during backup: ${absPath}`);
    }
    const buf = Buffer.allocUnsafe(STREAM_READ_BYTES);
    while (true) {
      const { bytesRead } = await fh.read(buf, 0, buf.length, null);
      if (bytesRead <= 0) break;
      await onChunk(buf.subarray(0, bytesRead));
    }
  } finally {
    await fh.close();
  }
}

async function hashFileStreaming(absPath: string): Promise<{ sizeBytes: number; sha256: string }> {
  const hasher = createHash("sha256");
  let sizeBytes = 0;
  await streamRegularFileNoFollow(absPath, (slice) => {
    sizeBytes += slice.length;
    hasher.update(slice);
  });
  return { sizeBytes, sha256: hasher.digest("hex") };
}

interface IndexedSourceFile {
  relativePath: string;
  absPath: string;
  sizeBytes: number;
  sha256: string;
}

async function indexSourceFilesStreaming(
  rootDir: string,
  includeVault: boolean,
): Promise<IndexedSourceFile[]> {
  const realRoot = await realpath(rootDir);
  const collected: IndexedSourceFile[] = [];
  let totalPlaintext = 0;

  const walk = async (relPrefix: string, absDir: string): Promise<void> => {
    const entries = await readdir(absDir);
    entries.sort(compareAscii);
    for (const name of entries) {
      const lower = name.toLowerCase();
      if (lower === ".agent-flow" || lower === ".git") continue;
      if (!includeVault && relPrefix === "" && lower === "vault") continue;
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
        const { sizeBytes, sha256 } = await hashFileStreaming(abs);
        totalPlaintext += sizeBytes;
        if (totalPlaintext > MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES) {
          throw new Error(`Backup plaintext exceeds ${MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES} bytes`);
        }
        collected.push({ relativePath: rel, absPath: abs, sizeBytes, sha256 });
      }
    }
  };

  await walk("", realRoot);
  collected.sort((a, b) => compareAscii(a.relativePath, b.relativePath));
  validateManifestPathsStrict(collected.map((c) => c.relativePath));
  return collected;
}

async function readExact(fh: FileHandle, length: number, offset: number): Promise<Buffer> {
  const buf = Buffer.allocUnsafe(length);
  let filled = 0;
  while (filled < length) {
    const { bytesRead } = await fh.read(buf, filled, length - filled, offset + filled);
    if (bytesRead <= 0) {
      throw new Error("Unexpected EOF while reading encrypted backup");
    }
    filled += bytesRead;
  }
  return buf;
}

class StreamingChunkEncryptor {
  private readonly fh: FileHandle;
  private readonly dek: Buffer;
  private readonly bundleIdBuf: Buffer;
  private readonly headerSha256Buf: Buffer;
  private readonly chunkSize: number;
  private readonly totalChunks: number;
  private readonly pendingBuf: Buffer;
  private pendingLen = 0;
  private chunkIndex = 0;
  bytesWritten = 0;

  constructor(opts: {
    fh: FileHandle;
    dek: Buffer;
    bundleIdBuf: Buffer;
    headerSha256Buf: Buffer;
    chunkSize: number;
    totalChunks: number;
  }) {
    this.fh = opts.fh;
    this.dek = opts.dek;
    this.bundleIdBuf = opts.bundleIdBuf;
    this.headerSha256Buf = opts.headerSha256Buf;
    this.chunkSize = opts.chunkSize;
    this.totalChunks = opts.totalChunks;
    this.pendingBuf = Buffer.allocUnsafe(opts.chunkSize);
  }

  async feed(data: Buffer): Promise<void> {
    let offset = 0;
    while (offset < data.length) {
      if (this.chunkIndex >= this.totalChunks) {
        throw new Error("Streaming backup overflow: chunk count exceeded planned totalChunks");
      }
      const space = this.chunkSize - this.pendingLen;
      const take = Math.min(space, data.length - offset);
      if (take <= 0) {
        throw new Error("Streaming backup overflow: input exceeded planned plaintextBytes");
      }
      data.copy(this.pendingBuf, this.pendingLen, offset, offset + take);
      this.pendingLen += take;
      offset += take;
      if (this.pendingLen === this.chunkSize && this.chunkIndex < this.totalChunks - 1) {
        await this.flushChunk(false);
      }
    }
  }

  async finish(): Promise<void> {
    await this.flushChunk(true);
    if (this.chunkIndex !== this.totalChunks) {
      throw new Error("Encrypted chunk count mismatch during streaming backup");
    }
  }

  private async flushChunk(isFinal: boolean): Promise<void> {
    const slice = this.pendingBuf.subarray(0, this.pendingLen);
    const nonce = buildChunkNonce(this.bundleIdBuf, this.chunkIndex);
    const aad = buildChunkAad(this.bundleIdBuf, this.chunkIndex, isFinal, this.headerSha256Buf);
    const cipher = createCipheriv("aes-256-gcm", this.dek, nonce);
    cipher.setAAD(aad);
    const ct = Buffer.concat([cipher.update(slice), cipher.final()]);
    const tag = cipher.getAuthTag();
    const frameHead = Buffer.alloc(9);
    frameHead.writeUInt32BE(this.chunkIndex, 0);
    frameHead.writeUInt8(isFinal ? 1 : 0, 4);
    frameHead.writeUInt32BE(ct.length, 5);
    await this.fh.writeFile(frameHead);
    await this.fh.writeFile(tag);
    await this.fh.writeFile(ct);
    this.bytesWritten += frameHead.length + tag.length + ct.length;
    this.chunkIndex += 1;
    this.pendingLen = 0;
  }
}

class StreamingChunkDecryptReader {
  private readonly fh: FileHandle;
  private readonly dek: Buffer;
  private readonly header: EncryptedBackupHeader;
  private readonly bundleIdBuf: Buffer;
  private readonly headerSha256Buf: Buffer;
  private readonly fileSize: number;
  private fileCursor: number;
  private nextChunkIndex = 0;
  private totalDecrypted = 0;
  private currentChunk: Buffer = Buffer.alloc(0);
  private currentOffset = 0;

  constructor(opts: {
    fh: FileHandle;
    dek: Buffer;
    header: EncryptedBackupHeader;
    headerSha256Buf: Buffer;
    chunksStartOffset: number;
    fileSize: number;
  }) {
    this.fh = opts.fh;
    this.dek = opts.dek;
    this.header = opts.header;
    this.bundleIdBuf = Buffer.from(opts.header.bundleId, "hex");
    this.headerSha256Buf = opts.headerSha256Buf;
    this.fileCursor = opts.chunksStartOffset;
    this.fileSize = opts.fileSize;
  }

  private async loadNextChunk(): Promise<boolean> {
    if (this.nextChunkIndex >= this.header.chunkCount) {
      return false;
    }
    if (this.fileCursor + 9 + GCM_TAG_BYTES > this.fileSize) {
      throw new Error(`Truncated backup chunk at index ${this.nextChunkIndex}`);
    }
    const frameHead = await readExact(this.fh, 9, this.fileCursor);
    this.fileCursor += 9;
    const chunkIndex = frameHead.readUInt32BE(0);
    const isFinalFlag = frameHead.readUInt8(4);
    const ctLen = frameHead.readUInt32BE(5);
    const expectedFinal = this.nextChunkIndex === this.header.chunkCount - 1;
    if (chunkIndex !== this.nextChunkIndex) {
      throw new Error(`Chunk reorder detected: expected ${this.nextChunkIndex}, got ${chunkIndex}`);
    }
    if ((isFinalFlag === 1) !== expectedFinal) {
      throw new Error(`Chunk finality mismatch at index ${this.nextChunkIndex}`);
    }
    if (
      ctLen > this.header.chunkSizeBytes ||
      this.fileCursor + GCM_TAG_BYTES + ctLen > this.fileSize
    ) {
      throw new Error(`Truncated or oversized ciphertext at chunk ${this.nextChunkIndex}`);
    }
    const tag = await readExact(this.fh, GCM_TAG_BYTES, this.fileCursor);
    this.fileCursor += GCM_TAG_BYTES;
    const ct = ctLen > 0 ? await readExact(this.fh, ctLen, this.fileCursor) : Buffer.alloc(0);
    this.fileCursor += ctLen;

    const nonce = buildChunkNonce(this.bundleIdBuf, this.nextChunkIndex);
    const aad = buildChunkAad(
      this.bundleIdBuf,
      this.nextChunkIndex,
      expectedFinal,
      this.headerSha256Buf,
    );
    const decipher = createDecipheriv("aes-256-gcm", this.dek, nonce);
    decipher.setAAD(aad);
    decipher.setAuthTag(tag);
    let plainChunk: Buffer;
    try {
      plainChunk = Buffer.concat([decipher.update(ct), decipher.final()]);
    } catch {
      throw new Error(`AES-256-GCM authentication failed at chunk ${this.nextChunkIndex}`);
    }
    this.totalDecrypted += plainChunk.length;
    if (this.totalDecrypted > this.header.plaintextBytes) {
      throw new Error("Decrypted plaintext exceeds header plaintextBytes");
    }
    this.currentChunk = plainChunk;
    this.currentOffset = 0;
    this.nextChunkIndex += 1;
    return true;
  }

  async readExactBytes(length: number): Promise<Buffer> {
    const out = Buffer.allocUnsafe(length);
    let filled = 0;
    while (filled < length) {
      if (this.currentOffset >= this.currentChunk.length) {
        const hasMore = await this.loadNextChunk();
        if (!hasMore) {
          throw new Error("Truncated decrypted backup payload");
        }
      }
      const avail = this.currentChunk.length - this.currentOffset;
      const take = Math.min(avail, length - filled);
      this.currentChunk.copy(out, filled, this.currentOffset, this.currentOffset + take);
      this.currentOffset += take;
      filled += take;
    }
    return out;
  }

  async pipeExactBytes(
    length: number,
    onSlice: (slice: Buffer) => Promise<void> | void,
  ): Promise<void> {
    let remaining = length;
    while (remaining > 0) {
      if (this.currentOffset >= this.currentChunk.length) {
        const hasMore = await this.loadNextChunk();
        if (!hasMore) {
          throw new Error("Truncated decrypted backup file data");
        }
      }
      const avail = this.currentChunk.length - this.currentOffset;
      const take = Math.min(avail, remaining);
      const slice = this.currentChunk.subarray(this.currentOffset, this.currentOffset + take);
      this.currentOffset += take;
      remaining -= take;
      await onSlice(slice);
    }
  }

  async verifyEof(): Promise<void> {
    while (this.nextChunkIndex < this.header.chunkCount) {
      await this.loadNextChunk();
      if (this.currentOffset < this.currentChunk.length) {
        throw new Error("Backup payload has unreferenced trailing plaintext bytes");
      }
    }
    if (this.currentOffset < this.currentChunk.length) {
      throw new Error("Backup payload has unreferenced trailing plaintext bytes");
    }
    if (this.fileCursor !== this.fileSize) {
      throw new Error("Trailing unauthenticated data after final backup chunk");
    }
    if (this.totalDecrypted !== this.header.plaintextBytes) {
      throw new Error("Decrypted plaintext size does not match header plaintextBytes");
    }
  }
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
  const resolvedOut = resolve(options.outputFilePath);
  const existingOutStat = await lstat(resolvedOut).catch(() => null);
  if (existingOutStat) {
    if (existingOutStat.isSymbolicLink()) {
      throw new Error("Refusing to write backup through symbolic link");
    }
    throw new Error("Backup output file already exists");
  }

  const includeVault = options.includeVault === true;
  const files = await indexSourceFilesStreaming(options.sourceDir, includeVault);
  const manifest: InnerBackupManifest = InnerBackupManifestSchema.parse({
    schema: 1,
    files: files.map((f) => ({
      relativePath: f.relativePath,
      sizeBytes: f.sizeBytes,
      sha256: f.sha256,
    })),
  });
  const manifestBuf = Buffer.from(JSON.stringify(manifest), "utf8");
  const manifestSha256 = sha256Hex(manifestBuf);
  const plaintextBytes =
    4 + manifestBuf.length + files.reduce((sum, item) => sum + item.sizeBytes, 0);
  if (plaintextBytes > MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES) {
    throw new Error(`Backup plaintext exceeds ${MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES} bytes`);
  }

  const bundleIdBuf = randomBytes(BUNDLE_ID_BYTES);
  const bundleIdHex = bundleIdBuf.toString("hex");
  const dek = randomBytes(KEY_BYTES);
  const salt = randomBytes(16);
  const passphraseKek = await deriveScryptKey(options.passphrase, salt);

  const wrappedKeys: Array<z.infer<typeof WrappedKeySlotSchema>> = [
    wrapDataKey(passphraseKek, dek, "passphrase", bundleIdHex),
  ];
  if (options.keychainKey) {
    wrappedKeys.push(wrapDataKey(options.keychainKey, dek, "keychain", bundleIdHex));
  }

  const chunkCount = Math.max(1, Math.ceil(plaintextBytes / chunkSize));
  const header: EncryptedBackupHeader = EncryptedBackupHeaderSchema.parse({
    schema: ENCRYPTED_BACKUP_SCHEMA_ID,
    bundleId: bundleIdHex,
    chunkSizeBytes: chunkSize,
    chunkCount,
    plaintextBytes,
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
  const headerSha256Buf = sha256Buf(headerBuf);
  const headerLenBuf = Buffer.alloc(4);
  headerLenBuf.writeUInt32BE(headerBuf.length, 0);

  const outDir = dirname(resolvedOut);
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

    const encryptor = new StreamingChunkEncryptor({
      fh,
      dek,
      bundleIdBuf,
      headerSha256Buf,
      chunkSize,
      totalChunks: chunkCount,
    });
    const manifestLenBuf = Buffer.alloc(4);
    manifestLenBuf.writeUInt32BE(manifestBuf.length, 0);
    await encryptor.feed(manifestLenBuf);
    await encryptor.feed(manifestBuf);
    for (const file of files) {
      let streamedBytes = 0;
      const rehash = createHash("sha256");
      await streamRegularFileNoFollow(file.absPath, async (slice) => {
        streamedBytes += slice.length;
        if (streamedBytes > file.sizeBytes) {
          throw new Error(`Source file grew during streaming backup: ${file.relativePath}`);
        }
        rehash.update(slice);
        await encryptor.feed(slice);
      });
      if (streamedBytes !== file.sizeBytes || !safeTextEqual(rehash.digest("hex"), file.sha256)) {
        throw new Error(`Source file modified during streaming backup: ${file.relativePath}`);
      }
    }
    await encryptor.finish();
    totalWritten += encryptor.bytesWritten;
    await fh.sync();
  } catch (error) {
    await fh.close().catch(() => undefined);
    await unlink(tmpPath).catch(() => undefined);
    throw error;
  }
  await fh.close();
  await chmod(tmpPath, 0o600).catch(() => undefined);
  await rename(tmpPath, resolvedOut);
  return { header, manifest, bundleBytes: totalWritten };
}

export function applyPostRestoreSafetyState(
  snapshot: RestoreSafetySnapshot,
  livePolicyEpochs: Readonly<Record<string, number>> = {},
): RestoreSafetySnapshot {
  const parsed = RestoreSafetySnapshotSchema.parse(snapshot);
  return {
    bots: parsed.bots.map((bot) => {
      const liveEpoch = livePolicyEpochs[bot.botId] ?? 0;
      return {
        ...bot,
        policyEpoch: Math.max(bot.policyEpoch, liveEpoch) + 1,
      };
    }),
    approvals: parsed.approvals.map((approval) => ({
      ...approval,
      status: approval.status === "pending" ? "void" : approval.status,
    })),
    tickets: parsed.tickets.map((ticket) => ({
      ...ticket,
      status: ticket.status === "pending" ? "void" : ticket.status,
    })),
    vaultUses: parsed.vaultUses.map((use) => ({
      ...use,
      status: use.status === "pending" || use.status === "claimed" ? "uncertain" : use.status,
    })),
    routines: parsed.routines.map((routine) => ({
      ...routine,
      status: "paused",
    })),
  };
}

async function ensureNoSymlinkAncestors(
  rootReal: string,
  relDir: string,
  createdDirs: string[],
): Promise<void> {
  if (!relDir || relDir === ".") return;
  const parts = relDir.split("/");
  let current = rootReal;
  for (const part of parts) {
    current = join(current, part);
    const st = await lstat(current).catch(() => null);
    if (!st) {
      await mkdir(current, { mode: 0o700 });
      createdDirs.push(current);
    } else if (st.isSymbolicLink() || !st.isDirectory()) {
      throw new Error(`Refusing to restore through symlink or non-directory: ${relDir}`);
    }
  }
}

export interface RestoreEncryptedBackupOptions {
  bundleFilePath: string;
  targetDir: string;
  passphrase?: string;
  keychainKey?: Buffer;
  livePolicyEpochs?: Readonly<Record<string, number>>;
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
  const targetLstat = await lstat(absTarget);
  if (targetLstat.isSymbolicLink() || !targetLstat.isDirectory()) {
    throw new Error("Restore target must be a real directory");
  }
  const existingTargetEntries = await readdir(absTarget);
  if (existingTargetEntries.length > 0) {
    throw new Error("Refusing to restore into non-empty target directory");
  }
  const realTarget = await realpath(absTarget);

  const bundleFh = await open(options.bundleFilePath, "r");
  try {
    const bundleStat = await bundleFh.stat();
    if (bundleStat.size < MAGIC_HEADER.length + 4) {
      throw new Error("Invalid encrypted backup magic header");
    }
    const magic = await readExact(bundleFh, MAGIC_HEADER.length, 0);
    if (!magic.equals(MAGIC_HEADER)) {
      throw new Error("Invalid encrypted backup magic header");
    }
    const headerLenBuf = await readExact(bundleFh, 4, MAGIC_HEADER.length);
    const headerLen = headerLenBuf.readUInt32BE(0);
    const chunksStartOffset = MAGIC_HEADER.length + 4 + headerLen;
    if (headerLen === 0 || headerLen > 64 * 1024 || chunksStartOffset > bundleStat.size) {
      throw new Error("Invalid encrypted backup header length");
    }
    const headerBuf = await readExact(bundleFh, headerLen, MAGIC_HEADER.length + 4);
    const headerSha256Buf = sha256Buf(headerBuf);
    let headerJson: unknown;
    try {
      headerJson = JSON.parse(headerBuf.toString("utf8"));
    } catch {
      throw new Error("Encrypted backup header is not valid JSON");
    }
    const parsedHeader = EncryptedBackupHeaderSchema.safeParse(headerJson);
    if (!parsedHeader.success) {
      throw new Error(`Invalid encrypted backup header: ${z.prettifyError(parsedHeader.error)}`);
    }
    const header = parsedHeader.data;

    let dek: Buffer | null = null;
    let passphraseErr: unknown = null;
    if (options.passphrase) {
      const slot = header.wrappedKeys.find((w) => w.slot === "passphrase");
      if (slot) {
        const salt = Buffer.from(header.kdf.saltHex, "hex");
        const kek = await deriveScryptKey(options.passphrase, salt);
        try {
          dek = unwrapDataKey(kek, slot, header.bundleId);
        } catch (err) {
          passphraseErr = err;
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
      if (passphraseErr) {
        throw new Error("Failed to unwrap backup key with passphrase");
      }
      throw new Error("No matching wrapped key slot found for provided credentials");
    }

    const verifyReader = new StreamingChunkDecryptReader({
      fh: bundleFh,
      dek,
      header,
      headerSha256Buf,
      chunksStartOffset,
      fileSize: bundleStat.size,
    });
    const manifestLenBuf = await verifyReader.readExactBytes(4);
    const manifestLen = manifestLenBuf.readUInt32BE(0);
    if (manifestLen === 0 || manifestLen > 16 * 1024 * 1024) {
      throw new Error("Invalid inner backup manifest length");
    }
    const manifestBuf = await verifyReader.readExactBytes(manifestLen);
    if (!safeTextEqual(sha256Hex(manifestBuf), header.manifestSha256)) {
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
    validateManifestPathsStrict(manifest.files.map((f) => f.relativePath));

    let verifiedRuntimeState: RestoreSafetySnapshot | undefined;
    for (const entry of manifest.files) {
      const hasher = createHash("sha256");
      const stateParts: Buffer[] = [];
      const isStateFile = entry.relativePath === BOT_RUNTIME_STATE_FILENAME;
      if (isStateFile && entry.sizeBytes > 4 * 1024 * 1024) {
        throw new Error("Restored bot-runtime-state.json exceeds 4 MiB safety limit");
      }
      await verifyReader.pipeExactBytes(entry.sizeBytes, (slice) => {
        hasher.update(slice);
        if (isStateFile) stateParts.push(Buffer.from(slice));
      });
      if (!safeTextEqual(hasher.digest("hex"), entry.sha256)) {
        throw new Error(`File SHA-256 mismatch in backup for ${entry.relativePath}`);
      }
      if (isStateFile) {
        let stateJson: unknown;
        try {
          stateJson = JSON.parse(Buffer.concat(stateParts).toString("utf8"));
        } catch {
          throw new Error("Restored bot-runtime-state.json is not valid JSON");
        }
        verifiedRuntimeState = applyPostRestoreSafetyState(
          RestoreSafetySnapshotSchema.parse(stateJson),
          options.livePolicyEpochs,
        );
      }
    }
    await verifyReader.verifyEof();

    const writeReader = new StreamingChunkDecryptReader({
      fh: bundleFh,
      dek,
      header,
      headerSha256Buf,
      chunksStartOffset,
      fileSize: bundleStat.size,
    });
    await writeReader.readExactBytes(4 + manifestLen);

    const recheckTarget = await readdir(realTarget);
    if (recheckTarget.length > 0) {
      throw new Error("Refusing to restore into non-empty target directory");
    }

    const writtenEntries: string[] = [];
    const createdDirs: string[] = [];
    try {
      for (const entry of manifest.files) {
        const relDir = dirname(entry.relativePath);
        await ensureNoSymlinkAncestors(realTarget, relDir, createdDirs);
        const destPath = resolve(realTarget, entry.relativePath);
        if (!destPath.startsWith(`${realTarget}${sep}`)) {
          throw new Error(`Restore path escaped target root: ${entry.relativePath}`);
        }
        const writeFlags =
          fsConstants.O_WRONLY |
          fsConstants.O_CREAT |
          fsConstants.O_EXCL |
          (fsConstants.O_NOFOLLOW ?? 0);
        const outFh = await open(destPath, writeFlags, 0o600);
        writtenEntries.push(destPath);
        try {
          if (entry.relativePath === BOT_RUNTIME_STATE_FILENAME && verifiedRuntimeState) {
            await writeReader.pipeExactBytes(entry.sizeBytes, () => undefined);
            await outFh.writeFile(
              Buffer.from(`${JSON.stringify(verifiedRuntimeState, null, 2)}\n`, "utf8"),
            );
          } else {
            await writeReader.pipeExactBytes(entry.sizeBytes, async (slice) => {
              await outFh.writeFile(slice);
            });
          }
          await outFh.sync();
        } finally {
          await outFh.close();
        }
      }
      await writeReader.verifyEof();
    } catch (writeError) {
      for (const written of writtenEntries.reverse()) {
        await unlink(written).catch(() => undefined);
      }
      for (const dirPath of createdDirs.reverse()) {
        await rmdir(dirPath).catch(() => undefined);
      }
      throw writeError;
    }

    const finalSafetyState =
      verifiedRuntimeState ??
      (options.postRestoreState
        ? applyPostRestoreSafetyState(options.postRestoreState, options.livePolicyEpochs)
        : undefined);

    return {
      header,
      manifest,
      restoredFileCount: manifest.files.length,
      ...(finalSafetyState ? { postRestoreState: finalSafetyState } : {}),
    };
  } finally {
    await bundleFh.close();
  }
}
