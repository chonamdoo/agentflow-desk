import { createHash, randomBytes } from "node:crypto";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import type { ExternalConnectorKind } from "@codeden/contracts";
import {
  createDefaultMessengerTransport,
  type MessengerHttpTransport,
  sanitizeSecretError,
} from "../channels/connector-types";

export type OAuthProviderKind = Extract<
  ExternalConnectorKind,
  "gmail" | "x" | "threads" | "linkedin"
>;

const OAUTH_PROVIDER_KINDS: readonly OAuthProviderKind[] = Object.freeze([
  "gmail",
  "x",
  "threads",
  "linkedin",
]);

interface OAuthEnvVarPair {
  readonly clientIdKey: string;
  readonly clientSecretKey: string;
}

const OAUTH_ENV_VAR_MAP: Readonly<Record<OAuthProviderKind, OAuthEnvVarPair>> = Object.freeze({
  gmail: Object.freeze({
    clientIdKey: "AGENTFLOW_GOOGLE_OAUTH_CLIENT_ID",
    clientSecretKey: "AGENTFLOW_GOOGLE_OAUTH_CLIENT_SECRET",
  }),
  x: Object.freeze({
    clientIdKey: "AGENTFLOW_X_OAUTH_CLIENT_ID",
    clientSecretKey: "AGENTFLOW_X_OAUTH_CLIENT_SECRET",
  }),
  threads: Object.freeze({
    clientIdKey: "AGENTFLOW_THREADS_OAUTH_CLIENT_ID",
    clientSecretKey: "AGENTFLOW_THREADS_OAUTH_CLIENT_SECRET",
  }),
  linkedin: Object.freeze({
    clientIdKey: "AGENTFLOW_LINKEDIN_OAUTH_CLIENT_ID",
    clientSecretKey: "AGENTFLOW_LINKEDIN_OAUTH_CLIENT_SECRET",
  }),
});

const DEFAULT_OAUTH_CONNECTOR_LABELS: Readonly<Record<OAuthProviderKind, string>> = Object.freeze({
  gmail: "Gmail 연결",
  x: "X (Twitter) 연결",
  threads: "Threads 연결",
  linkedin: "LinkedIn 연결",
});

export interface OAuthAppCredentials {
  readonly clientId: string;
  readonly clientSecret?: string;
}

export interface ParsedGoogleOAuthCredentials extends OAuthAppCredentials {
  readonly redirectUris?: readonly string[];
  readonly projectId?: string;
}

export function defaultOAuthConnectorLabel(kind: OAuthProviderKind): string {
  return DEFAULT_OAUTH_CONNECTOR_LABELS[kind];
}

export function resolveConfiguredOAuthApp(
  kind: OAuthProviderKind,
  env: Record<string, string | undefined> = process.env,
): OAuthAppCredentials | null {
  const keys = OAUTH_ENV_VAR_MAP[kind];
  const clientId = env[keys.clientIdKey]?.trim() ?? "";
  if (clientId.length < 4) {
    return null;
  }
  const clientSecret = env[keys.clientSecretKey]?.trim() ?? "";
  return {
    clientId,
    ...(clientSecret.length > 0 ? { clientSecret } : {}),
  };
}

export function listConfiguredOAuthProviders(
  env: Record<string, string | undefined> = process.env,
): OAuthProviderKind[] {
  return OAUTH_PROVIDER_KINDS.filter((kind) => resolveConfiguredOAuthApp(kind, env) !== null);
}

export function resolveEffectiveOAuthCredentials(
  kind: OAuthProviderKind,
  input: { readonly clientId?: string; readonly clientSecret?: string },
  env: Record<string, string | undefined> = process.env,
): OAuthAppCredentials & { readonly source: "request" | "env" } {
  const reqClientId = input.clientId?.trim() ?? "";
  if (reqClientId.length >= 4) {
    const reqClientSecret = input.clientSecret?.trim() ?? "";
    return {
      clientId: reqClientId,
      ...(reqClientSecret.length > 0 ? { clientSecret: reqClientSecret } : {}),
      source: "request",
    };
  }
  const envApp = resolveConfiguredOAuthApp(kind, env);
  if (envApp) {
    return {
      ...envApp,
      source: "env",
    };
  }
  throw new OAuthFlowError(
    400,
    "oauth_client_id_required",
    "OAuth Client ID가 필요합니다. credentials.json을 불러오거나 고급 설정에서 Client ID를 입력해 주세요.",
  );
}

