import {
  createCipheriv,
  createDecipheriv,
  createHash,
  randomBytes,
  scrypt,
  timingSafeEqual,
} from "node:crypto";
import { existsSync, constants as fsConstants } from "node:fs";
import {
  chmod,
  type FileHandle,
  lstat,
  mkdir,
  mkdtemp,
  open,
  readdir,
  realpath,
  rename,
  rm,
  unlink,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve, sep } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { z } from "zod";

export const ENCRYPTED_BACKUP_SCHEMA_ID = "agentflow.encrypted-backup/1" as const;
export const BOT_RUNTIME_STATE_FILENAME = "bot-runtime-state.json" as const;
export const DESK_SQLITE_FILENAME = "desk.db" as const;
export const CODEDEN_SQLITE_FILENAME = "codeden.db" as const;
export const SERVER_LOCK_FILENAME = "server.json" as const;
export const DESK_SERVER_LOCK_FILENAME = "desk.server.lock" as const;
export const MIN_BACKUP_PASSPHRASE_LENGTH = 12;
export const DEFAULT_ENCRYPTED_CHUNK_BYTES = 1024 * 1024;
export const MIN_ENCRYPTED_CHUNK_BYTES = 1024;
export const MAX_ENCRYPTED_CHUNK_BYTES = 16 * 1024 * 1024;
export const MAX_ENCRYPTED_BACKUP_FILES = 4096;
export const MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES = 128 * 1024 * 1024;

const MAGIC_HEADER = Buffer.from("AFBK01\n", "utf8");
const SQLITE_HEADER_MAGIC = Buffer.from("SQLite format 3\0", "utf8");
const STREAM_READ_BYTES = 64 * 1024;
const SCRYPT_N = 32_768;
const SCRYPT_R = 8;
const SCRYPT_P = 1;
const KEY_BYTES = 32;
const BUNDLE_ID_BYTES = 8;
const GCM_TAG_BYTES = 16;

const ROOT_SQLITE_FILENAMES = new Set<string>([DESK_SQLITE_FILENAME, CODEDEN_SQLITE_FILENAME]);

const ALLOWED_BACKUP_ROOT_FILES = new Set([
  DESK_SQLITE_FILENAME,
  CODEDEN_SQLITE_FILENAME,
  BOT_RUNTIME_STATE_FILENAME,
  "settings.json",
  "config.json",
]);

const ALLOWED_BACKUP_ROOT_DIRS = new Set([
  "bots",
  "studios",
  "recipes",
  "deliverables",
  "templates",
  "workspaces",
]);

const FORBIDDEN_BACKUP_SEGMENTS = new Set([
  ".agent-flow",
  ".git",
  "cookies",
  "cookies-journal",
  "login data",
  "login data for account",
  "web data",
  "local storage",
  "session storage",
  "session_storage",
  "indexeddb",
  "service worker",
  "code cache",
  "gpucache",
  "chromium",
  "browser-profile",
  "browser-profiles",
]);

const SQLITE_SIDECAR_RE = /\.(?:db|sqlite|sqlite3)-(?:wal|shm|journal)$/i;

function isForbiddenBackupSegment(seg: string): boolean {
  const lower = seg.toLowerCase();
  return FORBIDDEN_BACKUP_SEGMENTS.has(lower) || SQLITE_SIDECAR_RE.test(lower);
}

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

export function isAllowedBackupPath(relativePath: string, includeVault: boolean): boolean {
  if (!isSafeEncryptedBackupRelPath(relativePath)) return false;
  const segments = relativePath.split("/");
  for (const seg of segments) {
    if (isForbiddenBackupSegment(seg)) {
      return false;
    }
  }
  const first = (segments[0] ?? "").toLowerCase();
  if (segments.length === 1) {
    return ALLOWED_BACKUP_ROOT_FILES.has(first);
  }
  if (ALLOWED_BACKUP_ROOT_DIRS.has(first)) return true;
  if (includeVault && first === "vault") return true;
  return false;
}

function isAllowedBackupDirectoryPrefix(relativeDir: string, includeVault: boolean): boolean {
  if (!isSafeEncryptedBackupRelPath(relativeDir)) return false;
  const segments = relativeDir.split("/");
  for (const seg of segments) {
    if (isForbiddenBackupSegment(seg)) {
      return false;
    }
  }
  const first = (segments[0] ?? "").toLowerCase();
  if (ALLOWED_BACKUP_ROOT_DIRS.has(first)) return true;
  if (includeVault && first === "vault") return true;
  return false;
}

