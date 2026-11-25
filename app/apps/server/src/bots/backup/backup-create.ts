import { createHash, randomBytes } from "node:crypto";
import { constants as fsConstants } from "node:fs";
import { chmod, lstat, mkdir, mkdtemp, open, rename, rm, unlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import type { z } from "zod";
import { StreamingChunkEncryptor, streamRegularFileNoFollow } from "./backup-archive-io";
import {
  BUNDLE_ID_BYTES,
  type CreateEncryptedBackupOptions,
  type CreateEncryptedBackupResult,
  DEFAULT_ENCRYPTED_CHUNK_BYTES,
  ENCRYPTED_BACKUP_SCHEMA_ID,
  type EncryptedBackupHeader,
  EncryptedBackupHeaderSchema,
  type InnerBackupManifest,
  InnerBackupManifestSchema,
  KEY_BYTES,
  MAGIC_HEADER,
  MAX_ENCRYPTED_BACKUP_PLAINTEXT_BYTES,
  MAX_ENCRYPTED_CHUNK_BYTES,
  MIN_BACKUP_PASSPHRASE_LENGTH,
  MIN_ENCRYPTED_CHUNK_BYTES,
  SCRYPT_N,
  SCRYPT_P,
  SCRYPT_R,
  type WrappedKeySlotSchema,
} from "./backup-constants-and-schemas";
import { deriveScryptKey, safeTextEqual, sha256Buf, sha256Hex, wrapDataKey } from "./backup-crypto";
import { indexSourceFilesStreaming } from "./backup-sqlite-helpers";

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