export function parseGoogleOAuthCredentialsJson(rawJson: string): ParsedGoogleOAuthCredentials {
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawJson);
  } catch {
    throw new OAuthFlowError(
      400,
      "invalid_credentials_json",
      "올바른 JSON 형식의 credentials.json 파일이 아닙니다.",
    );
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new OAuthFlowError(
      400,
      "invalid_credentials_json",
      "credentials.json 최상위 객체가 올바르지 않습니다.",
    );
  }
  const root = parsed as Record<string, unknown>;
  const sectionCandidate =
    root.installed && typeof root.installed === "object" && !Array.isArray(root.installed)
      ? (root.installed as Record<string, unknown>)
      : root.web && typeof root.web === "object" && !Array.isArray(root.web)
        ? (root.web as Record<string, unknown>)
        : root;

  const clientId =
    typeof sectionCandidate.client_id === "string" ? sectionCandidate.client_id.trim() : "";
  if (clientId.length < 4) {
    throw new OAuthFlowError(
      400,
      "invalid_credentials_json",
      "credentials.json에서 유효한 client_id를 찾을 수 없습니다.",
    );
  }
  const clientSecret =
    typeof sectionCandidate.client_secret === "string" ? sectionCandidate.client_secret.trim() : "";
  const projectId =
    typeof sectionCandidate.project_id === "string" ? sectionCandidate.project_id.trim() : "";
  const redirectUris = Array.isArray(sectionCandidate.redirect_uris)
    ? sectionCandidate.redirect_uris.filter(
        (u): u is string => typeof u === "string" && u.trim().length > 0,
      )
    : undefined;

  return {
    clientId,
    ...(clientSecret.length > 0 ? { clientSecret } : {}),
    ...(projectId.length > 0 ? { projectId } : {}),
    ...(redirectUris && redirectUris.length > 0 ? { redirectUris } : {}),
  };
}

export interface OAuthProviderEndpoints {
  readonly authorizeUrl: string;
  readonly tokenUrl: string;
  readonly defaultScopes: readonly string[];
  readonly optionalSendScopes?: readonly string[];
}

const DEFAULT_OAUTH_ENDPOINTS: Readonly<Record<OAuthProviderKind, OAuthProviderEndpoints>> =
  Object.freeze({
    gmail: Object.freeze({
      authorizeUrl: "https://accounts.google.com/o/oauth2/v2/auth",
      tokenUrl: "https://oauth2.googleapis.com/token",
      defaultScopes: [
        "https://www.googleapis.com/auth/gmail.readonly",
        "https://www.googleapis.com/auth/gmail.compose",
      ],
      optionalSendScopes: ["https://www.googleapis.com/auth/gmail.send"],
    }),
    x: Object.freeze({
      authorizeUrl: "https://twitter.com/i/oauth2/authorize",
      tokenUrl: "https://api.twitter.com/2/oauth2/token",
      defaultScopes: ["tweet.read", "users.read", "offline.access"],
      optionalSendScopes: ["tweet.write"],
    }),
    threads: Object.freeze({
      authorizeUrl: "https://threads.net/oauth/authorize",
      tokenUrl: "https://graph.threads.net/oauth/access_token",
      defaultScopes: ["threads_basic"],
      optionalSendScopes: ["threads_content_publish"],
    }),
    linkedin: Object.freeze({
      authorizeUrl: "https://www.linkedin.com/oauth/v2/authorization",
      tokenUrl: "https://www.linkedin.com/oauth/v2/accessToken",
      defaultScopes: ["openid", "profile"],
      optionalSendScopes: ["w_member_social"],
    }),
  });

export interface OAuthPendingSession {
  readonly state: string;
  readonly connectorId: string;
  readonly kind: OAuthProviderKind;
  readonly clientId: string;
  readonly clientSecret?: string;
  readonly codeVerifier: string;
  readonly redirectUri: string;
  readonly tokenUrl: string;
  readonly scopes: readonly string[];
  readonly mode: "loopback" | "paste_code";
  readonly createdAtMs: number;
  readonly expiresAtMs: number;
}

