import {
  createCipheriv,
  createDecipheriv,
  createHash,
  randomBytes,
  scrypt,
  timingSafeEqual,
} from "node:crypto";
import type { z } from "zod";
import {
  KEY_BYTES,
  SCRYPT_N,
  SCRYPT_P,
  SCRYPT_R,
  type WrappedKeySlotSchema,
} from "./backup-constants-and-schemas";

export function deriveScryptKey(passphrase: string, salt: Buffer): Promise<Buffer> {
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

export function wrapDataKey(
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

export function unwrapDataKey(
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

export function buildChunkNonce(bundleIdBuf: Buffer, chunkIndex: number): Buffer {
  const nonce = Buffer.alloc(12);
  bundleIdBuf.copy(nonce, 0, 0, 8);
  nonce.writeUInt32BE(chunkIndex, 8);
  return nonce;
}

export function buildChunkAad(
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

export function sha256Buf(buf: Uint8Array): Buffer {
  return createHash("sha256").update(buf).digest();
}

export function sha256Hex(buf: Uint8Array): string {
  return sha256Buf(buf).toString("hex");
}

export function safeTextEqual(a: string, b: string): boolean {
  const bufA = Buffer.from(a, "utf8");
  const bufB = Buffer.from(b, "utf8");
  if (bufA.length !== bufB.length) return false;
  return timingSafeEqual(bufA, bufB);
}
