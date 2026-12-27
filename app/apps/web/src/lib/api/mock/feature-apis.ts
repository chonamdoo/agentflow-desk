import {
  type AgentConfigDiff,
  type AgentConfigFileContent,
  type AgentConfigFileLocator,
  type AnySecretKey,
  type ImageEnginesResponse,
  type McpMarketplaceInstallView,
  type McpServerEntry,
  PROVIDER_SECRET_KEY_RE,
  type ProviderSecretKey,
  type SecretKey,
} from "@codeden/contracts";
import type { CodeDenClient } from "../client";
import type {
  AgentConfigApi,
  ImagesApi,
  McpMarketplaceApi,
  SecretsApi,
  VoiceApi,
} from "../feature-apis";
import { mockBrowserApi } from "./browser";
import { configContents, configFiles, mcpServers } from "./fixtures/config";
import { mockHooksApi } from "./hooks";
import { mockLocalStt } from "./local-stt";
import { mockSkillsApi } from "./skills";
import type { MockWorld } from "./world";

const delay = <T>(value: T, ms = 120): Promise<T> =>
  new Promise((resolve) => setTimeout(() => resolve(structuredClone(value)), ms));

/** A small unified diff: common prefix and suffix lines kept, the middle replaced. */
export function naiveDiff(path: string, before: string, after: string): AgentConfigDiff {
  const a = before === "" ? [] : before.split("\n");
  const b = after === "" ? [] : after.split("\n");
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }
  const removed = a.slice(start, endA);
  const added = b.slice(start, endB);
  const ctx = a.slice(Math.max(0, start - 2), start);
  const header = `@@ -${start + 1},${removed.length} +${start + 1},${added.length} @@`;
  const lines = [
    `--- a/${path}`,
    `+++ b/${path}`,
    header,
    ...ctx.map((l) => ` ${l}`),
    ...removed.map((l) => `-${l}`),
    ...added.map((l) => `+${l}`),
  ];
  const changed = removed.length > 0 || added.length > 0;
  return {
    absolutePath: path,
    exists: before !== "",
    patch: changed ? `${lines.join("\n")}\n` : "",
    additions: added.length,
    deletions: removed.length,
    changed,
  };
}

const key = (l: AgentConfigFileLocator) => `cfg:${l.root}:${l.projectId ?? ""}:${l.path}`;