export interface OAuthTokenSet {
  readonly accessToken: string;
  readonly refreshToken?: string;
  readonly expiresInSec?: number;
  readonly tokenType: string;
  readonly scopes: readonly string[];
  readonly obtainedAt: string;
}

export class OAuthFlowError extends Error {
  constructor(
    readonly status: 400 | 401 | 403 | 404 | 409 | 502,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "OAuthFlowError";
  }
}

const DEFAULT_STATE_TTL_MS = 5 * 60_000;
const MAX_PENDING_SESSIONS = 128;

function generatePkceChallenge(verifier: string): string {
  return createHash("sha256").update(verifier, "utf8").digest("base64url");
}

export class ConnectorOAuthFlowManager {
  private readonly pending = new Map<string, OAuthPendingSession>();
  private readonly loopbackServers = new Map<string, Server>();
  private readonly transport: MessengerHttpTransport;
  private readonly now: () => number;
  private readonly stateTtlMs: number;

  constructor(opts?: {
    readonly transport?: MessengerHttpTransport;
    readonly now?: () => number;
    readonly stateTtlMs?: number;
  }) {
    this.transport = opts?.transport ?? createDefaultMessengerTransport();
    this.now = opts?.now ?? Date.now;
    this.stateTtlMs = opts?.stateTtlMs ?? DEFAULT_STATE_TTL_MS;
  }

  private pruneExpired(): void {
    const nowMs = this.now();
    for (const [state, sess] of this.pending.entries()) {
      if (sess.expiresAtMs <= nowMs) {
        this.pending.delete(state);
        this.closeLoopbackServer(state);
      }
    }
  }

  private closeLoopbackServer(state: string): void {
    const srv = this.loopbackServers.get(state);
    if (!srv) return;
    this.loopbackServers.delete(state);
    try {
      srv.close();
    } catch {
      // ignore close error
    }
  }

  async startPkceFlow(input: {
    readonly connectorId: string;
    readonly kind: OAuthProviderKind;
    readonly clientId: string;
    readonly clientSecret?: string;
    readonly mode: "loopback" | "paste_code";
    readonly scopes?: readonly string[];
    readonly includeSendScope?: boolean;
    readonly authorizeUrl?: string;
    readonly tokenUrl?: string;
    readonly redirectUri?: string;
    readonly onLoopbackCompleted?: (result: {
      readonly state: string;
      readonly ok: boolean;
      readonly tokens?: OAuthTokenSet;
      readonly error?: string;
    }) => Promise<void> | void;
  }): Promise<{
    readonly state: string;
    readonly authorizeUrl: string;
    readonly redirectUri: string;
    readonly expiresAt: string;
    readonly mode: "loopback" | "paste_code";
    readonly scopes: readonly string[];
  }> {
    this.pruneExpired();
    if (this.pending.size >= MAX_PENDING_SESSIONS) {
      throw new OAuthFlowError(409, "oauth_too_many_pending", "Too many pending OAuth flows");
    }

    const defaults = DEFAULT_OAUTH_ENDPOINTS[input.kind];
    const scopes = input.scopes?.length
      ? [...input.scopes]
      : [
          ...defaults.defaultScopes,
          ...(input.includeSendScope ? (defaults.optionalSendScopes ?? []) : []),
        ];

    const state = randomBytes(24).toString("base64url");
    const codeVerifier = randomBytes(32).toString("base64url");
    const codeChallenge = generatePkceChallenge(codeVerifier);

    let redirectUri = input.redirectUri ?? "urn:ietf:wg:oauth:2.0:oob";
    if (input.mode === "loopback" && !input.redirectUri) {
      redirectUri = await this.openLoopbackCallbackServer(state, input.onLoopbackCompleted);
    }

    const authorizeEndpoint = new URL(input.authorizeUrl ?? defaults.authorizeUrl);
    if (authorizeEndpoint.protocol !== "https:") {
      this.closeLoopbackServer(state);
      throw new OAuthFlowError(400, "invalid_oauth_url", "OAuth authorizeUrl must use https");
    }
    authorizeEndpoint.searchParams.set("response_type", "code");
    authorizeEndpoint.searchParams.set("client_id", input.clientId);
    authorizeEndpoint.searchParams.set("redirect_uri", redirectUri);
    authorizeEndpoint.searchParams.set("scope", scopes.join(" "));
    authorizeEndpoint.searchParams.set("state", state);
    authorizeEndpoint.searchParams.set("code_challenge", codeChallenge);
    authorizeEndpoint.searchParams.set("code_challenge_method", "S256");
    if (input.kind === "gmail") {
      authorizeEndpoint.searchParams.set("access_type", "offline");
      authorizeEndpoint.searchParams.set("prompt", "consent");
    }

    const createdAtMs = this.now();
    const expiresAtMs = createdAtMs + this.stateTtlMs;
    const session: OAuthPendingSession = {
      state,
      connectorId: input.connectorId,
      kind: input.kind,
      clientId: input.clientId,
      clientSecret: input.clientSecret,
      codeVerifier,
      redirectUri,
      tokenUrl: input.tokenUrl ?? defaults.tokenUrl,
      scopes,
      mode: input.mode,
      createdAtMs,
      expiresAtMs,
    };
    this.pending.set(state, session);

    return {
      state,
      authorizeUrl: authorizeEndpoint.toString(),
      redirectUri,
      expiresAt: new Date(expiresAtMs).toISOString(),
      mode: input.mode,
      scopes,
    };
  }