function validateManifestPathsStrict(paths: readonly string[], includeVault: boolean): void {
  const exactSeen = new Set<string>();
  const foldedSeen = new Set<string>();
  const filePathSet = new Set<string>();
  let prev: string | null = null;
  for (const rel of paths) {
    if (!isSafeEncryptedBackupRelPath(rel)) {
      throw new Error(`Unsafe path in backup manifest: ${rel}`);
    }
    if (!isAllowedBackupPath(rel, includeVault)) {
      throw new Error(`Disallowed path in backup manifest: ${rel}`);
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
  const flags =
    fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0) | (fsConstants.O_NONBLOCK ?? 0);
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

async function isSqliteDatabaseFile(absPath: string): Promise<boolean> {
  const flags =
    fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW ?? 0) | (fsConstants.O_NONBLOCK ?? 0);
  const fh = await open(absPath, flags);
  try {
    const st = await fh.stat();
    if (!st.isFile() || st.size < SQLITE_HEADER_MAGIC.length) return false;
    const header = Buffer.alloc(SQLITE_HEADER_MAGIC.length);
    const { bytesRead } = await fh.read(header, 0, SQLITE_HEADER_MAGIC.length, 0);
    return bytesRead === SQLITE_HEADER_MAGIC.length && header.equals(SQLITE_HEADER_MAGIC);
  } finally {
    await fh.close();
  }
}

function createSqliteOnlineSnapshot(sourceDbPath: string, snapshotPath: string): void {
  const db = new DatabaseSync(sourceDbPath, { readOnly: true });
  try {
    db.exec("PRAGMA busy_timeout = 5000;");
    const escapedTarget = snapshotPath.replace(/'/g, "''");
    db.exec(`VACUUM INTO '${escapedTarget}';`);
  } finally {
    db.close();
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
  snapshotDir: string,
): Promise<{ files: IndexedSourceFile[]; excludedPaths: string[] }> {
  const realRoot = await realpath(rootDir);
  const collected: IndexedSourceFile[] = [];
  const excludedPaths: string[] = [];
  let totalPlaintext = 0;
  let snapCounter = 0;

  const walk = async (relPrefix: string, absDir: string): Promise<void> => {
    const entries = await readdir(absDir);
    entries.sort(compareAscii);
    for (const name of entries) {
      const rel = relPrefix ? `${relPrefix}/${name}` : name;
      const lower = name.toLowerCase();
      if (isForbiddenBackupSegment(name)) {
        excludedPaths.push(rel);
        continue;
      }
      if (!includeVault && relPrefix === "" && lower === "vault") {
        excludedPaths.push(rel);
        continue;
      }
      if (!isSafeEncryptedBackupRelPath(rel)) {
        throw new Error(`Unsafe relative path in backup source: ${rel}`);
      }
      const abs = join(absDir, name);
      const st = await lstat(abs);
      if (st.isSymbolicLink()) {
        if (
          isAllowedBackupPath(rel, includeVault) ||
          isAllowedBackupDirectoryPrefix(rel, includeVault)
        ) {
          throw new Error(`Refusing to follow symbolic link during backup: ${rel}`);
        }
        excludedPaths.push(rel);
        continue;
      }
      if (st.isDirectory()) {
        if (!isAllowedBackupDirectoryPrefix(rel, includeVault)) {
          excludedPaths.push(rel);
          continue;
        }
        await walk(rel, abs);
      } else if (st.isFile()) {
        if (!isAllowedBackupPath(rel, includeVault)) {
          excludedPaths.push(rel);
          continue;
        }
        if (collected.length >= MAX_ENCRYPTED_BACKUP_FILES) {
          throw new Error(`Backup source exceeds ${MAX_ENCRYPTED_BACKUP_FILES} files`);
        }
        const resolved = await realpath(abs);
        if (!resolved.startsWith(`${realRoot}${sep}`)) {
          throw new Error(`File escaped backup source root: ${rel}`);
        }
        let readPath = abs;
        const isRootSqliteDb = ROOT_SQLITE_FILENAMES.has(rel.toLowerCase());
        const hasSqliteMagic = await isSqliteDatabaseFile(abs);
        if (isRootSqliteDb && !hasSqliteMagic) {
          throw new Error(`Backup source ${rel} is not a valid SQLite database`);
        }
        if (hasSqliteMagic) {
          snapCounter += 1;
          const snapPath = join(snapshotDir, `snap-${snapCounter}.sqlite`);
          createSqliteOnlineSnapshot(abs, snapPath);
          readPath = snapPath;
        }
        const { sizeBytes, sha256 } = await hashFileStreaming(readPath);
        totalPlaintext += sizeBytes;
        if (totalPlaintext > MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES) {
          throw new Error(`Backup plaintext exceeds ${MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES} bytes`);
        }
        collected.push({ relativePath: rel, absPath: readPath, sizeBytes, sha256 });
      }
    }
  };

  await walk("", realRoot);
  collected.sort((a, b) => compareAscii(a.relativePath, b.relativePath));
  excludedPaths.sort(compareAscii);
  validateManifestPathsStrict(
    collected.map((c) => c.relativePath),
    includeVault,
  );
  return { files: collected, excludedPaths };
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
    if (this.currentOffset < this.currentChunk.length) {
      throw new Error("Backup payload has unreferenced trailing plaintext bytes");
    }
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
  excludedPaths: readonly string[];
}

export async function createEncryptedBackup(
  options: CreateEncryptedBackupOptions,
): Promise<CreateEncryptedBackupResult> {
  if ([...options.passphrase].length < MIN_BACKUP_PASSPHRASE_LENGTH) {
    throw new RangeError(
      `Backup passphrase must be at least ${MIN_BACKUP_PASSPHRASE_LENGTH} characters (Unicode code points)`,
    );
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

  const outDir = dirname(resolvedOut);
  await mkdir(outDir, { recursive: true, mode: 0o700 });
  const snapshotDir = await mkdtemp(join(tmpdir(), "af-backup-snap-"));
  await chmod(snapshotDir, 0o700).catch(() => undefined);

  try {
    const includeVault = options.includeVault === true;
    const { files, excludedPaths } = await indexSourceFilesStreaming(
      options.sourceDir,
      includeVault,
      snapshotDir,
    );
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

    const tmpPath = join(outDir, `.af-backup-${randomBytes(8).toString("hex")}.tmp`);
    const flags =
      fsConstants.O_WRONLY |
      fsConstants.O_CREAT |
      fsConstants.O_EXCL |
      (fsConstants.O_NOFOLLOW ?? 0);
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
    return { header, manifest, bundleBytes: totalWritten, excludedPaths };
  } finally {
    await rm(snapshotDir, { recursive: true, force: true }).catch(() => undefined);
  }
}

function normalizeLivePolicyEpochs(
  raw: Readonly<Record<string, number>> | undefined,
): Map<string, number> {
  const map = new Map<string, number>();
  if (!raw) return map;
  for (const [botId, value] of Object.entries(raw)) {
    if (!Object.hasOwn(raw, botId)) continue;
    if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
      throw new RangeError(`Invalid livePolicyEpochs value for ${botId}`);
    }
    map.set(botId, value);
  }
  return map;
}

export function applyPostRestoreSafetyState(
  snapshot: RestoreSafetySnapshot,
  livePolicyEpochs: Readonly<Record<string, number>> = {},
): RestoreSafetySnapshot {
  const parsed = RestoreSafetySnapshotSchema.parse(snapshot);
  const liveMap = normalizeLivePolicyEpochs(livePolicyEpochs);
  return {
    bots: parsed.bots.map((bot) => {
      const liveEpoch = liveMap.get(bot.botId) ?? 0;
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

export interface SqliteRestoreSanitizationReport {
  sanitizedDeskDb: boolean;
  bumpedBotEpochs: Record<string, number>;
  bumpedRoomEpochs: Record<string, number>;
  voidedApprovals: number;
  voidedTickets: number;
  uncertainVaultUses: number;
  pausedRoutines: number;
  estoppedRuns: number;
  uncertainRunSteps: number;
  cancelledDelegations: number;
  estoppedRooms: number;
  haltedRoomChains: number;
  saturatedGuardLedgers: number;
}

function listSqliteTables(db: DatabaseSync): Set<string> {
  const rows = db.prepare("SELECT name FROM sqlite_master WHERE type = 'table'").all() as Array<{
    name: string;
  }>;
  return new Set(rows.map((row) => row.name));
}

function listSqliteColumns(db: DatabaseSync, tableName: string): Set<string> {
  const rows = db.prepare(`PRAGMA table_info("${tableName}")`).all() as Array<{ name: string }>;
  return new Set(rows.map((row) => row.name));
}

function requireSqliteColumns(
  db: DatabaseSync,
  tableName: string,
  requiredCols: readonly string[],
): Set<string> {
  const cols = listSqliteColumns(db, tableName);
  for (const col of requiredCols) {
    if (!cols.has(col)) {
      throw new Error(
        `Post-restore sanitization failed closed: table ${tableName} missing required column ${col}`,
      );
    }
  }
  return cols;
}

function assertQuickCheckOk(db: DatabaseSync): void {
  const rows = db.prepare("PRAGMA quick_check").all() as Array<Record<string, unknown>>;
  if (rows.length !== 1 || Object.values(rows[0] ?? {})[0] !== "ok") {
    throw new Error("Restored desk.db failed SQLite PRAGMA quick_check");
  }
}

function restoreSaturationDayKeys(nowMs: number): readonly string[] {
  const dayMs = 86_400_000;
  return [
    new Date(nowMs - dayMs).toISOString().slice(0, 10),
    new Date(nowMs).toISOString().slice(0, 10),
    new Date(nowMs + dayMs).toISOString().slice(0, 10),
  ];
}

async function sanitizeAndVerifyRestoredDeskDb(
  stagedDeskDbPath: string,
  liveMap: ReadonlyMap<string, number>,
  liveEstopActive: boolean,
): Promise<SqliteRestoreSanitizationReport> {
  const isSqlite = await isSqliteDatabaseFile(stagedDeskDbPath);
  if (!isSqlite) {
    throw new Error("Restored desk.db is not a valid SQLite database");
  }

  const nowMs = Date.now();
  const saturationDays = restoreSaturationDayKeys(nowMs);
  const unifiedNextEpochs = new Map<string, number>();
  const expectedRoomEpochs = new Map<string, number>();
  const bumpedBotEpochs: Record<string, number> = {};
  const bumpedRoomEpochs: Record<string, number> = {};
  let voidedApprovals = 0;
  let voidedTickets = 0;
  let uncertainVaultUses = 0;
  let pausedRoutines = 0;
  let estoppedRuns = 0;
  let uncertainRunSteps = 0;
  let cancelledDelegations = 0;
  let estoppedRooms = 0;
  let haltedRoomChains = 0;
  let saturatedGuardLedgers = 0;

  const db = new DatabaseSync(stagedDeskDbPath);
  try {
    db.exec("PRAGMA foreign_keys = ON;");
    db.exec("PRAGMA busy_timeout = 5000;");
    db.exec("PRAGMA journal_mode = DELETE;");
    assertQuickCheckOk(db);

    const tables = listSqliteTables(db);
    db.exec("BEGIN IMMEDIATE");
    try {
      const botIdsInBots = new Set<string>();
      const botIdsInTicketEpochs = new Set<string>();
      const observedEpochs = new Map<string, number>();

      if (tables.has("bots")) {
        requireSqliteColumns(db, "bots", ["bot_id", "policy_epoch"]);
        const rows = db.prepare("SELECT bot_id, policy_epoch FROM bots").all() as Array<{
          bot_id: string;
          policy_epoch: number;
        }>;
        for (const row of rows) {
          const epoch = Number(row.policy_epoch);
          if (!Number.isSafeInteger(epoch) || epoch < 0) {
            throw new Error(`Invalid bots.policy_epoch for ${row.bot_id}`);
          }
          botIdsInBots.add(row.bot_id);
          observedEpochs.set(row.bot_id, Math.max(observedEpochs.get(row.bot_id) ?? 0, epoch));
        }
      }

      if (tables.has("action_ticket_bot_epochs")) {
        requireSqliteColumns(db, "action_ticket_bot_epochs", ["bot_id", "policy_epoch"]);
        const rows = db
          .prepare("SELECT bot_id, policy_epoch FROM action_ticket_bot_epochs")
          .all() as Array<{ bot_id: string; policy_epoch: number }>;
        for (const row of rows) {
          const epoch = Number(row.policy_epoch);
          if (!Number.isSafeInteger(epoch) || epoch < 0) {
            throw new Error(`Invalid action_ticket_bot_epochs.policy_epoch for ${row.bot_id}`);
          }
          botIdsInTicketEpochs.add(row.bot_id);
          observedEpochs.set(row.bot_id, Math.max(observedEpochs.get(row.bot_id) ?? 0, epoch));
        }
      }

      for (const [botId, maxBackupEpoch] of observedEpochs.entries()) {
        const liveEpoch = liveMap.get(botId) ?? 0;
        const nextEpoch = Math.max(maxBackupEpoch, liveEpoch) + 1;
        unifiedNextEpochs.set(botId, nextEpoch);
        bumpedBotEpochs[botId] = nextEpoch;
      }

      if (tables.has("bots") && botIdsInBots.size > 0) {
        const botCols = listSqliteColumns(db, "bots");
        const updateBot = botCols.has("updated_at")
          ? db.prepare("UPDATE bots SET policy_epoch = ?, updated_at = ? WHERE bot_id = ?")
          : db.prepare("UPDATE bots SET policy_epoch = ? WHERE bot_id = ?");
        for (const botId of botIdsInBots) {
          const nextEpoch = unifiedNextEpochs.get(botId);
          if (nextEpoch !== undefined) {
            if (botCols.has("updated_at")) updateBot.run(nextEpoch, nowMs, botId);
            else updateBot.run(nextEpoch, botId);
          }
        }
      }

      if (tables.has("action_ticket_bot_epochs") && botIdsInTicketEpochs.size > 0) {
        const updateEpoch = db.prepare(
          "UPDATE action_ticket_bot_epochs SET policy_epoch = ? WHERE bot_id = ?",
        );
        for (const botId of botIdsInTicketEpochs) {
          const nextEpoch = unifiedNextEpochs.get(botId);
          if (nextEpoch !== undefined) updateEpoch.run(nextEpoch, botId);
        }
      }

      if (tables.has("bot_guard_ledger")) {
        requireSqliteColumns(db, "bot_guard_ledger", ["bot_id", "guard", "day_key", "used"]);
        if (tables.has("bot_guards")) {
          requireSqliteColumns(db, "bot_guards", ["bot_id", "guard", "mode", "daily_cap"]);
          const res = db
            .prepare(
              `UPDATE bot_guard_ledger
               SET used = MAX(
                 used,
                 COALESCE(
                   (SELECT daily_cap FROM bot_guards
                    WHERE bot_guards.bot_id = bot_guard_ledger.bot_id
                      AND bot_guards.guard = bot_guard_ledger.guard
                      AND bot_guards.daily_cap IS NOT NULL),
                   2147483647
                 )
               )`,
            )
            .run();
          saturatedGuardLedgers += Number(res.changes);
          const guards = db
            .prepare(
              "SELECT bot_id, guard, daily_cap FROM bot_guards WHERE mode = 'daily_allowance' AND daily_cap IS NOT NULL",
            )
            .all() as Array<{ bot_id: string; guard: string; daily_cap: number }>;
          const upsertLedger = db.prepare(
            `INSERT INTO bot_guard_ledger (bot_id, guard, day_key, used)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(bot_id, guard, day_key) DO UPDATE SET used = MAX(used, excluded.used)`,
          );
          for (const g of guards) {
            for (const dayKey of saturationDays) {
              const up = upsertLedger.run(g.bot_id, g.guard, dayKey, g.daily_cap);
              saturatedGuardLedgers += Number(up.changes);
            }
          }
        } else {
          const res = db.prepare("UPDATE bot_guard_ledger SET used = MAX(used, 2147483647)").run();
          saturatedGuardLedgers += Number(res.changes);
        }
      }

      if (tables.has("bot_approvals")) {
        requireSqliteColumns(db, "bot_approvals", ["status"]);
        const res = db
          .prepare(
            "UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
          )
          .run();
        voidedApprovals += Number(res.changes);
      }

      if (tables.has("p4_room_approvals")) {
        requireSqliteColumns(db, "p4_room_approvals", ["status"]);
        const res = db
          .prepare("UPDATE p4_room_approvals SET status = 'void' WHERE status = 'approved'")
          .run();
        voidedApprovals += Number(res.changes);
      }

      if (tables.has("af_delegation_approvals")) {
        requireSqliteColumns(db, "af_delegation_approvals", ["consumed_at"]);
        const res = db
          .prepare("DELETE FROM af_delegation_approvals WHERE consumed_at IS NULL")
          .run();
        voidedApprovals += Number(res.changes);
      }

      if (tables.has("af_delegations")) {
        requireSqliteColumns(db, "af_delegations", ["status"]);
        const res = db
          .prepare(
            `UPDATE af_delegations
             SET status = 'CANCELLED'
             WHERE status NOT IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')`,
          )
          .run();
        cancelledDelegations += Number(res.changes);
      }

      if (tables.has("p4_rooms")) {
        requireSqliteColumns(db, "p4_rooms", [
          "room_id",
          "state",
          "policy_epoch",
          "turn_owner",
          "turn_deadline",
          "active_chain_id",
          "active_turn_body",
          "active_turn_envelope_xml",
          "pending_bot_id",
          "pending_from_bot_id",
          "pending_delivery_body",
          "pending_delivery_envelope_xml",
          "pending_pipeline_targets_json",
          "pending_pipeline_index",
          "ingress_queue_json",
        ]);
        const roomRows = db.prepare("SELECT room_id, policy_epoch FROM p4_rooms").all() as Array<{
          room_id: string;
          policy_epoch: number;
        }>;
        const updateRoom = db.prepare(
          `UPDATE p4_rooms
           SET state = 'ESTOPPED',
               policy_epoch = ?,
               turn_owner = NULL,
               turn_deadline = NULL,
               active_chain_id = NULL,
               active_turn_body = NULL,
               active_turn_envelope_xml = NULL,
               pending_bot_id = NULL,
               pending_from_bot_id = NULL,
               pending_delivery_body = NULL,
               pending_delivery_envelope_xml = NULL,
               pending_pipeline_targets_json = '[]',
               pending_pipeline_index = 0,
               ingress_queue_json = '[]'
           WHERE room_id = ?`,
        );
        for (const room of roomRows) {
          const epoch = Number(room.policy_epoch);
          if (!Number.isSafeInteger(epoch) || epoch < 1) {
            throw new Error(`Invalid p4_rooms.policy_epoch for ${room.room_id}`);
          }
          const nextEpoch = epoch + 1;
          expectedRoomEpochs.set(room.room_id, nextEpoch);
          bumpedRoomEpochs[room.room_id] = nextEpoch;
          const res = updateRoom.run(nextEpoch, room.room_id);
          estoppedRooms += Number(res.changes);
        }
      }

      if (tables.has("p4_room_chains")) {
        requireSqliteColumns(db, "p4_room_chains", ["status"]);
        const res = db
          .prepare("UPDATE p4_room_chains SET status = 'halted' WHERE status = 'open'")
          .run();
        haltedRoomChains += Number(res.changes);
      }

      if (tables.has("action_ticket_approvals")) {
        requireSqliteColumns(db, "action_ticket_approvals", ["status"]);
        const res = db
          .prepare("UPDATE action_ticket_approvals SET status = 'void' WHERE status = 'pending'")
          .run();
        voidedApprovals += Number(res.changes);
      }

      if (tables.has("action_tickets")) {
        requireSqliteColumns(db, "action_tickets", ["status"]);
        const res = db
          .prepare("UPDATE action_tickets SET status = 'void' WHERE status = 'pending'")
          .run();
        voidedTickets += Number(res.changes);
      }

      if (tables.has("bot_runs")) {
        requireSqliteColumns(db, "bot_runs", ["state"]);
        const res = db
          .prepare(
            `UPDATE bot_runs
             SET state = 'ESTOPPED'
             WHERE state NOT IN ('DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')`,
          )
          .run();
        estoppedRuns += Number(res.changes);
      }

      if (tables.has("bot_run_steps")) {
        requireSqliteColumns(db, "bot_run_steps", ["state"]);
        const res = db
          .prepare("UPDATE bot_run_steps SET state = 'uncertain' WHERE state = 'executing'")
          .run();
        uncertainRunSteps += Number(res.changes);
      }

      for (const useTable of ["vault_uses", "credential_uses"] as const) {
        if (tables.has(useTable)) {
          requireSqliteColumns(db, useTable, ["status"]);
          const res = db
            .prepare(
              `UPDATE "${useTable}" SET status = 'uncertain' WHERE status IN ('pending', 'claimed')`,
            )
            .run();
          uncertainVaultUses += Number(res.changes);
        }
      }

      if (tables.has("trigger_routine_state")) {
        requireSqliteColumns(db, "trigger_routine_state", ["state"]);
        const res = db
          .prepare("UPDATE trigger_routine_state SET state = 'paused' WHERE state != 'paused'")
          .run();
        pausedRoutines += Number(res.changes);
      }

      for (const routineTable of ["bot_routines", "routines", "automations"] as const) {
        if (!tables.has(routineTable)) continue;
        const cols = listSqliteColumns(db, routineTable);
        if (!cols.has("status") && !cols.has("enabled") && !cols.has("state")) {
          throw new Error(
            `Post-restore sanitization failed closed: table ${routineTable} lacks status/enabled/state column`,
          );
        }
        if (cols.has("status")) {
          const res = db
            .prepare(`UPDATE "${routineTable}" SET status = 'paused' WHERE status != 'paused'`)
            .run();
          pausedRoutines += Number(res.changes);
        }
        if (cols.has("state")) {
          const res = db
            .prepare(`UPDATE "${routineTable}" SET state = 'paused' WHERE state != 'paused'`)
            .run();
          pausedRoutines += Number(res.changes);
        }
        if (cols.has("enabled")) {
          const res = db
            .prepare(`UPDATE "${routineTable}" SET enabled = 0 WHERE enabled != 0`)
            .run();
          pausedRoutines += Number(res.changes);
        }
      }

      if (tables.has("workflow_handoffs")) {
        db.prepare(
          "UPDATE workflow_handoffs SET state = 'expired', updated_at = ? WHERE state IN ('queued', 'dispatched')",
        ).run(nowMs);
      }
      if (tables.has("workflow_runs")) {
        db.prepare(
          "UPDATE workflow_runs SET status = 'NEEDS_YOU', updated_at = ? WHERE status IN ('PENDING', 'RUNNING', 'WAITING_HANDOFF')",
        ).run(nowMs);
      }
      if (tables.has("bot_pages")) {
        db.prepare(
          "UPDATE bot_pages SET visibility = 'private', approved_version = NULL, share_approval_id = NULL, share_approval_digest = NULL, updated_at = ? WHERE visibility != 'private'",
        ).run(nowMs);
      }
      if (tables.has("bot_worktrees")) {
        db.prepare(
          "UPDATE bot_worktrees SET status = 'RESTORE_QUARANTINE', updated_at = ? WHERE status IN ('PREPARING', 'ACTIVE', 'RELEASING')",
        ).run(nowMs);
      }
      if (tables.has("bot_external_effects")) {
        db.prepare(
          "UPDATE bot_external_effects SET state = 'released', pending_cost_micros = 0, confirmed_cost_micros = 0, updated_at = ? WHERE state = 'reserved'",
        ).run(nowMs);
        db.prepare(
          "UPDATE bot_external_effects SET state = 'uncertain', updated_at = ? WHERE state = 'submitted'",
        ).run(nowMs);
      }
      if (tables.has("bot_occurrences")) {
        db.prepare(
          "UPDATE bot_occurrences SET state = 'failed', updated_at = ? WHERE state IN ('pending', 'claimed')",
        ).run(nowMs);
      }
      if (tables.has("bot_outbox_deliveries")) {
        db.prepare(
          "UPDATE bot_outbox_deliveries SET consumer_lease_owner = NULL, lease_until = NULL, state = 'failed', updated_at = ? WHERE state IN ('pending', 'claimed')",
        ).run(nowMs);
      }
      if (tables.has("bot_watch_cursors")) {
        const cursorCols = listSqliteColumns(db, "bot_watch_cursors");
        if (cursorCols.has("watch_disabled")) {
          db.prepare("UPDATE bot_watch_cursors SET watch_disabled = 1, updated_at = ?").run(nowMs);
        }
      }
      if (tables.has("p45_install_intents")) {
        db.prepare(
          "UPDATE p45_install_intents SET state = 'rejected', updated_at = ? WHERE state = 'previewed'",
        ).run(nowMs);
      }
      if (tables.has("bot_worktree_followups")) {
        db.prepare(
          "UPDATE bot_worktree_followups SET status = 'cancelled' WHERE status IN ('queued', 'dispatching')",
        ).run();
      }
      if (tables.has("bot_skill_script_approvals")) {
        db.prepare("DELETE FROM bot_skill_script_approvals").run();
      }
      if (tables.has("owner_install_approvals")) {
        const res = db
          .prepare(
            "UPDATE owner_install_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
          )
          .run();
        voidedApprovals += Number(res.changes);
      }

      if (tables.has("desk_flags")) {
        const flagCols = requireSqliteColumns(db, "desk_flags", ["key", "value"]);
        const upsertFlag = flagCols.has("updated_at")
          ? db.prepare(
              `INSERT INTO desk_flags (key, value, updated_at)
               VALUES (?, ?, ?)
               ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
            )
          : db.prepare(
              `INSERT INTO desk_flags (key, value)
               VALUES (?, ?)
               ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
            );
        if (flagCols.has("updated_at")) {
          upsertFlag.run("post_restore_sanitized", "1", nowMs);
          if (liveEstopActive) upsertFlag.run("estop", "1", nowMs);
        } else {
          upsertFlag.run("post_restore_sanitized", "1");
          if (liveEstopActive) upsertFlag.run("estop", "1");
        }
      }

      db.exec("COMMIT");
      db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
    } catch (txErr) {
      try {
        db.exec("ROLLBACK");
      } catch {
        undefined;
      }
      throw txErr;
    }
  } finally {
    db.close();
  }

  await unlink(`${stagedDeskDbPath}-wal`).catch(() => undefined);
  await unlink(`${stagedDeskDbPath}-shm`).catch(() => undefined);
  await unlink(`${stagedDeskDbPath}-journal`).catch(() => undefined);

  const verifyDb = new DatabaseSync(stagedDeskDbPath, { readOnly: true });
  try {
    verifyDb.exec("PRAGMA busy_timeout = 5000;");
    assertQuickCheckOk(verifyDb);
    const tables = listSqliteTables(verifyDb);

    if (tables.has("bots") && unifiedNextEpochs.size > 0) {
      const rows = verifyDb.prepare("SELECT bot_id, policy_epoch FROM bots").all() as Array<{
        bot_id: string;
        policy_epoch: number;
      }>;
      for (const row of rows) {
        const expected = unifiedNextEpochs.get(row.bot_id);
        if (expected !== undefined && Number(row.policy_epoch) !== expected) {
          throw new Error(
            `Post-restore verification failed: bots.policy_epoch mismatch for ${row.bot_id}`,
          );
        }
      }
    }

    if (tables.has("action_ticket_bot_epochs") && unifiedNextEpochs.size > 0) {
      const rows = verifyDb
        .prepare("SELECT bot_id, policy_epoch FROM action_ticket_bot_epochs")
        .all() as Array<{ bot_id: string; policy_epoch: number }>;
      for (const row of rows) {
        const expected = unifiedNextEpochs.get(row.bot_id);
        if (expected !== undefined && Number(row.policy_epoch) !== expected) {
          throw new Error(
            `Post-restore verification failed: action_ticket_bot_epochs mismatch for ${row.bot_id}`,
          );
        }
      }
    }

    if (tables.has("bot_guard_ledger") && tables.has("bot_guards")) {
      const guards = verifyDb
        .prepare(
          "SELECT bot_id, guard, daily_cap FROM bot_guards WHERE mode = 'daily_allowance' AND daily_cap IS NOT NULL",
        )
        .all() as Array<{ bot_id: string; guard: string; daily_cap: number }>;
      const checkLedger = verifyDb.prepare(
        "SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = ? AND day_key = ?",
      );
      for (const g of guards) {
        for (const dayKey of saturationDays) {
          const row = checkLedger.get(g.bot_id, g.guard, dayKey) as { used: number } | undefined;
          if (!row || Number(row.used) < Number(g.daily_cap)) {
            throw new Error(
              `Post-restore verification failed: bot_guard_ledger not saturated for ${g.bot_id}/${g.guard}/${dayKey}`,
            );
          }
        }
      }
    }

    if (tables.has("bot_approvals")) {
      const openCount = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM bot_approvals WHERE status IN ('pending', 'approved')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (openCount !== 0) {
        throw new Error("Post-restore verification failed: open bot_approvals remain");
      }
    }

    if (tables.has("p4_room_approvals")) {
      const openCount = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM p4_room_approvals WHERE status = 'approved'")
          .get() as { cnt: number }
      ).cnt;
      if (openCount !== 0) {
        throw new Error("Post-restore verification failed: open p4_room_approvals remain");
      }
    }

    if (tables.has("af_delegation_approvals")) {
      const openCount = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM af_delegation_approvals WHERE consumed_at IS NULL")
          .get() as { cnt: number }
      ).cnt;
      if (openCount !== 0) {
        throw new Error(
          "Post-restore verification failed: unconsumed af_delegation_approvals remain",
        );
      }
    }

    if (tables.has("af_delegations")) {
      const activeCount = (
        verifyDb
          .prepare(
            `SELECT COUNT(*) AS cnt FROM af_delegations
             WHERE status NOT IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')`,
          )
          .get() as { cnt: number }
      ).cnt;
      if (activeCount !== 0) {
        throw new Error("Post-restore verification failed: non-terminal af_delegations remain");
      }
    }

    if (tables.has("p4_rooms")) {
      const activeCount = (
        verifyDb
          .prepare(
            `SELECT COUNT(*) AS cnt FROM p4_rooms
             WHERE state != 'ESTOPPED'
                OR pending_bot_id IS NOT NULL
                OR active_chain_id IS NOT NULL`,
          )
          .get() as { cnt: number }
      ).cnt;
      if (activeCount !== 0) {
        throw new Error("Post-restore verification failed: active or pending p4_rooms remain");
      }
      const roomRows = verifyDb
        .prepare("SELECT room_id, policy_epoch FROM p4_rooms")
        .all() as Array<{ room_id: string; policy_epoch: number }>;
      for (const room of roomRows) {
        const expected = expectedRoomEpochs.get(room.room_id);
        if (expected !== undefined && Number(room.policy_epoch) !== expected) {
          throw new Error(
            `Post-restore verification failed: p4_rooms.policy_epoch mismatch for ${room.room_id}`,
          );
        }
      }
    }

    if (tables.has("p4_room_chains")) {
      const openCount = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM p4_room_chains WHERE status = 'open'")
          .get() as { cnt: number }
      ).cnt;
      if (openCount !== 0) {
        throw new Error("Post-restore verification failed: open p4_room_chains remain");
      }
    }

    if (tables.has("action_ticket_approvals")) {
      const openCount = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM action_ticket_approvals WHERE status = 'pending'")
          .get() as { cnt: number }
      ).cnt;
      if (openCount !== 0) {
        throw new Error("Post-restore verification failed: open action_ticket_approvals remain");
      }
    }

    if (tables.has("action_tickets")) {
      const openCount = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM action_tickets WHERE status = 'pending'")
          .get() as { cnt: number }
      ).cnt;
      if (openCount !== 0) {
        throw new Error("Post-restore verification failed: open action_tickets remain");
      }
    }

    if (tables.has("bot_runs")) {
      const activeCount = (
        verifyDb
          .prepare(
            `SELECT COUNT(*) AS cnt FROM bot_runs
             WHERE state NOT IN ('DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')`,
          )
          .get() as { cnt: number }
      ).cnt;
      if (activeCount !== 0) {
        throw new Error("Post-restore verification failed: non-terminal bot_runs remain");
      }
    }

    if (tables.has("bot_run_steps")) {
      const execCount = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM bot_run_steps WHERE state = 'executing'")
          .get() as { cnt: number }
      ).cnt;
      if (execCount !== 0) {
        throw new Error("Post-restore verification failed: executing bot_run_steps remain");
      }
    }

    for (const useTable of ["vault_uses", "credential_uses"] as const) {
      if (tables.has(useTable)) {
        const openCount = (
          verifyDb
            .prepare(
              `SELECT COUNT(*) AS cnt FROM "${useTable}" WHERE status IN ('pending', 'claimed')`,
            )
            .get() as { cnt: number }
        ).cnt;
        if (openCount !== 0) {
          throw new Error(`Post-restore verification failed: in-flight ${useTable} remain`);
        }
      }
    }

    if (tables.has("trigger_routine_state")) {
      const activeCount = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM trigger_routine_state WHERE state != 'paused'")
          .get() as { cnt: number }
      ).cnt;
      if (activeCount !== 0) {
        throw new Error("Post-restore verification failed: unpaused trigger_routine_state remain");
      }
    }

    for (const routineTable of ["bot_routines", "routines", "automations"] as const) {
      if (!tables.has(routineTable)) continue;
      const cols = listSqliteColumns(verifyDb, routineTable);
      if (cols.has("status")) {
        const activeCount = (
          verifyDb
            .prepare(`SELECT COUNT(*) AS cnt FROM "${routineTable}" WHERE status != 'paused'`)
            .get() as { cnt: number }
        ).cnt;
        if (activeCount !== 0) {
          throw new Error(
            `Post-restore verification failed: unpaused rows remain in ${routineTable}`,
          );
        }
      }
      if (cols.has("state")) {
        const activeCount = (
          verifyDb
            .prepare(`SELECT COUNT(*) AS cnt FROM "${routineTable}" WHERE state != 'paused'`)
            .get() as { cnt: number }
        ).cnt;
        if (activeCount !== 0) {
          throw new Error(
            `Post-restore verification failed: unpaused state rows remain in ${routineTable}`,
          );
        }
      }
      if (cols.has("enabled")) {
        const enabledCount = (
          verifyDb
            .prepare(`SELECT COUNT(*) AS cnt FROM "${routineTable}" WHERE enabled != 0`)
            .get() as { cnt: number }
        ).cnt;
        if (enabledCount !== 0) {
          throw new Error(
            `Post-restore verification failed: enabled rows remain in ${routineTable}`,
          );
        }
      }
    }

    if (tables.has("workflow_handoffs")) {
      const openHandoffs = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM workflow_handoffs WHERE state IN ('queued', 'dispatched')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (openHandoffs !== 0) {
        throw new Error("Post-restore verification failed: active workflow_handoffs remain");
      }
    }
    if (tables.has("bot_pages")) {
      const publicPages = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM bot_pages WHERE visibility != 'private'")
          .get() as { cnt: number }
      ).cnt;
      if (publicPages !== 0) {
        throw new Error("Post-restore verification failed: non-private bot_pages remain");
      }
    }
    if (tables.has("bot_worktrees")) {
      const activeWts = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM bot_worktrees WHERE status IN ('PREPARING', 'ACTIVE', 'RELEASING')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (activeWts !== 0) {
        throw new Error("Post-restore verification failed: unquarantined bot_worktrees remain");
      }
    }
    if (tables.has("bot_external_effects")) {
      const liveEffects = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM bot_external_effects WHERE state IN ('reserved', 'submitted')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (liveEffects !== 0) {
        throw new Error(
          "Post-restore verification failed: reserved or submitted bot_external_effects remain",
        );
      }
    }
    if (tables.has("bot_skill_script_approvals")) {
      const scriptApprovals = (
        verifyDb.prepare("SELECT COUNT(*) AS cnt FROM bot_skill_script_approvals").get() as {
          cnt: number;
        }
      ).cnt;
      if (scriptApprovals !== 0) {
        throw new Error("Post-restore verification failed: bot_skill_script_approvals remain");
      }
    }
    if (tables.has("owner_install_approvals")) {
      const openOwnerApprovals = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM owner_install_approvals WHERE status IN ('pending', 'approved')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (openOwnerApprovals !== 0) {
        throw new Error("Post-restore verification failed: open owner_install_approvals remain");
      }
    }
    if (tables.has("workflow_runs")) {
      const openWorkflowRuns = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM workflow_runs WHERE status IN ('PENDING', 'RUNNING', 'WAITING_HANDOFF')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (openWorkflowRuns !== 0) {
        throw new Error("Post-restore verification failed: active workflow_runs remain");
      }
    }
    if (tables.has("bot_occurrences")) {
      const openOccurrences = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM bot_occurrences WHERE state IN ('pending', 'claimed')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (openOccurrences !== 0) {
        throw new Error("Post-restore verification failed: active bot_occurrences remain");
      }
    }
    if (tables.has("bot_outbox_deliveries")) {
      const openDeliveries = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM bot_outbox_deliveries WHERE state IN ('pending', 'claimed')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (openDeliveries !== 0) {
        throw new Error("Post-restore verification failed: active bot_outbox_deliveries remain");
      }
    }
    if (tables.has("p45_install_intents")) {
      const previewedIntents = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM p45_install_intents WHERE state = 'previewed'")
          .get() as { cnt: number }
      ).cnt;
      if (previewedIntents !== 0) {
        throw new Error("Post-restore verification failed: previewed p45_install_intents remain");
      }
    }
    if (tables.has("bot_worktree_followups")) {
      const activeFollowups = (
        verifyDb
          .prepare(
            "SELECT COUNT(*) AS cnt FROM bot_worktree_followups WHERE status IN ('queued', 'dispatching')",
          )
          .get() as { cnt: number }
      ).cnt;
      if (activeFollowups !== 0) {
        throw new Error("Post-restore verification failed: active bot_worktree_followups remain");
      }
    }
    if (tables.has("bot_watch_cursors")) {
      const enabledWatches = (
        verifyDb
          .prepare("SELECT COUNT(*) AS cnt FROM bot_watch_cursors WHERE watch_disabled != 1")
          .get() as { cnt: number }
      ).cnt;
      if (enabledWatches !== 0) {
        throw new Error("Post-restore verification failed: enabled bot_watch_cursors remain");
      }
    }

    if (tables.has("desk_flags")) {
      const sanitizedFlag = verifyDb
        .prepare("SELECT value FROM desk_flags WHERE key = 'post_restore_sanitized'")
        .get() as { value: string } | undefined;
      if (sanitizedFlag?.value !== "1") {
        throw new Error("Post-restore verification failed: post_restore_sanitized flag not set");
      }
      if (liveEstopActive) {
        const estopFlag = verifyDb
          .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
          .get() as { value: string } | undefined;
        if (estopFlag?.value !== "1") {
          throw new Error("Post-restore verification failed: live estop flag not preserved");
        }
      }
    }
  } finally {
    verifyDb.close();
  }

  return {
    sanitizedDeskDb: true,
    bumpedBotEpochs,
    bumpedRoomEpochs,
    voidedApprovals,
    voidedTickets,
    uncertainVaultUses,
    pausedRoutines,
    estoppedRuns,
    uncertainRunSteps,
    cancelledDelegations,
    estoppedRooms,
    haltedRoomChains,
    saturatedGuardLedgers,
  };
}

