import { createCipheriv, createDecipheriv } from "node:crypto";
import { constants as fsConstants } from "node:fs";
import { type FileHandle, open } from "node:fs/promises";
import {
  type EncryptedBackupHeader,
  GCM_TAG_BYTES,
  STREAM_READ_BYTES,
} from "./backup-constants-and-schemas";
import { buildChunkAad, buildChunkNonce } from "./backup-crypto";

export async function streamRegularFileNoFollow(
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

export async function readExact(fh: FileHandle, length: number, offset: number): Promise<Buffer> {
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

export class StreamingChunkEncryptor {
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

export class StreamingChunkDecryptReader {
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
