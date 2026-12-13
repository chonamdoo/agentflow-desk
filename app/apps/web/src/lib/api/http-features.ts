import {
  AfCheckCompositionResponse,
  AfCompositionDetailResponse,
  AfCompositionListResponse,
  AfDeleteCompositionResponse,
  AfReviewMutationResponse,
  AfReviewStatusResponse,
  AfSaveCompositionResponse,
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
  BrowserTabsResponse,
  DevServersResponse,
  HookListResponse,
  ImageEnginesResponse,
  ImageTestResponse,
  LoadedAgentConfig,
  LocalSttStatus,
  McpMarketplaceCatalogResponse,
  McpMarketplaceInstallEnvelope,
  McpMarketplaceInstallsResponse,
  McpMarketplacePreviewResponse,
  McpMarketplaceRemoteRefreshResponse,
  McpMarketplaceTestInstallEnvelope,
  McpMarketplaceUninstallResponse,
  McpServerDeleteWireResponse,
  type McpServerEntry,
  type McpServerListResponse,
  McpServerListWireResponse,
  type McpServerTarget,
  McpServerTestResult,
  McpServerWriteResponse,
  McpStoredConfigDocument,
  SecretsStatus,
  SttResponse,
  VoiceListResponse,
} from "@codeden/contracts";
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
    tabs: (id) => get(`${base(id)}/tabs`, (v) => BrowserTabsResponse.parse(v)),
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
    async viewport(id, width, height) {
      await post(`${base(id)}/viewport`, { width, height });
    },
    openDevServer: (id, port, path) =>
      post(`${base(id)}/dev-server`, { port, path }, (v) => BrowserTabResponse.parse(v)),
    devServers: (probe) =>
      get(`/browser/dev-servers${qs({ probe: probe?.join(",") })}`, (v) =>
        DevServersResponse.parse(v),
      ),
  };
}

const STORED_MCP_FILE = "agent-config-mcp.json";

function mcpEntryIdentity(target: {
  provider: string;
  scope: string;
  projectId?: string | null;
  name: string;
}): string {
  const pid = target.scope === "user" ? "" : (target.projectId ?? "");
  return `${target.provider}:${target.scope}:${pid}:${target.name}`;
}

function normalizeStoredMcpEntries(doc: McpStoredConfigDocument): McpServerEntry[] {
  const out: McpServerEntry[] = [];
  const seenNames = new Set<string>();
  const seenKeys = new Set<string>();
  for (const entry of doc.entries ?? []) {
    const key = mcpEntryIdentity(entry);
    if (seenKeys.has(key)) continue;
    seenKeys.add(key);
    seenNames.add(entry.name);
    out.push(entry);
  }
  for (const [name, spec] of Object.entries(doc.servers)) {
    if (seenNames.has(name)) continue;
    out.push({
      provider: "claude",
      scope: "user",
      name,
      spec,
      file: STORED_MCP_FILE,
      projectId: null,
    });
  }
  return out;
}

function filterMcpEntriesByProject(
  entries: readonly McpServerEntry[],
  projectId: string | null | undefined,
): McpServerEntry[] {
  const activeProjectId = projectId ?? null;
  return entries.filter(
    (entry) =>
      entry.scope === "user" || (activeProjectId !== null && entry.projectId === activeProjectId),
  );
}

function buildStoredMcpDocument(entries: readonly McpServerEntry[]): McpStoredConfigDocument {
  const servers: Record<string, McpServerEntry["spec"]> = {};
  for (const entry of entries) {
    servers[entry.name] = entry.spec;
  }
  return { servers, entries: [...entries] };
}

function mcpTargetProjectId(target: McpServerTarget): string | null {
  return target.scope === "user" ? null : (target.projectId ?? null);
}

function isMcpServerListResponse(wire: McpServerListWireResponse): wire is McpServerListResponse {
  return Array.isArray(wire.servers);
}