export interface RestoreEncryptedBackupOptions {
  bundleFilePath: string;
  targetDir: string;
  liveHomeDir?: string;
  passphrase?: string;
  keychainKey?: Buffer;
  livePolicyEpochs?: Readonly<Record<string, number>>;
  liveEstopActive?: boolean;
  postRestoreState?: RestoreSafetySnapshot;
}

function assertServerNotRunning(homeDir: string): void {
  const serverLockPath = join(homeDir, SERVER_LOCK_FILENAME);
  if (existsSync(serverLockPath)) {
    throw new Error(
      `Failed to acquire exclusive server lock (live server active; ${SERVER_LOCK_FILENAME} present): ${serverLockPath}`,
    );
  }
}

function readLiveHomeSafetyState(liveHomeDir: string): {
  readonly epochs: Map<string, number>;
  readonly estopActive: boolean;
} {
  assertServerNotRunning(liveHomeDir);
  const epochs = new Map<string, number>();
  let estopActive = false;
  for (const filename of [CODEDEN_SQLITE_FILENAME, DESK_SQLITE_FILENAME] as const) {
    const dbPath = join(liveHomeDir, filename);
    if (!existsSync(dbPath)) {
      continue;
    }
    let db: DatabaseSync | null = null;
    try {
      db = new DatabaseSync(dbPath, { readOnly: true });
    } catch {
      continue;
    }
    try {
      db.exec("PRAGMA busy_timeout = 5000;");
      const tables = listSqliteTables(db);
      if (tables.has("bots")) {
        const rows = db.prepare("SELECT bot_id, policy_epoch FROM bots").all() as Array<{
          bot_id: string;
          policy_epoch: number;
        }>;
        for (const row of rows) {
          const val = Number(row.policy_epoch);
          if (Number.isSafeInteger(val) && val >= 0) {
            epochs.set(row.bot_id, Math.max(epochs.get(row.bot_id) ?? 0, val));
          }
        }
      }
      if (tables.has("desk_flags")) {
        const flag = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
          | { value?: string }
          | undefined;
        if (flag?.value === "1") {
          estopActive = true;
        }
      }
    } finally {
      db.close();
    }
  }
  return { epochs, estopActive };
}

