import {
  AfCheckCompositionResponse,
  AfCompositionListResponse,
  AfDeleteCompositionResponse,
  AfReviewMutationResponse,
  AfReviewStatusResponse,
  AfSaveCompositionResponse,
  AgentConfigCliDiff,
  AgentConfigDeleteResponse,
  AgentConfigDiff,
  AgentConfigFileContent,
  type AgentConfigFileLocator,
  AgentConfigListResponse,
  AgentConfigWriteResponse,
  AgentSkillListResponse,
  BrowserNavigateResponse,
  BrowserOpenResponse,
  BrowserTabResponse,
  DevServersResponse,
  HookListResponse,
  ImageEnginesResponse,
  ImageTestResponse,
  LoadedAgentConfig,
  LocalSttStatus,
  McpCustomInstallRequest,
  McpCustomPreviewTestRequest,
  McpMarketplaceCatalogResponse,
  McpMarketplaceInstallEnvelope,
  McpMarketplaceInstallsResponse,
  McpMarketplacePreviewResponse,
  McpMarketplaceRemoteRefreshResponse,
  McpMarketplaceTestInstallEnvelope,
  McpMarketplaceUninstallResponse,
  McpOAuthTokenRequest,
  McpOAuthTokenResponse,
  McpServerListResponse,
  McpServerTestResult,
  McpServerWriteResponse,
  SecretsStatus,
  SttQuery,
  SttResponse,
  VoiceListResponse,
} from "@codeden/contracts";
import { z } from "zod";
import { openBrowserSocket } from "./browser-channel";
import type {
  AfCompositionsApi,
  AgentConfigApi,
  BrowserApi,
  ImagesApi,
  McpMarketplaceApi,
  SecretsApi,
  VoiceApi,
} from "./feature-apis";
import type { Fetcher } from "./http";

const enc = encodeURIComponent;

/** Query string from defined values only. */
export function qs(values: Record<string, string | number | boolean | null | undefined>): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(values)) {
    if (value === undefined || value === null || value === false) continue;
    params.set(key, value === true ? "1" : String(value));
  }
  return params.size ? `?${params}` : "";
}

const locatorQs = (l: AgentConfigFileLocator, extra: Record<string, string | undefined> = {}) =>
  qs({ root: l.root, projectId: l.projectId, path: l.path, ...extra });

/** `/api/sessions/:id/browser/*`, `/api/browser/dev-servers` and the `/ws/browser` socket. */
export function httpBrowserApi(http: Fetcher, wsBase: string): BrowserApi {
  const { get, post, call } = http;
  const base = (id: string) => `/sessions/${enc(id)}/browser`;
  return {
    openChannel: (sessionId, opts) => openBrowserSocket(wsBase, sessionId, opts),
    open: (id, url, native) =>
      post(`${base(id)}/open`, { url, native }, (v) => BrowserOpenResponse.parse(v)),
    async close(id) {
      await post(`${base(id)}/close`);
    },
    newTab: (id, url) => post(`${base(id)}/tabs`, { url }, (v) => BrowserTabResponse.parse(v)),
    async closeTab(id, tabId) {
      await call("DELETE", `${base(id)}/tabs/${enc(tabId)}`);
    },
    async activateTab(id, tabId) {
      await post(`${base(id)}/tabs/${enc(tabId)}/activate`);
    },
    navigate: (id, url, tabId) =>
      post(`${base(id)}/navigate`, { url, tabId }, (v) => BrowserNavigateResponse.parse(v)),
    history: (id, action, tabId) => post(`${base(id)}/history`, { action, tabId }),
    openDevServer: (id, port, path) =>
      post(`${base(id)}/dev-server`, { port, path }, (v) => BrowserTabResponse.parse(v)),
    devServers: (probe) =>
      get(`/browser/dev-servers${qs({ probe: probe?.join(",") })}`, (v) =>
        DevServersResponse.parse(v),
      ),
  };
}

const AgentConfigSyncCliRequestSchema = z.strictObject({
  targets: z.array(z.string()).nullish(),
});

const AgentConfigSyncCliResponseSchema = z.object({
  ok: z.boolean(),
  outcomes: z.array(
    z.object({
      root: z.string(),
      path: z.string(),
      status: z.string(),
      reason: z.string().optional(),
      backupPath: z.string().optional(),
    }),
  ),
});

