import { z } from "zod";
import { GitCommitHexSchema, Sha256HexSchema } from "./schemas";

const SHA256_K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

const SHA256_H0 = new Uint32Array([
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
]);

function rotr(x: number, n: number): number {
  return (x >>> n) | (x << (32 - n));
}

export function sha256HexUtf8(text: string): string {
  const bytes = new TextEncoder().encode(text);
  const bitLen = bytes.length * 8;
  const totalLen = Math.ceil((bytes.length + 9) / 64) * 64;
  const padded = new Uint8Array(totalLen);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const view = new DataView(padded.buffer);
  const hiBits = Math.floor(bitLen / 0x100000000);
  const loBits = bitLen >>> 0;
  view.setUint32(totalLen - 8, hiBits, false);
  view.setUint32(totalLen - 4, loBits, false);

  const h = new Uint32Array(SHA256_H0);
  const w = new Uint32Array(64);

  for (let offset = 0; offset < totalLen; offset += 64) {
    for (let i = 0; i < 16; i += 1) {
      w[i] = view.getUint32(offset + i * 4, false);
    }
    for (let i = 16; i < 64; i += 1) {
      const w15 = w[i - 15] ?? 0;
      const w2 = w[i - 2] ?? 0;
      const s0 = rotr(w15, 7) ^ rotr(w15, 18) ^ (w15 >>> 3);
      const s1 = rotr(w2, 17) ^ rotr(w2, 19) ^ (w2 >>> 10);
      w[i] = ((w[i - 16] ?? 0) + s0 + (w[i - 7] ?? 0) + s1) >>> 0;
    }

    let a = h[0] ?? 0;
    let b = h[1] ?? 0;
    let c = h[2] ?? 0;
    let d = h[3] ?? 0;
    let e = h[4] ?? 0;
    let f = h[5] ?? 0;
    let g = h[6] ?? 0;
    let hh = h[7] ?? 0;

    for (let i = 0; i < 64; i += 1) {
      const s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
      const ch = (e & f) ^ (~e & g);
      const temp1 = (hh + s1 + ch + (SHA256_K[i] ?? 0) + (w[i] ?? 0)) >>> 0;
      const s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const temp2 = (s0 + maj) >>> 0;

      hh = g;
      g = f;
      f = e;
      e = (d + temp1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (temp1 + temp2) >>> 0;
    }

    h[0] = ((h[0] ?? 0) + a) >>> 0;
    h[1] = ((h[1] ?? 0) + b) >>> 0;
    h[2] = ((h[2] ?? 0) + c) >>> 0;
    h[3] = ((h[3] ?? 0) + d) >>> 0;
    h[4] = ((h[4] ?? 0) + e) >>> 0;
    h[5] = ((h[5] ?? 0) + f) >>> 0;
    h[6] = ((h[6] ?? 0) + g) >>> 0;
    h[7] = ((h[7] ?? 0) + hh) >>> 0;
  }

  let hex = "";
  for (let i = 0; i < 8; i += 1) {
    hex += (h[i] ?? 0).toString(16).padStart(8, "0");
  }
  return hex;
}

export interface AfRunCompositeParts {
  readonly afRunId: string;
  readonly headCommitSha: string;
  readonly runDoneEventSha256: string;
  readonly scopeExecOutputSha256: string;
}

export function canonicalizeAfRunCompositeInput(parts: AfRunCompositeParts): string {
  return JSON.stringify([
    parts.afRunId,
    parts.headCommitSha,
    parts.runDoneEventSha256,
    parts.scopeExecOutputSha256,
  ]);
}

export function computeAfRunCompositeSha256(parts: AfRunCompositeParts): string {
  return sha256HexUtf8(canonicalizeAfRunCompositeInput(parts));
}

export const AfRunEvidenceSchema = z
  .object({
    diffSummary: z.string().min(1),
    scopeExecOutputSha256: Sha256HexSchema,
    visualEvidenceSha256: Sha256HexSchema.optional(),
  })
  .strict();
export type AfRunEvidence = z.infer<typeof AfRunEvidenceSchema>;

export const AfRunReceiptPayloadSchema = z
  .object({
    stepId: z.string().trim().min(1).max(128),
    afRunId: z.string().trim().min(1).max(128),
    repoId: z.string().trim().min(1).max(128),
    headCommitSha: GitCommitHexSchema,
    runDoneEventSha256: Sha256HexSchema,
    tamperVerdictSha256: Sha256HexSchema,
    scopeExecOutputSha256: Sha256HexSchema,
    compositeArtifactSha256: Sha256HexSchema,
    type: z.literal("af_run").optional(),
    delegationId: z.string().trim().min(1).max(128).optional(),
    evidence: AfRunEvidenceSchema.optional(),
  })
  .strict()
  .superRefine((val, ctx) => {
    const expected = computeAfRunCompositeSha256(val);
    if (val.compositeArtifactSha256 !== expected) {
      ctx.addIssue({
        code: "custom",
        path: ["compositeArtifactSha256"],
        message: "compositeArtifactSha256 does not match canonical JSON-array UTF-8 SHA-256",
      });
    }
    if (
      val.evidence !== undefined &&
      val.evidence.scopeExecOutputSha256 !== val.scopeExecOutputSha256
    ) {
      ctx.addIssue({
        code: "custom",
        path: ["evidence", "scopeExecOutputSha256"],
        message: "evidence.scopeExecOutputSha256 must match top-level scopeExecOutputSha256",
      });
    }
  });
export type AfRunReceiptPayload = z.infer<typeof AfRunReceiptPayloadSchema>;