function mockAgentConfig(world: MockWorld): AgentConfigApi {
  let servers: McpServerEntry[] = structuredClone(mcpServers);
  const hooksApi = mockHooksApi();
  const { skills, ...skillsApi } = mockSkillsApi();
  const content = (l: AgentConfigFileLocator) =>
    world.files.get(key(l)) ?? configContents[l.path] ?? "";
  const read = (l: AgentConfigFileLocator): AgentConfigFileContent => {
    const text = content(l);
    const known = configFiles.find((f) => f.path === l.path && f.root === l.root);
    return {
      ...l,
      absolutePath: known?.absolutePath ?? l.path,
      exists: text !== "" || Boolean(known?.exists),
      content: text,
      sha256: text ? `sha-${text.length}` : null,
    };
  };
  return {
    list: (q) =>
      delay({
        files: configFiles.filter(
          (f) => (!q.provider || f.provider === q.provider) && (!q.kind || f.kind === q.kind),
        ),
        autoMemoryDir: q.projectId
          ? "C:\\Users\\you\\.claude\\projects\\C--Code-storefront\\memory"
          : null,
      }),
    read: (l) => delay(read(l), 80),
    write: (req) => {
      const { content: next, expectedSha256: _sha, ...l } = req;
      const hadFile = content(l) !== "";
      world.files.set(key(l), next);
      return delay(
        { file: read(l), backupPath: hadFile ? `~/.codeden/backups/agent-config/${l.path}` : null },
        200,
      );
    },
    remove: (l) => {
      world.files.set(key(l), "");
      return delay({ deleted: true, backupPath: `~/.codeden/backups/agent-config/${l.path}` });
    },
    diff: (req) => delay(naiveDiff(req.path, content(req), req.content), 100),
    listMcp: () => delay({ servers }),
    upsertMcp: (req) => {
      if (req.provider !== "claude" && req.provider !== "codex") {
        throw new Error(`Nara does not edit ${req.provider} MCP servers`);
      }
      const { spec, ...t } = req;
      servers = servers.filter(
        (s) => !(s.provider === t.provider && s.scope === t.scope && s.name === t.name),
      );
      servers.push({
        ...t,
        provider: req.provider,
        spec,
        file: "mock",
        projectId: t.projectId ?? null,
      });
      return delay({ file: "mock", backupPath: "~/.codeden/backups/agent-config/mock", servers });
    },
    removeMcp: (t) => {
      servers = servers.filter(
        (s) => !(s.provider === t.provider && s.scope === t.scope && s.name === t.name),
      );
      return delay({ file: "mock", backupPath: "~/.codeden/backups/agent-config/mock", servers });
    },
    diffMcp: (req) => {
      const before = servers.find((s) => s.name === req.name && s.provider === req.provider);
      const show = (v: unknown) => (v ? JSON.stringify({ [req.name]: v }, null, 2) : "");
      return delay(naiveDiff("mcp", show(before?.spec), show(req.spec)));
    },
    testMcp: (req) => {
      const spec =
        req.spec ?? servers.find((s) => s.name === req.name && s.provider === req.provider)?.spec;
      // A command or URL containing "fail" shows the failed result.
      const target = spec?.type === "stdio" ? spec.command : (spec?.url ?? "");
      if (!spec || target.includes("fail")) {
        const codexStdio = req.provider === "codex" && spec?.type === "stdio";
        return delay(
          {
            ok: false as const,
            durationMs: 1840,
            stage: "connect" as const,
            error: "MCP error -32000: Connection closed. The server stopped before it answered",
            timedOut: false,
            stderrTail: codexStdio
              ? "Error: GITHUB_TOKEN is not set"
              : "npm error 404 Not Found - GET https://registry.npmjs.org/@acme%2fmcp",
            ...(codexStdio
              ? {
                  note:
                    "Codex starts a stdio server with only a few variables from your environment " +
                    "(PATH, HOME or USERPROFILE, the temp folder and the like), the names listed " +
                    "in its env_vars and its env table. If the server needs another variable, " +
                    "such as a token, add its name to the server's env_vars in ~/.codex/config.toml.",
                }
              : {}),
          },
          900,
        );
      }
      return delay(
        {
          ok: true as const,
          durationMs: 842,
          server: { name: req.name, version: "1.4.0" },
          protocolVersion: "2025-06-18",
          toolCount: 4,
          morePages: false,
          tools: [
            { name: "browser_navigate", description: "Navigate to a URL" },
            { name: "browser_click", description: "Click an element" },
            { name: "browser_snapshot", description: "Accessibility snapshot of the page" },
            { name: "browser_take_screenshot" },
          ],
        },
        900,
      );
    },
    ...hooksApi,
    ...skillsApi,
    cliDiff: () => delay({ changed: false, items: [] }, 80),
    syncCli: () => delay({ ok: true, outcomes: [] }, 80),
    loaded: async (sessionId) => {
      const files = configFiles.filter((f) => f.exists);
      // The storefront project's hooks; the disabled ones (on the shelf) don't run.
      const hooks = await hooksApi.listHooks("p-storefront");
      return delay({
        sessionId,
        provider: "claude",
        cwd: "C:\\Users\\you\\.codeden\\wt\\storefront\\fix-checkout-flake",
        memory: files.filter((f) => f.kind === "memory" || f.kind === "rule"),
        skills: skills().filter((s) => s.file.exists),
        subagents: files.filter((f) => f.kind === "subagent"),
        mcpServers: servers.filter((s) => s.provider !== "codex"),
        hooks: {
          sources: hooks.sources,
          hooks: hooks.hooks.filter((h) => h.enabled),
          disabledBy: null,
        },
      });
    },
  };
}

function mockImages(): ImagesApi {
  const engines: ImageEnginesResponse = {
    engines: [
      {
        id: "codex",
        label: "Codex",
        available: true,
        reason: "Signed in with ChatGPT",
        requiresApiKey: false,
        referenceImages: true,
        exactSize: false,
        defaultModel: "gpt-image-1",
      },
      {
        id: "gemini",
        label: "Gemini",
        available: false,
        reason: "Add a Google AI API key",
        requiresApiKey: true,
        referenceImages: true,
        exactSize: false,
        defaultModel: "gemini-2.5-flash-image",
      },
      {
        id: "openai",
        label: "OpenAI Images",
        available: false,
        reason: "Add an OpenAI API key",
        requiresApiKey: true,
        referenceImages: true,
        exactSize: true,
        defaultModel: "gpt-image-1",
      },
    ],
    active: { engine: "codex" },
    usage: { date: new Date().toISOString().slice(0, 10), total: 3, byProject: {} },
    dailyCap: 50,
  };
  return {
    engines: () => delay(engines),
    test: () =>
      delay(
        {
          ok: true,
          engine: "codex" as const,
          model: "gpt-image-1",
          durationMs: 7200,
          artifact: {
            id: "art-hero",
            kind: "image" as const,
            name: "test.png",
            mediaType: "image/png",
            path: "generated/test.png",
            sizeBytes: 182_000,
            sha256: null,
            projectId: null,
            sessionId: null,
            threadId: null,
            itemId: null,
            createdAt: new Date().toISOString(),
          },
        },
        1200,
      ),
  };
}