  private async openLoopbackCallbackServer(
    expectedState: string,
    onCompleted?: (result: {
      readonly state: string;
      readonly ok: boolean;
      readonly tokens?: OAuthTokenSet;
      readonly error?: string;
    }) => Promise<void> | void,
  ): Promise<string> {
    const server = createServer((req, res) => {
      const reqUrl = new URL(req.url ?? "/", "http://127.0.0.1");
      if (reqUrl.pathname !== "/oauth/callback") {
        res.writeHead(404, { "content-type": "text/plain; charset=utf-8" });
        res.end("Not found");
        return;
      }
      const state = reqUrl.searchParams.get("state") ?? "";
      const code = reqUrl.searchParams.get("code") ?? "";
      const errParam = reqUrl.searchParams.get("error");
      if (!state || state !== expectedState || (!code && !errParam)) {
        res.writeHead(400, { "content-type": "text/plain; charset=utf-8" });
        res.end("Invalid OAuth callback parameters");
        return;
      }
      if (errParam) {
        res.writeHead(400, { "content-type": "text/plain; charset=utf-8" });
        res.end("Authorization rejected");
        this.pending.delete(state);
        this.closeLoopbackServer(state);
        void onCompleted?.({ state, ok: false, error: errParam });
        return;
      }
      void this.completeFlow({ state, code })
        .then(async (result) => {
          await onCompleted?.({ state, ok: true, tokens: result.tokens });
          res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
          res.end(
            '<!doctype html><html lang="ko"><head><meta charset="utf-8"><title>AgentFlow 연결 완료</title></head><body style="font-family:-apple-system,BlinkMacSystemFont,sans-serif;text-align:center;padding:48px 24px"><h2>AgentFlow 연결 완료</h2><p>이 창을 닫고 앱으로 돌아가 주세요.</p></body></html>',
          );
        })
        .catch(async (err: unknown) => {
          res.writeHead(502, { "content-type": "text/plain; charset=utf-8" });
          res.end("Token exchange failed");
          await onCompleted?.({
            state,
            ok: false,
            error: err instanceof Error ? err.message : String(err),
          });
        });
    });

    await new Promise<void>((resolveListen, rejectListen) => {
      server.once("error", rejectListen);
      server.listen(0, "127.0.0.1", () => {
        server.off("error", rejectListen);
        resolveListen();
      });
    });
    const addr = server.address() as AddressInfo;
    this.loopbackServers.set(expectedState, server);
    return `http://127.0.0.1:${addr.port}/oauth/callback`;
  }

