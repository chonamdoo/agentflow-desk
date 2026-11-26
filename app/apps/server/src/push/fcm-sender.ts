import { readFile } from "node:fs/promises";
import { z } from "zod";
import { signJwt } from "./jwt";
import type { FcmConfig } from "./push-config";
import type { ApprovalPush } from "./push-message";
import type { PushSender, PushSendOutcome } from "./push-sender";

const OAUTH_TOKEN_URL = "https://oauth2.googleapis.com/token";
const FCM_SCOPE = "https://www.googleapis.com/auth/firebase.messaging";
const ACCESS_TOKEN_SKEW_MS = 60_000;
const REQUEST_TIMEOUT_MS = 10_000;

const ServiceAccountSchema = z.object({
  client_email: z.string().min(1),
  private_key: z.string().min(1),
  project_id: z.string().regex(/^[a-z][a-z0-9-]{4,60}$/),
});

export type FcmFetch = (url: string, init: RequestInit) => Promise<Response>;

export class FcmSender implements PushSender {
  readonly platform = "fcm" as const;
  private access: { token: string; expiresAtMs: number } | null = null;

  constructor(
    private readonly config: FcmConfig,
    private readonly http: FcmFetch = (url, init) =>
      fetch(url, { ...init, signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS) }),
    private readonly now: () => number = Date.now,
  ) {}

  private async account() {
    const raw: unknown = JSON.parse(await readFile(this.config.serviceAccountPath, "utf8"));
    return ServiceAccountSchema.parse(raw);
  }

  private async accessToken(account: z.infer<typeof ServiceAccountSchema>): Promise<string | null> {
    const nowMs = this.now();
    if (this.access && this.access.expiresAtMs - ACCESS_TOKEN_SKEW_MS > nowMs) {
      return this.access.token;
    }
    const iat = Math.floor(nowMs / 1000);
    const assertion = signJwt({
      alg: "RS256",
      header: {},
      claims: {
        iss: account.client_email,
        scope: FCM_SCOPE,
        aud: OAUTH_TOKEN_URL,
        iat,
        exp: iat + 3600,
      },
      privateKeyPem: account.private_key,
    });
    const response = await this.http(OAUTH_TOKEN_URL, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({
        grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
        assertion,
      }).toString(),
    });
    if (!response.ok) return null;
    const parsed = z
      .object({ access_token: z.string().min(1), expires_in: z.number().positive() })
      .safeParse(await response.json());
    if (!parsed.success) return null;
    this.access = {
      token: parsed.data.access_token,
      expiresAtMs: nowMs + parsed.data.expires_in * 1000,
    };
    return this.access.token;
  }

  async send(token: string, push: ApprovalPush): Promise<PushSendOutcome> {
    const account = await this.account();
    const accessToken = await this.accessToken(account);
    if (accessToken === null) return "failed";
    const response = await this.http(
      `https://fcm.googleapis.com/v1/projects/${account.project_id}/messages:send`,
      {
        method: "POST",
        headers: {
          authorization: `Bearer ${accessToken}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({
          message: {
            token,
            notification: { body: push.body },
            data: push.data
              ? {
                  cardId: push.cardId,
                  kind: push.data.kind,
                  afRun: push.data.afRun,
                  requestId: push.data.requestId,
                  platform: push.data.platform,
                  status: push.data.status,
                  ...(push.data.failedStep !== null ? { failedStep: push.data.failedStep } : {}),
                  evidencePath: push.data.evidencePath,
                }
              : { cardId: push.cardId },
            android: { priority: "HIGH" },
          },
        }),
      },
    );
    if (response.ok) return "sent";
    if (response.status === 404 && /UNREGISTERED/.test(await response.text())) {
      return "invalid_token";
    }
    if (response.status === 401) this.access = null;
    return "failed";
  }
}
