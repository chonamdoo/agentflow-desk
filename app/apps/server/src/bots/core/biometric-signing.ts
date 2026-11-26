import { createPublicKey, randomBytes, verify } from "node:crypto";

const CHALLENGE_TTL_MS = 60_000;
const MAX_OUTSTANDING = 64;
const PAYLOAD_PREFIX = "agentflow-bio-v1";

/** The `payloadSha256` slot of an E-Stop release payload, which has no ticket hash. */
export const NO_PAYLOAD_SHA = "-";

export const ticketSubject = (ticketId: string): string => `ticket:${ticketId}`;
export const estopReleaseSubject = (epoch: number): string => `estop-release:${epoch}`;

export type BiometricChallengeVerdict =
  | { readonly verdict: "ok"; readonly signingPayload: string }
  | { readonly verdict: "unknown" | "expired" | "actor_mismatch" | "subject_mismatch" };

interface Challenge {
  readonly actorId: string;
  readonly subject: string;
  readonly signingPayload: string;
  readonly expiresAtMs: number;
}

/**
 * Single-use, 60 s challenge bound to one device session and one subject (a ticket, or an E-Stop
 * epoch). The phone signs `signingPayload` with its biometric-bound hardware key; the server
 * rebuilds nothing from the client, it keeps the exact bytes it issued. In memory on purpose: a
 * restart voids pending challenges, which fails closed.
 */
export class BiometricChallenges {
  private readonly challenges = new Map<string, Challenge>();

  issue(
    actorId: string,
    subject: string,
    payloadSha256: string,
    nowMs: number,
  ): { id: string; expiresAtMs: number; signingPayload: string } {
    this.prune(nowMs);
    while (this.challenges.size >= MAX_OUTSTANDING) {
      const oldest = this.challenges.keys().next().value;
      if (oldest === undefined) break;
      this.challenges.delete(oldest);
    }
    const id = `bio_${randomBytes(24).toString("base64url")}`;
    const expiresAtMs = nowMs + CHALLENGE_TTL_MS;
    const signingPayload = [PAYLOAD_PREFIX, id, subject, payloadSha256].join("\n");
    this.challenges.set(id, { actorId, subject, signingPayload, expiresAtMs });
    return { id, expiresAtMs, signingPayload };
  }

  /** Consumes the challenge whatever the verdict, so a wrong guess cannot be retried. */
  consume(id: string, actorId: string, subject: string, nowMs: number): BiometricChallengeVerdict {
    const challenge = this.challenges.get(id);
    if (!challenge) return { verdict: "unknown" };
    this.challenges.delete(id);
    if (challenge.expiresAtMs <= nowMs) return { verdict: "expired" };
    if (challenge.actorId !== actorId) return { verdict: "actor_mismatch" };
    if (challenge.subject !== subject) return { verdict: "subject_mismatch" };
    return { verdict: "ok", signingPayload: challenge.signingPayload };
  }

  private prune(nowMs: number): void {
    for (const [id, challenge] of this.challenges) {
      if (challenge.expiresAtMs <= nowMs) this.challenges.delete(id);
    }
  }
}

/** A base64 X.509 SubjectPublicKeyInfo DER holding an ECDSA P-256 key, re-encoded canonically; else null. */
export function normalizeBiometricPublicKey(base64Spki: string): string | null {
  try {
    if (!/^[A-Za-z0-9+/]+={0,2}$/.test(base64Spki) || base64Spki.length > 512) return null;
    const key = createPublicKey({
      key: Buffer.from(base64Spki, "base64"),
      format: "der",
      type: "spki",
    });
    if (key.asymmetricKeyType !== "ec" || key.asymmetricKeyDetails?.namedCurve !== "prime256v1") {
      return null;
    }
    return key.export({ format: "der", type: "spki" }).toString("base64");
  } catch {
    return null;
  }
}

/** ECDSA P-256 / SHA-256 over the UTF-8 bytes of `signingPayload`; the signature is base64 DER. */
export function verifyBiometricSignature(
  publicKeyBase64Spki: string,
  signingPayload: string,
  signatureBase64: string,
): boolean {
  try {
    if (!/^[A-Za-z0-9+/]+={0,2}$/.test(signatureBase64) || signatureBase64.length > 256) {
      return false;
    }
    return verify(
      "sha256",
      Buffer.from(signingPayload, "utf8"),
      {
        key: Buffer.from(publicKeyBase64Spki, "base64"),
        format: "der",
        type: "spki",
        dsaEncoding: "der",
      },
      Buffer.from(signatureBase64, "base64"),
    );
  } catch {
    return false;
  }
}