  async completeFlow(input: {
    readonly state: string;
    readonly code?: string;
    readonly redirectUrl?: string;
  }): Promise<{ readonly session: OAuthPendingSession; readonly tokens: OAuthTokenSet }> {
    this.pruneExpired();
    const session = this.pending.get(input.state);
    if (!session) {
      throw new OAuthFlowError(404, "oauth_state_not_found", "OAuth state is missing or expired");
    }
    this.pending.delete(input.state);
    this.closeLoopbackServer(input.state);

    let authCode = input.code?.trim() ?? "";
    if (!authCode && input.redirectUrl) {
      const parsed = new URL(input.redirectUrl.trim());
      const urlState = parsed.searchParams.get("state");
      if (urlState && urlState !== session.state) {
        throw new OAuthFlowError(403, "oauth_state_mismatch", "Redirect URL state mismatch");
      }
      authCode = parsed.searchParams.get("code")?.trim() ?? "";
    }
    if (!authCode) {
      throw new OAuthFlowError(400, "missing_oauth_code", "Authorization code is required");
    }

    const params = new URLSearchParams({
      grant_type: "authorization_code",
      code: authCode,
      redirect_uri: session.redirectUri,
      client_id: session.clientId,
      code_verifier: session.codeVerifier,
    });
    if (session.clientSecret) {
      params.set("client_secret", session.clientSecret);
    }

    const response = await this.transport({
      url: session.tokenUrl,
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: params.toString(),
    });
    const parsedBody = response.bodyText
      ? (JSON.parse(response.bodyText) as Record<string, unknown>)
      : {};
    if (!response.ok || typeof parsedBody.access_token !== "string") {
      const errText =
        typeof parsedBody.error_description === "string"
          ? parsedBody.error_description
          : typeof parsedBody.error === "string"
            ? parsedBody.error
            : `Token exchange failed (HTTP ${response.status})`;
      throw new OAuthFlowError(
        502,
        "oauth_token_exchange_failed",
        sanitizeSecretError(errText, [session.clientSecret, authCode]),
      );
    }

    const scopeStr = typeof parsedBody.scope === "string" ? parsedBody.scope : "";
    const tokens: OAuthTokenSet = {
      accessToken: parsedBody.access_token,
      ...(typeof parsedBody.refresh_token === "string"
        ? { refreshToken: parsedBody.refresh_token }
        : {}),
      ...(typeof parsedBody.expires_in === "number" ? { expiresInSec: parsedBody.expires_in } : {}),
      tokenType: typeof parsedBody.token_type === "string" ? parsedBody.token_type : "Bearer",
      scopes: scopeStr.length > 0 ? scopeStr.split(/\s+/) : [...session.scopes],
      obtainedAt: new Date(this.now()).toISOString(),
    };
    return { session, tokens };
  }

  async refreshAccessToken(input: {
    readonly kind: OAuthProviderKind;
    readonly clientId: string;
    readonly clientSecret?: string;
    readonly refreshToken: string;
    readonly tokenUrl?: string;
  }): Promise<OAuthTokenSet> {
    const tokenUrl = input.tokenUrl ?? DEFAULT_OAUTH_ENDPOINTS[input.kind].tokenUrl;
    const params = new URLSearchParams({
      grant_type: "refresh_token",
      refresh_token: input.refreshToken,
      client_id: input.clientId,
    });
    if (input.clientSecret) {
      params.set("client_secret", input.clientSecret);
    }
    const response = await this.transport({
      url: tokenUrl,
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: params.toString(),
    });
    const parsedBody = response.bodyText
      ? (JSON.parse(response.bodyText) as Record<string, unknown>)
      : {};
    if (!response.ok || typeof parsedBody.access_token !== "string") {
      const errText =
        typeof parsedBody.error_description === "string"
          ? parsedBody.error_description
          : typeof parsedBody.error === "string"
            ? parsedBody.error
            : `Token refresh failed (HTTP ${response.status})`;
      throw new OAuthFlowError(
        502,
        "oauth_refresh_failed",
        sanitizeSecretError(errText, [input.clientSecret, input.refreshToken]),
      );
    }
    return {
      accessToken: parsedBody.access_token,
      refreshToken:
        typeof parsedBody.refresh_token === "string"
          ? parsedBody.refresh_token
          : input.refreshToken,
      ...(typeof parsedBody.expires_in === "number" ? { expiresInSec: parsedBody.expires_in } : {}),
      tokenType: typeof parsedBody.token_type === "string" ? parsedBody.token_type : "Bearer",
      scopes:
        typeof parsedBody.scope === "string" && parsedBody.scope.length > 0
          ? parsedBody.scope.split(/\s+/)
          : [],
      obtainedAt: new Date(this.now()).toISOString(),
    };
  }

  dispose(): void {
    for (const state of [...this.loopbackServers.keys()]) {
      this.closeLoopbackServer(state);
    }
    this.pending.clear();
  }
}
