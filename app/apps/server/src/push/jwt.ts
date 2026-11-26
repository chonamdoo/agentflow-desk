import { createPrivateKey, sign } from "node:crypto";

function b64url(input: Buffer | string): string {
  return Buffer.from(input).toString("base64url");
}

/** Compact JWS for the push providers: ES256 (APNs) or RS256 (Google OAuth). */
export function signJwt(opts: {
  readonly alg: "ES256" | "RS256";
  readonly header: Readonly<Record<string, string>>;
  readonly claims: Readonly<Record<string, string | number>>;
  readonly privateKeyPem: string;
}): string {
  const signingInput = `${b64url(JSON.stringify({ alg: opts.alg, typ: "JWT", ...opts.header }))}.${b64url(JSON.stringify(opts.claims))}`;
  const key = createPrivateKey(opts.privateKeyPem);
  const signature =
    opts.alg === "ES256"
      ? sign("sha256", Buffer.from(signingInput), { key, dsaEncoding: "ieee-p1363" })
      : sign("RSA-SHA256", Buffer.from(signingInput), key);
  return `${signingInput}.${b64url(signature)}`;
}