function mockVoice(): VoiceApi {
  const local = mockLocalStt();
  return {
    localStatus: () => delay(local.status()),
    downloadLocalModel: (id) => delay(local.download(id)),
    deleteLocalModel: (id) => delay(local.remove(id)),
    voices: () =>
      delay({
        voices: [
          { id: "v-rachel", name: "Rachel", category: "premade" },
          { id: "v-adam", name: "Adam", category: "premade" },
        ],
      }),
    tts: () => delay(new Blob([], { type: "audio/mpeg" })),
    stt: (_audio, query) =>
      delay(
        query.engine === "local"
          ? {
              text: "Run the checkout tests again",
              language: "en",
              engine: "local",
              elapsedMs: 640,
            }
          : { text: "Run the checkout tests again", language: "en", engine: "elevenlabs" },
        600,
      ),
  };
}

function mockSecrets(): SecretsApi {
  const builtInSet = new Set<SecretKey>();
  const providerKeyStates = new Map<ProviderSecretKey, boolean>();
  const isProviderKey = (key: AnySecretKey): key is ProviderSecretKey =>
    PROVIDER_SECRET_KEY_RE.test(key);
  return {
    status: () =>
      delay({
        backend: "memory" as const,
        keys: (
          ["elevenlabs.apiKey", "openai.apiKey", "gemini.apiKey", "anthropic.apiKey"] as const
        ).map((k) => ({ key: k, set: builtInSet.has(k) })),
        providerKeys: [...providerKeyStates.entries()]
          .sort(([a], [b]) => a.localeCompare(b))
          .map(([key, isSet]) => ({ key, set: isSet })),
      }),
    async set(k) {
      if (isProviderKey(k)) {
        providerKeyStates.set(k, true);
        return;
      }
      builtInSet.add(k);
    },
    async remove(k) {
      if (isProviderKey(k)) {
        providerKeyStates.set(k, false);
        return;
      }
      builtInSet.delete(k);
    },
  };
}