async function acquireExclusiveServerLock(lockPath: string): Promise<() => Promise<void>> {
  const flags =
    fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | (fsConstants.O_NOFOLLOW ?? 0);
  let fh: Awaited<ReturnType<typeof open>>;
  try {
    fh = await open(lockPath, flags, 0o600);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException)?.code;
    if (code === "EEXIST") {
      throw new Error(`Failed to acquire exclusive server lock (already held): ${lockPath}`);
    }
    throw err;
  }
  try {
    await fh.writeFile(Buffer.from(`${process.pid}\n`, "utf8"));
    await fh.sync();
  } catch (err) {
    await fh.close().catch(() => undefined);
    await unlink(lockPath).catch(() => undefined);
    throw err;
  }
  return async () => {
    await fh.close().catch(() => undefined);
    await unlink(lockPath).catch(() => undefined);
  };
}

export interface RestoreEncryptedBackupResult {
  header: EncryptedBackupHeader;
  manifest: InnerBackupManifest;
  restoredFileCount: number;
  postRestoreState?: RestoreSafetySnapshot;
  sqliteSanitization?: SqliteRestoreSanitizationReport;
}

export async function restoreEncryptedBackup(
  options: RestoreEncryptedBackupOptions,
): Promise<RestoreEncryptedBackupResult> {
  const livePolicyEpochMap = normalizeLivePolicyEpochs(options.livePolicyEpochs);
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
    validateManifestPathsStrict(
      manifest.files.map((f) => f.relativePath),
      header.vaultIncluded,
    );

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

    const stageDir = await mkdtemp(join(dirname(realTarget), ".af-restore-stage-"));
    await chmod(stageDir, 0o700).catch(() => undefined);
    const realStageDir = await realpath(stageDir);
    const liveHomeResolved = options.liveHomeDir ? resolve(options.liveHomeDir) : null;
    if (liveHomeResolved) {
      assertServerNotRunning(liveHomeResolved);
    } else {
      assertServerNotRunning(realTarget);
    }
    const lockBaseDir = liveHomeResolved ?? dirname(realTarget);
    const lockPath = join(
      lockBaseDir,
      liveHomeResolved
        ? DESK_SERVER_LOCK_FILENAME
        : `.${basename(realTarget)}.${DESK_SERVER_LOCK_FILENAME}`,
    );
    const releaseLock = await acquireExclusiveServerLock(lockPath);

    let sqliteSanitization: SqliteRestoreSanitizationReport | undefined;
    try {
      let mergedEstopActive = options.liveEstopActive === true;
      const mergedEpochMap = new Map<string, number>(livePolicyEpochMap);
      if (options.liveHomeDir) {
        const liveState = readLiveHomeSafetyState(resolve(options.liveHomeDir));
        if (liveState.estopActive) mergedEstopActive = true;
        for (const [botId, ep] of liveState.epochs.entries()) {
          mergedEpochMap.set(botId, Math.max(mergedEpochMap.get(botId) ?? 0, ep));
        }
      }

      const stageCreatedDirs: string[] = [];
      const stagedRootDbPaths: string[] = [];
      for (const entry of manifest.files) {
        const relDir = dirname(entry.relativePath);
        await ensureNoSymlinkAncestors(realStageDir, relDir, stageCreatedDirs);
        const destPath = resolve(realStageDir, entry.relativePath);
        if (!destPath.startsWith(`${realStageDir}${sep}`)) {
          throw new Error(`Restore path escaped staging root: ${entry.relativePath}`);
        }
        const writeFlags =
          fsConstants.O_WRONLY |
          fsConstants.O_CREAT |
          fsConstants.O_EXCL |
          (fsConstants.O_NOFOLLOW ?? 0);
        const outFh = await open(destPath, writeFlags, 0o600);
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
        if (ROOT_SQLITE_FILENAMES.has(entry.relativePath.toLowerCase())) {
          stagedRootDbPaths.push(destPath);
        }
      }
      await writeReader.verifyEof();

      for (const stagedDbPath of stagedRootDbPaths) {
        const dbReport = await sanitizeAndVerifyRestoredDeskDb(
          stagedDbPath,
          mergedEpochMap,
          mergedEstopActive,
        );
        if (!sqliteSanitization) {
          sqliteSanitization = dbReport;
        } else {
          sqliteSanitization = {
            sanitizedDeskDb: true,
            bumpedBotEpochs: { ...sqliteSanitization.bumpedBotEpochs, ...dbReport.bumpedBotEpochs },
            bumpedRoomEpochs: {
              ...sqliteSanitization.bumpedRoomEpochs,
              ...dbReport.bumpedRoomEpochs,
            },
            voidedApprovals: sqliteSanitization.voidedApprovals + dbReport.voidedApprovals,
            voidedTickets: sqliteSanitization.voidedTickets + dbReport.voidedTickets,
            uncertainVaultUses: sqliteSanitization.uncertainVaultUses + dbReport.uncertainVaultUses,
            pausedRoutines: sqliteSanitization.pausedRoutines + dbReport.pausedRoutines,
            estoppedRuns: sqliteSanitization.estoppedRuns + dbReport.estoppedRuns,
            uncertainRunSteps: sqliteSanitization.uncertainRunSteps + dbReport.uncertainRunSteps,
            cancelledDelegations:
              sqliteSanitization.cancelledDelegations + dbReport.cancelledDelegations,
            estoppedRooms: sqliteSanitization.estoppedRooms + dbReport.estoppedRooms,
            haltedRoomChains: sqliteSanitization.haltedRoomChains + dbReport.haltedRoomChains,
            saturatedGuardLedgers:
              sqliteSanitization.saturatedGuardLedgers + dbReport.saturatedGuardLedgers,
          };
        }
      }

      const recheckTarget = await readdir(realTarget);
      if (recheckTarget.length > 0) {
        throw new Error("Refusing to restore into non-empty target directory");
      }
      if (liveHomeResolved) {
        assertServerNotRunning(liveHomeResolved);
      } else {
        assertServerNotRunning(realTarget);
      }

      const topEntries = await readdir(realStageDir);
      const movedTargets: string[] = [];
      try {
        for (const name of topEntries) {
          const fromPath = join(realStageDir, name);
          const toPath = join(realTarget, name);
          await rename(fromPath, toPath);
          movedTargets.push(toPath);
        }
      } catch (moveError) {
        for (const moved of movedTargets.reverse()) {
          await rm(moved, { recursive: true, force: true }).catch(() => undefined);
        }
        throw moveError;
      }
    } finally {
      await releaseLock();
      await rm(stageDir, { recursive: true, force: true }).catch(() => undefined);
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
      ...(sqliteSanitization ? { sqliteSanitization } : {}),
    };
  } finally {
    await bundleFh.close();
  }
}
