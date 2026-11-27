import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConnectorStore } from "../src/channels/connector-store";
import { ConnectorRuntimeGate } from "../src/channels/runtime-gate";
import {
  ConnectorOAuthFlowManager,
  defaultOAuthConnectorLabel,
  listConfiguredOAuthProviders,
  OAuthFlowError,
  parseGoogleOAuthCredentialsJson,
  resolveConfiguredOAuthApp,
  resolveEffectiveOAuthCredentials,
} from "../src/connectors/oauth-flow";
import { openDatabase } from "../src/db/client";
import { createConnectorsRoutes } from "../src/routes/connectors";
import { ConnectorSecretVault } from "../src/security/connector-vault";

const tempDirs: string[] = [];
const cleanups: Array<() => Promise<void> | void> = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(async () => {
  while (cleanups.length > 0) {
    await cleanups.pop()?.();
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

describe("OAuth simplified UX helpers & /api/connectors loopback flow", () => {
  it("parses Google credentials.json for installed, web, and rejects malformed inputs", () => {
    const installed = parseGoogleOAuthCredentialsJson(
      JSON.stringify({
        installed: {
          client_id: "12345-inst.apps.googleusercontent.com",
          client_secret: "GOCSPX-inst-secret",
          project_id: "agentflow-demo",
          redirect_uris: ["http://localhost"],
        },
      }),
    );
    expect(installed).toEqual({
      clientId: "12345-inst.apps.googleusercontent.com",
      clientSecret: "GOCSPX-inst-secret",
      projectId: "agentflow-demo",
      redirectUris: ["http://localhost"],
    });

    const web = parseGoogleOAuthCredentialsJson(
      JSON.stringify({
        web: {
          client_id: "99999-web.apps.googleusercontent.com",
        },
      }),
    );
    expect(web).toEqual({
      clientId: "99999-web.apps.googleusercontent.com",
    });

    expect(() => parseGoogleOAuthCredentialsJson("{broken-json")).toThrowError(OAuthFlowError);
    expect(() => parseGoogleOAuthCredentialsJson(JSON.stringify({ installed: {} }))).toThrowError(
      OAuthFlowError,
    );
    expect(() =>
      parseGoogleOAuthCredentialsJson(JSON.stringify({ web: { client_id: "abc" } })),
    ).toThrowError(OAuthFlowError);
  });

  it("resolves env-configured OAuth providers and enforces fail-fast when unconfigured", () => {
    const env = {
      AGENTFLOW_GOOGLE_OAUTH_CLIENT_ID: "google-env-client-id",
      AGENTFLOW_GOOGLE_OAUTH_CLIENT_SECRET: "google-env-secret",
      AGENTFLOW_X_OAUTH_CLIENT_ID: "x-env-client-id",
      AGENTFLOW_LINKEDIN_OAUTH_CLIENT_ID: "  ",
    };

    expect(listConfiguredOAuthProviders(env)).toEqual(["gmail", "x"]);
    expect(resolveConfiguredOAuthApp("gmail", env)).toEqual({
      clientId: "google-env-client-id",
      clientSecret: "google-env-secret",
    });
    expect(resolveConfiguredOAuthApp("threads", env)).toBeNull();
    expect(resolveConfiguredOAuthApp("linkedin", env)).toBeNull();

    expect(resolveEffectiveOAuthCredentials("gmail", {}, env)).toEqual({
      clientId: "google-env-client-id",
      clientSecret: "google-env-secret",
      source: "env",
    });
    expect(
      resolveEffectiveOAuthCredentials("gmail", { clientId: "override-client-id" }, env),
    ).toEqual({
      clientId: "override-client-id",
      source: "request",
    });
    expect(() => resolveEffectiveOAuthCredentials("threads", {}, env)).toThrowError(
      expect.objectContaining({ status: 400, code: "oauth_client_id_required" }),
    );
    expect(defaultOAuthConnectorLabel("gmail")).toBe("Gmail 연결");
  });

  it("supports 1-click env-configured loopback OAuth end-to-end without manual clientId or code paste", async () => {
    const homeDir = makeTempDir("af-oauth-1click-");
    const opened = openDatabase(join(homeDir, "state.sqlite"));
    cleanups.push(() => opened.close());

    const vault = new ConnectorSecretVault({ homeDir });
    const store = new ConnectorStore(opened.client);
    const gate = new ConnectorRuntimeGate({ db: opened.client, getHostMode: () => "normal" });
    const tokenRequests: string[] = [];
    const oauthManager = new ConnectorOAuthFlowManager({
      transport: vi.fn(async (req) => {
        tokenRequests.push(req.body ?? "");
        return {
          ok: true,
          status: 200,
          bodyText: JSON.stringify({
            access_token: "ya29.super-secret-loopback-token",
            refresh_token: "1//super-secret-refresh-token",
            expires_in: 3600,
            token_type: "Bearer",
          }),
        };
      }),
    });
    cleanups.push(() => oauthManager.dispose());

    const routes = createConnectorsRoutes({
      db: opened.client,
      vault,
      store,
      runtimeGate: gate,
      oauthManager,
      env: {
        AGENTFLOW_GOOGLE_OAUTH_CLIENT_ID: "env-google-client-1234",
        AGENTFLOW_GOOGLE_OAUTH_CLIENT_SECRET: "env-google-secret-5678",
      },
    });
    const localEnv = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };

    const listBefore = await routes.request("/", { method: "GET" }, localEnv);
    expect(listBefore.status).toBe(200);
    const listBeforeBody = (await listBefore.json()) as {
      oauthConfiguredProviders: string[];
    };
    expect(listBeforeBody.oauthConfiguredProviders).toEqual(["gmail"]);

    const missingThreads = await routes.request(
      "/threads-primary/oauth/start",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "threads", mode: "loopback" }),
      },
      localEnv,
    );
    expect(missingThreads.status).toBe(400);

    const startRes = await routes.request(
      "/gmail-primary/oauth/start",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ kind: "gmail", mode: "loopback" }),
      },
      localEnv,
    );
    expect(startRes.status).toBe(201);
    const started = (await startRes.json()) as {
      state: string;
      authorizeUrl: string;
      redirectUri: string;
      mode: string;
    };
    expect(started.mode).toBe("loopback");
    expect(started.authorizeUrl).toContain("client_id=env-google-client-1234");
    expect(started.redirectUri).toMatch(/^http:\/\/127\.0\.0\.1:\d+\/oauth\/callback$/);

    const callbackRes = await fetch(
      `${started.redirectUri}?state=${encodeURIComponent(started.state)}&code=google-auth-code-999`,
    );
    expect(callbackRes.status).toBe(200);
    const callbackHtml = await callbackRes.text();
    expect(callbackHtml).toContain("AgentFlow 연결 완료");
    expect(tokenRequests[0]).toContain("client_id=env-google-client-1234");
    expect(tokenRequests[0]).toContain("client_secret=env-google-secret-5678");

    const listAfter = await routes.request("/", { method: "GET" }, localEnv);
    expect(listAfter.status).toBe(200);
    const rawAfterText = await listAfter.text();
    expect(rawAfterText).not.toContain("ya29.super-secret-loopback-token");
    expect(rawAfterText).not.toContain("env-google-secret-5678");

    const parsedAfter = JSON.parse(rawAfterText) as {
      connectors: Array<{
        id: string;
        label: string;
        state: string;
        hasCredentials: boolean;
      }>;
    };
    const gmailRecord = parsedAfter.connectors.find((c) => c.id === "gmail-primary");
    expect(gmailRecord).toMatchObject({
      id: "gmail-primary",
      label: "Gmail 연결",
      state: "connected",
      hasCredentials: true,
    });

    const storedRecord = store.getConnector("gmail-primary");
    expect(storedRecord?.vaultRef).toBeTruthy();
    const decrypted = await vault.getJson<{ accessToken: string; refreshToken: string }>(
      storedRecord?.vaultRef ?? "",
    );
    expect(decrypted?.accessToken).toBe("ya29.super-secret-loopback-token");
    expect(decrypted?.refreshToken).toBe("1//super-secret-refresh-token");
  });
});