export function httpAgentConfigApi(http: Fetcher): AgentConfigApi {
  const { get, post, call } = http;
  return {
    list: (q) => get(`/agent-config/files${qs(q)}`, (v) => AgentConfigListResponse.parse(v)),
    read: (l) => get(`/agent-config/file${locatorQs(l)}`, (v) => AgentConfigFileContent.parse(v)),
    write: (req, opts) =>
      call(opts?.create ? "POST" : "PUT", "/agent-config/file", req, (v) =>
        AgentConfigWriteResponse.parse(v),
      ),
    remove: (l, opts) =>
      call(
        "DELETE",
        `/agent-config/file${locatorQs(l, { folder: opts?.folder ? "1" : undefined })}`,
        undefined,
        (v) => AgentConfigDeleteResponse.parse(v),
      ),
    diff: (req) => post("/agent-config/diff", req, (v) => AgentConfigDiff.parse(v)),
    listMcp: (projectId) =>
      get(`/agent-config/mcp${qs({ projectId })}`, (v) => McpServerListResponse.parse(v)),
    upsertMcp: (req) =>
      call("PUT", "/agent-config/mcp", req, (v) => McpServerWriteResponse.parse(v)),
    removeMcp: (t) =>
      call(
        "DELETE",
        `/agent-config/mcp${qs({ provider: t.provider, scope: t.scope, projectId: t.projectId, name: t.name })}`,
        undefined,
        (v) => McpServerWriteResponse.parse(v),
      ),
    diffMcp: (req) => post("/agent-config/mcp/diff", req, (v) => AgentConfigDiff.parse(v)),
    testMcp: (req) => post("/agent-config/mcp/test", req, (v) => McpServerTestResult.parse(v)),
    listHooks: (projectId) =>
      get(`/agent-config/hooks${qs({ projectId })}`, (v) => HookListResponse.parse(v)),
    listSkills: (projectId) =>
      get(`/agent-config/skills${qs({ projectId })}`, (v) => AgentSkillListResponse.parse(v)),
    loaded: (id) =>
      get(`/sessions/${enc(id)}/agent-config/loaded`, (v) => LoadedAgentConfig.parse(v)),
    cliDiff: () => get("/agent-config/diff", (v) => AgentConfigCliDiff.parse(v)),
    syncCli: (req) => {
      const validated = AgentConfigSyncCliRequestSchema.parse(req ?? {});
      return post("/agent-config/sync-cli", validated, (v) =>
        AgentConfigSyncCliResponseSchema.parse(v),
      );
    },
  };
}

export function httpMcpMarketplaceApi(http: Fetcher): McpMarketplaceApi {
  return {
    catalog: () =>
      http.get("/mcp-marketplace/catalog", (v) => McpMarketplaceCatalogResponse.parse(v)),
    installs: () =>
      http.get("/mcp-marketplace/installs", (v) => McpMarketplaceInstallsResponse.parse(v)),
    preview: (req) =>
      http.post("/mcp-marketplace/preview", req, (v) => McpMarketplacePreviewResponse.parse(v)),
    previewTest: (req) =>
      http.post("/mcp-marketplace/preview-test", req, (v) => McpServerTestResult.parse(v)),
    install: (req) =>
      http.post("/mcp-marketplace/install", req, (v) => McpMarketplaceInstallEnvelope.parse(v)),
    testInstall: (installId) =>
      http.post(`/mcp-marketplace/installs/${enc(installId)}/test`, {}, (v) =>
        McpMarketplaceTestInstallEnvelope.parse(v),
      ),
    toggleInstall: (installId, patch) =>
      http.call("PATCH", `/mcp-marketplace/installs/${enc(installId)}`, patch, (v) =>
        McpMarketplaceInstallEnvelope.parse(v),
      ),
    uninstall: async (installId) => {
      const res = await http.call(
        "DELETE",
        `/mcp-marketplace/installs/${enc(installId)}`,
        undefined,
        (v) => McpMarketplaceUninstallResponse.parse(v),
      );
      return {
        uninstalled: true as const,
        installId: "installId" in res && res.installId ? res.installId : installId,
      };
    },
    refreshRemote: (req) =>
      http.post("/mcp-marketplace/refresh-remote", req, (v) =>
        McpMarketplaceRemoteRefreshResponse.parse(v),
      ),
    testCustom: (req) =>
      http.post("/mcp-marketplace/preview-test", McpCustomPreviewTestRequest.parse(req), (v) =>
        McpServerTestResult.parse(v),
      ),
    installCustom: (req) =>
      http.post("/mcp-marketplace/install", McpCustomInstallRequest.parse(req), (v) =>
        McpMarketplaceInstallEnvelope.parse(v),
      ),
    saveOAuthToken: (installId, req) =>
      http.post(
        `/mcp-marketplace/installs/${enc(installId)}/oauth/token`,
        McpOAuthTokenRequest.parse(req),
        (v) => McpOAuthTokenResponse.parse(v),
      ),
    refreshOAuthToken: async (installId) => {
      await http.post(`/mcp-marketplace/installs/${enc(installId)}/oauth/refresh`, {}, () => null);
    },
  };
}

