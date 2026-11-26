import type { PlatformContentPayload, PlatformValidationReport } from "@codeden/contracts/bots";
import { validatePlatformContent } from "../bots/content/platform-content-validators";
import {
  assertHttpsApiBaseUrl,
  createDefaultMessengerTransport,
  type MessengerHttpTransport,
  sanitizeSecretError,
} from "../channels/connector-types";
import type { ConnectorRuntimeGate } from "../channels/runtime-gate";
import type { ExecuteApprovedSendInput, OutboundSendGate } from "./outbound-send-gate";

export type SocialPlatformKind = "x" | "threads" | "linkedin";

export interface SocialConnectorConfig {
  readonly connectorId: string;
  readonly kind: SocialPlatformKind;
  readonly accountLabel: string;
  readonly accessToken: string;
  readonly authorUrn?: string;
  readonly apiBaseUrl?: string;
  readonly transport?: MessengerHttpTransport;
  readonly runtimeGate?: ConnectorRuntimeGate;
  readonly sendGate?: OutboundSendGate;
}

const DEFAULT_SOCIAL_API_BASE: Readonly<Record<SocialPlatformKind, string>> = Object.freeze({
  x: "https://api.twitter.com/2",
  threads: "https://graph.threads.net/v1.0",
  linkedin: "https://api.linkedin.com/v2",
});

export class SocialConnectorError extends Error {
  constructor(
    readonly status: 400 | 403 | 409 | 502,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "SocialConnectorError";
  }
}

export class SocialConnector {
  private readonly config: SocialConnectorConfig;
  private readonly apiBaseUrl: string;
  private readonly transport: MessengerHttpTransport;

  constructor(config: SocialConnectorConfig) {
    this.config = config;
    this.apiBaseUrl = assertHttpsApiBaseUrl(
      config.apiBaseUrl ?? DEFAULT_SOCIAL_API_BASE[config.kind],
      `${config.kind} API base URL`,
    );
    this.transport = config.transport ?? createDefaultMessengerTransport();
  }

  validatePost(bodyText: string): PlatformValidationReport {
    const payload: PlatformContentPayload =
      this.config.kind === "x"
        ? {
            platform: "x",
            text: bodyText,
            media: [],
          }
        : this.config.kind === "threads"
          ? {
              platform: "threads",
              text: bodyText,
              media: [],
            }
          : {
              platform: "linkedin",
              text: bodyText,
              media: [],
            };
    return validatePlatformContent(payload);
  }

  async testConnection(): Promise<{
    readonly ok: boolean;
    readonly accountLabel: string | null;
    readonly error?: string;
  }> {
    const url =
      this.config.kind === "x"
        ? `${this.apiBaseUrl}/users/me`
        : this.config.kind === "threads"
          ? `${this.apiBaseUrl}/me?fields=id,username`
          : `${this.apiBaseUrl}/userinfo`;
    try {
      const response = await this.transport({
        url,
        method: "GET",
        headers: { authorization: `Bearer ${this.config.accessToken}` },
      });
      if (!response.ok) {
        return {
          ok: false,
          accountLabel: null,
          error: sanitizeSecretError(
            `${this.config.kind} profile check failed (${response.status})`,
            [this.config.accessToken],
          ),
        };
      }
      return { ok: true, accountLabel: this.config.accountLabel };
    } catch (err) {
      return {
        ok: false,
        accountLabel: null,
        error: sanitizeSecretError(err instanceof Error ? err.message : String(err), [
          this.config.accessToken,
        ]),
      };
    }
  }