function mockMcpMarketplace(): McpMarketplaceApi {
  let installs: McpMarketplaceInstallView[] = [];
  return {
    catalog: () =>
      delay({
        entries: [],
        source: "builtin" as const,
        currentHostKind: "local_mac" as const,
        remoteUpdatedAt: null,
      }),
    installs: () => delay({ installs }),
    preview: (req) =>
      delay({
        intentId: `mcpi-${Date.now()}`,
        intentHash: "0".repeat(64),
        expiresAt: Date.now() + 10 * 60_000,
        catalogId: req.catalogId,
        installId: req.installId ?? req.catalogId,
        pinnedVersion: "mock@1.0.0",
        transport: "stdio" as const,
        hostCompat: "both" as const,
        currentHostKind: "local_mac" as const,
        hostCompatible: true,
        riskTier: "read_only" as const,
        defaultActionClasses: ["read_remote_verified"],
        resolvedSpecWithoutSecrets: { type: "stdio", command: "npx", args: ["-y", req.catalogId] },
        requiredSecrets: [],
        targetProviders: req.targetProviders ?? ["claude"],
        targetBotIds: req.targetBotIds ?? [],
        policyEpoch: 1,
      }),
    previewTest: (req) =>
      delay({
        ok: true as const,
        durationMs: 120,
        server: { name: req.catalogId, version: "1.0.0" },
        protocolVersion: "2025-06-18",
        toolCount: 1,
        morePages: false,
        tools: [{ name: `${req.catalogId}_status`, description: "Check status" }],
      }),
    install: (req) => {
      const created: McpMarketplaceInstallView = {
        installId: req.intentId,
        catalogId: req.intentId,
        name: req.intentId,
        titleKo: req.intentId,
        publisher: "Mock",
        trustTier: "verified_official",
        category: "dev_code",
        transport: "stdio",
        riskTier: "read_only",
        pinnedVersion: "mock@1.0.0",
        enabled: true,
        specWithoutSecrets: { type: "stdio", command: "npx", args: ["-y", req.intentId] },
        vaultRefs: {},
        targetProviders: req.targetProviders ?? ["claude"],
        targetBotIds: req.targetBotIds ?? [],
        toolManifestSha256: null,
        lastTestOk: null,
        lastTestError: null,
        lastToolCount: null,
        discoveredTools: [],
        installedAt: Date.now(),
        updatedAt: Date.now(),
      };
      installs = [created, ...installs.filter((item) => item.installId !== created.installId)];
      return delay({ install: created });
    },
    testInstall: (installId) => {
      const found: McpMarketplaceInstallView = installs.find(
        (item) => item.installId === installId,
      ) ??
        installs[0] ?? {
          installId,
          catalogId: installId,
          name: installId,
          titleKo: installId,
          publisher: "Mock",
          trustTier: "verified_official",
          category: "dev_code",
          transport: "stdio",
          riskTier: "read_only",
          pinnedVersion: "mock@1.0.0",
          enabled: true,
          specWithoutSecrets: { type: "stdio", command: "npx", args: ["-y", installId] },
          vaultRefs: {},
          targetProviders: ["claude"],
          targetBotIds: [],
          toolManifestSha256: null,
          lastTestOk: null,
          lastTestError: null,
          lastToolCount: null,
          discoveredTools: [],
          installedAt: Date.now(),
          updatedAt: Date.now(),
        };
      return delay({
        install: found,
        result: {
          ok: true as const,
          durationMs: 90,
          server: { name: found.name, version: "1.0.0" },
          protocolVersion: "2025-06-18",
          toolCount: 1,
          morePages: false,
          tools: [{ name: "ping" }],
        },
      });
    },
    toggleInstall: (installId, patch) => {
      installs = installs.map((item) =>
        item.installId === installId
          ? {
              ...item,
              enabled: patch.enabled ?? item.enabled,
              targetProviders: patch.targetProviders ?? item.targetProviders,
              targetBotIds: patch.targetBotIds ?? item.targetBotIds,
            }
          : item,
      );
      const updated = installs.find((item) => item.installId === installId);
      if (!updated) {
        return Promise.reject(new Error(`Install not found: ${installId}`));
      }
      return delay({ install: updated });
    },
    uninstall: (installId) => {
      installs = installs.filter((item) => item.installId !== installId);
      return delay({ uninstalled: true as const, installId });
    },
    refreshRemote: () =>
      delay({
        ok: true,
        count: 0,
        source: "builtin" as const,
        updatedAt: Date.now(),
      }),
    testCustom: () =>
      delay({
        ok: true as const,
        durationMs: 90,
        server: { name: "custom", version: "1.0.0" },
        protocolVersion: "2025-06-18",
        toolCount: 1,
        morePages: false,
        tools: [{ name: "ping" }],
      }),
    installCustom: (req) => {
      const created: McpMarketplaceInstallView = {
        installId: req.installId,
        catalogId: req.catalogId,
        name: req.name,
        titleKo: req.name,
        publisher: "Mock",
        trustTier: "community_pinned",
        category: "dev_code",
        transport: req.transport,
        riskTier: "read_only",
        pinnedVersion: req.pinnedVersion,
        enabled: true,
        specWithoutSecrets: req.specWithoutSecrets,
        vaultRefs: {},
        targetProviders: req.targetProviders,
        targetBotIds: req.targetBotIds ?? [],
        toolManifestSha256: null,
        lastTestOk: null,
        lastTestError: null,
        lastToolCount: null,
        discoveredTools: [],
        installedAt: Date.now(),
        updatedAt: Date.now(),
      };
      installs = [created, ...installs.filter((item) => item.installId !== created.installId)];
      return delay({ install: created });
    },
    saveOAuthToken: () => delay({}),
    refreshOAuthToken: () => delay(undefined),
  };
}

type FeatureApis = Pick<
  CodeDenClient,
  "browser" | "agentConfig" | "mcpMarketplace" | "images" | "voice" | "secrets"
>;

/** Browser, agent configuration, images, voice and secrets for the mock client. */
export function mockFeatureApis(world: MockWorld): FeatureApis {
  return {
    browser: mockBrowserApi(),
    agentConfig: mockAgentConfig(world),
    mcpMarketplace: mockMcpMarketplace(),
    images: mockImages(),
    voice: mockVoice(),
    secrets: mockSecrets(),
  };
}
