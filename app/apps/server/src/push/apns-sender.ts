import { readFile } from "node:fs/promises";
import { connect } from "node:http2";
import { signJwt } from "./jwt";
import type { ApnsConfig } from "./push-config";
import type { ApprovalPush } from "./push-message";
import type { PushSender, PushSendOutcome } from "./push-sender";

export interface ApnsHttpResponse {
  readonly status: number;
  readonly body: string;
}

export type ApnsHttpPost = (
  origin: string,
  path: string,
  headers: Readonly<Record<string, string>>,
  body: string,
) => Promise<ApnsHttpResponse>;

const APNS_PROD = "https://api.push.apple.com";
const APNS_SANDBOX = "https://api.sandbox.push.apple.com";
const JWT_TTL_MS = 50 * 60_000;
const REQUEST_TIMEOUT_MS = 10_000;

const postOverHttp2: ApnsHttpPost = (origin, path, headers, body) =>
  new Promise((resolve, reject) => {
    const session = connect(origin);
    const finish = (fn: () => void) => {
      session.close();
      fn();
    };
    session.on("error", (error) => finish(() => reject(error)));
    const request = session.request({ ":method": "POST", ":path": path, ...headers });
    request.setTimeout(REQUEST_TIMEOUT_MS, () => request.close());
    let status = 0;
    let responseBody = "";
    request.setEncoding("utf8");
    request.on("response", (responseHeaders) => {
      status = Number(responseHeaders[":status"] ?? 0);
    });
    request.on("data", (chunk: string) => {
      responseBody += chunk;
    });
    request.on("end", () => finish(() => resolve({ status, body: responseBody })));
    request.on("error", (error) => finish(() => reject(error)));
    request.end(body);
  });

export class ApnsSender implements PushSender {
  readonly platform = "apns" as const;
  private jwt: { value: string; mintedAt: number } | null = null;

  constructor(
    private readonly config: ApnsConfig,
    private readonly post: ApnsHttpPost = postOverHttp2,
    private readonly now: () => number = Date.now,
  ) {}

  private async bearer(): Promise<string> {
    const nowMs = this.now();
    if (this.jwt && nowMs - this.jwt.mintedAt < JWT_TTL_MS) return this.jwt.value;
    const privateKeyPem = await readFile(this.config.keyPath, "utf8");
    const value = signJwt({
      alg: "ES256",
      header: { kid: this.config.keyId },
      claims: { iss: this.config.teamId, iat: Math.floor(nowMs / 1000) },
      privateKeyPem,
    });
    this.jwt = { value, mintedAt: nowMs };
    return value;
  }

  async send(token: string, push: ApprovalPush): Promise<PushSendOutcome> {
    const response = await this.post(
      this.config.sandbox ? APNS_SANDBOX : APNS_PROD,
      `/3/device/${encodeURIComponent(token)}`,
      {
        authorization: `bearer ${await this.bearer()}`,
        "apns-topic": this.config.topic,
        "apns-push-type": "alert",
        "apns-priority": "10",
        "content-type": "application/json",
      },
      JSON.stringify({
        aps: { alert: { body: push.body }, sound: "default" },
        cardId: push.cardId,
        ...(push.data ? push.data : {}),
      }),
    );
    if (response.status === 200) return "sent";
    if (response.status === 410) return "invalid_token";
    if (response.status === 400 && /BadDeviceToken|DeviceTokenNotForTopic/.test(response.body)) {
      return "invalid_token";
    }
    if (response.status === 403) this.jwt = null;
    return "failed";
  }
}