  async publishApprovedPost(
    input: Omit<ExecuteApprovedSendInput, "actionClass">,
  ): Promise<{ readonly postId: string; readonly approvalId: string; readonly effectId: string }> {
    this.config.runtimeGate?.assertAllowed(`publish ${this.config.kind} post`);
    if (!this.config.sendGate) {
      throw new SocialConnectorError(
        403,
        "send_gate_required",
        "OutboundSendGate is required before publishing social posts",
      );
    }

    const validation = this.validatePost(input.preview.bodyPreview);
    if (!validation.valid) {
      const issue = validation.issues[0];
      throw new SocialConnectorError(
        400,
        issue?.code ?? "social_content_validation_failed",
        issue?.message ?? "Social post failed platform content validator",
      );
    }

    const res = await this.config.sendGate.executeApprovedSend(
      { ...input, actionClass: "write_external" },
      async (preview) => {
        if (this.config.kind === "x") {
          const response = await this.transport({
            url: `${this.apiBaseUrl}/tweets`,
            method: "POST",
            headers: {
              "content-type": "application/json",
              authorization: `Bearer ${this.config.accessToken}`,
            },
            body: JSON.stringify({ text: preview.bodyPreview }),
          });
          const parsed = response.bodyText
            ? (JSON.parse(response.bodyText) as Record<string, unknown>)
            : {};
          const data = parsed.data as Record<string, unknown> | undefined;
          if (!response.ok || typeof data?.id !== "string") {
            throw new SocialConnectorError(
              502,
              "x_publish_failed",
              sanitizeSecretError(`X publish failed (${response.status})`, [
                this.config.accessToken,
              ]),
            );
          }
          return { externalId: data.id };
        }

        if (this.config.kind === "threads") {
          const createRes = await this.transport({
            url: `${this.apiBaseUrl}/me/threads`,
            method: "POST",
            headers: {
              "content-type": "application/json",
              authorization: `Bearer ${this.config.accessToken}`,
            },
            body: JSON.stringify({
              media_type: "TEXT",
              text: preview.bodyPreview,
            }),
          });
          const createParsed = createRes.bodyText
            ? (JSON.parse(createRes.bodyText) as Record<string, unknown>)
            : {};
          const creationId = typeof createParsed.id === "string" ? createParsed.id : null;
          if (!createRes.ok || !creationId) {
            throw new SocialConnectorError(
              502,
              "threads_publish_failed",
              sanitizeSecretError(`Threads container create failed (${createRes.status})`, [
                this.config.accessToken,
              ]),
            );
          }
          const pubRes = await this.transport({
            url: `${this.apiBaseUrl}/me/threads_publish`,
            method: "POST",
            headers: {
              "content-type": "application/json",
              authorization: `Bearer ${this.config.accessToken}`,
            },
            body: JSON.stringify({ creation_id: creationId }),
          });
          const pubParsed = pubRes.bodyText
            ? (JSON.parse(pubRes.bodyText) as Record<string, unknown>)
            : {};
          if (!pubRes.ok || typeof pubParsed.id !== "string") {
            throw new SocialConnectorError(
              502,
              "threads_publish_failed",
              sanitizeSecretError(`Threads publish failed (${pubRes.status})`, [
                this.config.accessToken,
              ]),
            );
          }
          return { externalId: pubParsed.id };
        }

        const response = await this.transport({
          url: `${this.apiBaseUrl}/posts`,
          method: "POST",
          headers: {
            "content-type": "application/json",
            authorization: `Bearer ${this.config.accessToken}`,
            "linkedin-version": "202405",
          },
          body: JSON.stringify({
            author: this.config.authorUrn ?? `urn:li:person:${this.config.accountLabel}`,
            commentary: preview.bodyPreview,
            visibility: "PUBLIC",
            distribution: { feedDistribution: "MAIN_FEED" },
            lifecycleState: "PUBLISHED",
          }),
        });
        if (!response.ok) {
          throw new SocialConnectorError(
            502,
            "linkedin_publish_failed",
            sanitizeSecretError(`LinkedIn publish failed (${response.status})`, [
              this.config.accessToken,
            ]),
          );
        }
        const parsed = response.bodyText
          ? (JSON.parse(response.bodyText) as Record<string, unknown>)
          : {};
        const postId = typeof parsed.id === "string" ? parsed.id : `li_${Date.now()}`;
        return { externalId: postId };
      },
    );

    return {
      postId: res.delivery.externalId ?? res.effectId,
      approvalId: res.approvalId,
      effectId: res.effectId,
    };
  }
}