/** `/api/images/*`. */
export function httpImagesApi(http: Fetcher): ImagesApi {
  return {
    engines: (projectId) =>
      http.get(`/images/engines${qs({ projectId })}`, (v) => ImageEnginesResponse.parse(v)),
    test: (req) => http.post("/images/test", req, (v) => ImageTestResponse.parse(v)),
  };
}

/** `/api/voice/voices`, `/api/tts`, `/api/stt`. */
export function httpVoiceApi(http: Fetcher): VoiceApi {
  return {
    voices: () => http.get("/voice/voices", (v) => VoiceListResponse.parse(v)),
    async tts(req, signal) {
      const res = await http.raw("POST", "/tts", {
        body: JSON.stringify(req),
        signal,
        contentType: "application/json",
      });
      return res.blob();
    },
    async stt(audio, query, signal) {
      const parsedQuery = SttQuery.parse(query);
      const res = await http.raw("POST", `/stt${qs(parsedQuery)}`, {
        body: audio,
        signal,
        contentType: audio.type || "audio/webm",
      });
      return SttResponse.parse(await res.json());
    },
    localStatus: () => http.get("/voice/local", (v) => LocalSttStatus.parse(v)),
    downloadLocalModel: (id) =>
      http.post(`/voice/local/models/${enc(id)}/download`, undefined, (v) =>
        LocalSttStatus.parse(v),
      ),
    deleteLocalModel: (id) =>
      http.call("DELETE", `/voice/local/models/${enc(id)}`, undefined, (v) =>
        LocalSttStatus.parse(v),
      ),
  };
}

/** `/api/secrets`. */
export function httpSecretsApi(http: Fetcher): SecretsApi {
  return {
    status: () => http.get("/secrets", (v) => SecretsStatus.parse(v)),
    async set(key, value) {
      await http.call("PUT", `/secrets/${enc(key)}`, { value });
    },
    async remove(key) {
      await http.call("DELETE", `/secrets/${enc(key)}`);
    },
  };
}

export function httpAfCompositionsApi(http: Fetcher): AfCompositionsApi {
  return {
    listAfCompositions: (projectId) =>
      http.get(`/af/compositions${qs({ project: projectId })}`, (v) =>
        AfCompositionListResponse.parse(v),
      ),
    checkAfComposition: (projectId, yaml) =>
      http.post("/af/compositions/check", { project: projectId, yaml }, (v) =>
        AfCheckCompositionResponse.parse(v),
      ),
    saveAfComposition: (projectId, id, body) =>
      http.call(
        "PUT",
        `/af/compositions/${enc(id)}`,
        {
          project: projectId,
          yaml: body.yaml,
          ...(body.expectedSha256 !== undefined ? { expectedSha256: body.expectedSha256 } : {}),
        },
        (v) => AfSaveCompositionResponse.parse(v),
      ),
    deleteAfComposition: (projectId, id) =>
      http.call(
        "DELETE",
        `/af/compositions/${enc(id)}${qs({ project: projectId })}`,
        undefined,
        (v) => AfDeleteCompositionResponse.parse(v),
      ),
    getAfReviewStatus: (projectId, opts) =>
      http.get(
        `/af/review/status${qs({ projectId, refresh: opts?.refresh ? 1 : undefined })}`,
        (v) => AfReviewStatusResponse.parse(v),
      ),
    updateAfReviewConfig: (req) =>
      http.call("PUT", "/af/review/config", req, (v) => AfReviewMutationResponse.parse(v)),
    setAfReviewFloor: (req) =>
      http.post("/af/review/floor", req, (v) => AfReviewMutationResponse.parse(v)),
  };
}