export function httpAgentConfigApi(http: Fetcher): AgentConfigApi {
  const { get, post, call } = http;
  const readMcpWire = (projectId: string | null | undefined) =>
    get(`/agent-config/mcp${qs({ projectId })}`, (v) => McpServerListWireResponse.parse(v));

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
    listMcp: async (projectId) => {
      const wire = await readMcpWire(projectId);
      if (isMcpServerListResponse(wire)) {
        return { servers: wire.servers };
      }
      return { servers: filterMcpEntriesByProject(normalizeStoredMcpEntries(wire), projectId) };
    },
    upsertMcp: async (req) => {
      const current = await readMcpWire(req.projectId ?? null);
      if (isMcpServerListResponse(current)) {
        return call("PUT", "/agent-config/mcp", req, (v) => McpServerWriteResponse.parse(v));
      }
      const existing = normalizeStoredMcpEntries(current);
      const nextEntry: McpServerEntry = {
        provider: req.provider,
        scope: req.scope,
        name: req.name,
        spec: req.spec,
        file: STORED_MCP_FILE,
        projectId: mcpTargetProjectId(req),
      };
      const key = mcpEntryIdentity(nextEntry);
      const nextEntries = existing.some((e) => mcpEntryIdentity(e) === key)
        ? existing.map((e) => (mcpEntryIdentity(e) === key ? nextEntry : e))
        : [...existing, nextEntry];
      const nextDoc = buildStoredMcpDocument(nextEntries);
      await call("PUT", "/agent-config/mcp", nextDoc, (v) => McpStoredConfigDocument.parse(v));
      return {
        file: STORED_MCP_FILE,
        backupPath: null,
        servers: filterMcpEntriesByProject(nextEntries, req.projectId ?? null),
      };
    },
    removeMcp: async (t) => {
      const current = await readMcpWire(t.projectId ?? null);
      if (isMcpServerListResponse(current)) {
        return call(
          "DELETE",
          `/agent-config/mcp${qs({ provider: t.provider, scope: t.scope, projectId: t.projectId, name: t.name })}`,
          undefined,
          (v) => McpServerWriteResponse.parse(v),
        );
      }
      const key = mcpEntryIdentity({
        provider: t.provider,
        scope: t.scope,
        projectId: mcpTargetProjectId(t),
        name: t.name,
      });
      const nextEntries = normalizeStoredMcpEntries(current).filter(
        (e) => mcpEntryIdentity(e) !== key,
      );
      if (nextEntries.length === 0) {
        await call(
          "DELETE",
          `/agent-config/mcp${qs({ provider: t.provider, scope: t.scope, projectId: t.projectId, name: t.name })}`,
          undefined,
          (v) => McpServerDeleteWireResponse.parse(v),
        );
      } else {
        await call("PUT", "/agent-config/mcp", buildStoredMcpDocument(nextEntries), (v) =>
          McpStoredConfigDocument.parse(v),
        );
      }
      return {
        file: STORED_MCP_FILE,
        backupPath: null,
        servers: filterMcpEntriesByProject(nextEntries, t.projectId ?? null),
      };
    },
    diffMcp: (req) => post("/agent-config/mcp/diff", req, (v) => AgentConfigDiff.parse(v)),
    testMcp: (req) => post("/agent-config/mcp/test", req, (v) => McpServerTestResult.parse(v)),
    listHooks: (projectId) =>
      get(`/agent-config/hooks${qs({ projectId })}`, (v) => HookListResponse.parse(v)),
    listSkills: (projectId) =>
      get(`/agent-config/skills${qs({ projectId })}`, (v) => AgentSkillListResponse.parse(v)),
    loaded: (id) =>
      get(`/sessions/${enc(id)}/agent-config/loaded`, (v) => LoadedAgentConfig.parse(v)),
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
    async tts(req) {
      const res = await http.raw("POST", "/tts", {
        body: JSON.stringify(req),
        contentType: "application/json",
      });
      return res.blob();
    },
    async stt(audio, query) {
      const res = await http.raw("POST", `/stt${qs(query)}`, {
        body: audio,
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
    getAfComposition: (projectId, id) =>
      http.get(`/af/compositions/${enc(id)}${qs({ project: projectId })}`, (v) =>
        AfCompositionDetailResponse.parse(v),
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
