import {
  type ClaudeSdkStatus,
  CODEDEN_VERSION,
  type DiffResult,
  READ_ALOUD_SUMMARY_MAX_CHARS,
  type SetupStatus,
  speechExcerpt,
} from "@codeden/contracts";
import {
  BotMediaStepParamsSchema,
  type ProviderBinding,
  ProviderBindingRequestSchema,
  ProviderBindingSchema,
  validateProviderEndpoint,
} from "@codeden/contracts/bots";
import type { BotRouteStepRecord, CodeDenClient } from "../client";
import { mockCompletionChecksApi } from "../completion-checks-api";
import { mockAuthApi, mockNetworkApi } from "../network-api";
import { providerBindingRequestBody } from "../provider-binding-body";
import { mockUpdatesApi } from "../updates-api";
import { mockTerminal } from "./channels";
import { ciFailureShot, contrastComparison, generatedIllustration } from "./fixtures/images";
import { listDir, setupChecks } from "./fixtures/ops";
import {
  allPaths,
  fileContents,
  fileTree,
  sessionDiffs,
  slashCommands,
} from "./fixtures/workbench";
import type { MockWorld } from "./world";

const delay = <T>(value: T, ms = 120): Promise<T> =>
  new Promise((resolve) => setTimeout(() => resolve(structuredClone(value)), ms));

/** Providers whose (mock) history was hidden in this page load. */
const hiddenHistory = new Set<string>();

/**
 * Open the mock UI with `?mock-update` to see the update banner and Settings > About as a
 * packaged install with a newer release out (read once per page load, so it survives navigation).
 */
const mockUpdate =
  typeof window !== "undefined" && /[?&]mock-update\b/.test(window.location.search);
const [major = 0, minor = 0, patch = 0] = CODEDEN_VERSION.split(".").map((n) => Number(n) || 0);

const artifacts: Record<string, () => string> = {
  "art-ci-shot": ciFailureShot,
  "art-contrast": contrastComparison,
  "art-hero": () => generatedIllustration(1),
};

type WorkbenchApi = Pick<
  CodeDenClient,
  | "getSetupStatus"
  | "getUpdates"
  | "updates"
  | "completionChecks"
  | "network"
  | "auth"
  | "loginCommand"
  | "refreshModels"
  | "getProviderCliUpdate"
  | "triggerProviderCliUpdate"
  | "getProviderHistory"
  | "hideProviderHistory"
  | "getClaudeSdkStatus"
  | "installClaudeSdk"
  | "completeSetup"
  | "listDirectory"
  | "getDiff"
  | "restoreFiles"
  | "gitStatus"
  | "gitCommit"
  | "gitPush"
  | "speechSummary"
  | "listFiles"
  | "readFile"
  | "searchMentions"
  | "listSlashCommands"
  | "searchProjectMentions"
  | "listProjectSlashCommands"
  | "listGlobalSlashCommands"
  | "listProjectChecks"
  | "openTerminal"
  | "artifactUrl"
  | "remoteImageUrl"
  | "listProviderBindings"
  | "upsertProviderBinding"
  | "previewProviderBinding"
  | "previewBotBinding"
  | "switchBotBinding"
  | "listBotRouteSteps"
  | "setBotRouteSteps"
>;

/** Setup, workbench and agent-configuration parts of the mock client. */
export function workbenchApi(world: MockWorld): WorkbenchApi {
  const fixedTools = new Set<string>();
  const providerBindings = new Map<string, ProviderBinding>([
    [
      "default-claude",
      {
        bindingId: "default-claude",
        harness: "claude-code",
        model: "claude-sonnet-4-6",
        authMode: "host_cli_login",
        vaultRef: null,
        endpoint: null,
      },
    ],
  ]);
  const botRouteSteps = new Map<string, BotRouteStepRecord[]>();
  const routeKey = (botId: string, routineKey?: string) => `${botId}\0${routineKey?.trim() ?? ""}`;
  // Claude Code support "installs" over ~2.5s so the setup screen shows its progress.
  let sdkInstallStarted: number | null = null;
  const sdkStatus = (): ClaudeSdkStatus => {
    const elapsed = sdkInstallStarted === null ? -1 : Date.now() - sdkInstallStarted;
    const state = elapsed < 0 ? "missing" : elapsed < 2500 ? "installing" : "ready";
    return {
      state,
      version: "0.3.318",
      source: "deps",
      location: "~/.codeden/deps",
      progress:
        state !== "installing"
          ? null
          : elapsed < 1200
            ? "Downloading @anthropic-ai/claude-agent-sdk@0.3.318 from npm"
            : "Checking the install",
      error: null,
    };
  };

  const mentionHits = (query: string) => {
    const q = query.toLowerCase();
    return allPaths()
      .filter((p) => p.path.toLowerCase().includes(q))
      .sort((a, b) => a.path.length - b.path.length)
      .slice(0, 8);
  };

  const setupStatus = (): SetupStatus => {
    const checks = setupChecks.map((check) =>
      fixedTools.has(check.id)
        ? {
            ...check,
            state: "ok" as const,
            loggedIn: true,
            message: check.version ? `v${check.version} · signed in` : "Signed in",
            fix: null,
          }
        : check,
    );
    const ready = checks.some(
      (c) => world.snapshot.runner.providers.some((p) => p.id === c.id) && c.state === "ok",
    );
    return {
      checkedAt: new Date().toISOString(),
      setupCompleted: false,
      ready,
      checks,
      warnings: [],
    };
  };

  return {
    getSetupStatus: (opts) => delay(setupStatus(), opts?.refresh ? 900 : 400),
    getProviderCliUpdate: (providerId) =>
      delay({
        provider: providerId,
        installed: true,
        currentVersion: "1.0.0",
        latestVersion: null,
        newVersionAvailable: null,
        state: "idle" as const,
        lastUpdate: null,
        afReinstallNeeded: false,
        afReinstallRoots: [],
      }),
    triggerProviderCliUpdate: (providerId) =>
      delay({
        provider: providerId,
        installed: true,
        currentVersion: "1.0.0",
        latestVersion: null,
        newVersionAvailable: null,
        state: "updating" as const,
        lastUpdate: null,
        afReinstallNeeded: false,
        afReinstallRoots: [],
      }),
    getUpdates: () => {
      const mode = world.snapshot.settings.updates.mode;
      const enabled = mode !== "off";
      return delay({
        current: CODEDEN_VERSION,
        latest: enabled ? (mockUpdate ? `${major}.${minor}.${patch + 1}` : CODEDEN_VERSION) : null,
        updateAvailable: enabled && mockUpdate,
        enabled,
        mode,
        checkedAt: new Date().toISOString(),
        error: null,
        command: "npm i -g codeden@latest",
        source: mockUpdate ? ("packaged" as const) : ("source" as const),
        state: "idle" as const,
        target: null,
        progress: null,
        installError: null,
        canRestart: false,
        restartCommand: "pnpm dev",
        installed: [],
        rollbackTo: null,
        canRollback: false,
        warning: null,
      });
    },
    // The fixtures are the provider lists; a refresh finds them unchanged.
    refreshModels: (providerId) => {
      const provider = world.snapshot.runner.providers.find((p) => p.id === providerId);
      const fetchedAt = new Date().toISOString();
      return delay(
        provider
          ? { id: providerId, models: provider.models, status: "live", error: null, fetchedAt }
          : {
              id: providerId,
              models: [],
              status: "failed",
              error: "Unsupported provider",
              fetchedAt,
            },
        700,
      );
    },
    // Three reviewer threads the vendor's app still lists, until they are hidden.
    getProviderHistory: (providerId) =>
      delay(
        {
          providerId,
          recorded: 5,
          entries: hiddenHistory.has(providerId)
            ? []
            : [1, 2, 3].map((n) => ({
                resumeToken: `mock-thread-${n}`,
                preview: `You are the independent reviewer of pull request #${40 + n}.`,
                updatedAt: new Date(Date.now() - n * 3_600_000).toISOString(),
                sessionId: `mock-review-${n}`,
                sessionTitle: `Review PR #${40 + n}`,
              })),
        },
        500,
      ),
    hideProviderHistory: (providerId) => {
      const hidden = hiddenHistory.has(providerId)
        ? []
        : ["mock-thread-1", "mock-thread-2", "mock-thread-3"];
      hiddenHistory.add(providerId);
      return delay({ providerId, hidden, missing: [], failed: [] }, 700);
    },
    updates: mockUpdatesApi(),
    completionChecks: mockCompletionChecksApi(),
    network: mockNetworkApi(),
    auth: mockAuthApi(),
    loginCommand: (tool) => {
      const fromSetup = setupChecks.find((c) => c.id === tool)?.fix?.command;
      const commands: Readonly<Record<string, string>> = {
        claude: "claude auth login",
        agy: "agy acp --login",
        opencode: "opencode auth login",
        cursor: "agent login",
        gh: "gh auth login",
      };
      const command = fromSetup ?? commands[tool];
      if (!command) return Promise.reject(new Error("Unknown tool"));
      fixedTools.add(tool);
      const [bin = tool, ...args] = command.split(" ");
      return delay({ tool, command: bin, args });
    },
    getClaudeSdkStatus: () => delay(sdkStatus(), 120),
    installClaudeSdk: () => {
      sdkInstallStarted ??= Date.now();
      return delay(sdkStatus(), 120);
    },
    completeSetup: () => delay(undefined),
    listDirectory: (path, opts) => delay(listDir(path, opts?.showHidden), 90),

    getDiff: (sessionId, scope) => {
      const files = sessionDiffs[sessionId] ?? [];
      const turns = Object.values(world.transcript(sessionId).turns)
        .filter((t) => t.threadId === world.transcript(sessionId).rootThreadId)
        .map((t, i) => ({ id: t.id, index: i + 1, label: `Turn ${i + 1}`, at: t.startedAt }));
      const scoped =
        scope.kind === "turn" && scope.turnId !== turns[0]?.id ? files.slice(0, 1) : files;
      const result: DiffResult = {
        scope,
        files: scope.kind === "uncommitted" ? [] : scoped,
        turns,
        // A comparison starts from the other session's latest checkpoint, a few minutes old.
        ...(scope.kind === "compare"
          ? {
              against: {
                sessionId: scope.sessionId,
                index: 1,
                at: new Date(Date.now() - 4 * 60_000).toISOString(),
              },
            }
          : {}),
      };
      return delay(result, 150);
    },
    restoreFiles: (_sessionId, req) =>
      delay({ index: req.index ?? 0, restored: req.paths ?? [], deleted: [] }, 300),
    gitStatus: () =>
      delay({
        branch: "codeden/fix-checkout-flake",
        baseBranch: "main",
        ahead: 2,
        behind: 0,
        files: [
          {
            path: "src/checkout/useCart.ts",
            status: "M",
            sessionPath: "src/checkout/useCart.ts",
            projectPath: "src/checkout/useCart.ts",
          },
          {
            path: "tests/e2e/checkout.spec.ts",
            status: "M",
            sessionPath: "tests/e2e/checkout.spec.ts",
            projectPath: "tests/e2e/checkout.spec.ts",
          },
        ],
      }),
    gitCommit: () => delay({ sha: "4f2a91c" }, 400),
    gitPush: () => delay({ remote: "origin", branch: "codeden/fix-checkout-flake" }, 600),
    speechSummary: (text) =>
      delay({
        text: speechExcerpt(text, READ_ALOUD_SUMMARY_MAX_CHARS, 2),
        source: "plain" as const,
      }),
    listFiles: () =>
      delay({
        root: "~/.codeden/wt/storefront/fix-checkout-flake",
        entries: allPaths(fileTree),
        truncated: false,
      }),
    readFile: (_sessionId, path) => {
      const content =
        world.files.get(path) ??
        fileContents[path] ??
        `// ${path}\n// (mock) File contents are loaded from the session worktree.\n\nexport {};\n`;
      return delay({ path, content, sizeBytes: content.length, binary: false, truncated: false });
    },
    searchMentions: (_sessionId, query) => delay(mentionHits(query), 40),
    listSlashCommands: () => delay(slashCommands, 20),
    searchProjectMentions: (_projectId, query) => delay(mentionHits(query), 40),
    listProjectSlashCommands: () => delay(slashCommands, 20),
    listGlobalSlashCommands: () => delay(slashCommands, 20),
    listProjectChecks: () =>
      delay([{ command: "pnpm typecheck" }, { command: "pnpm test", timeoutSec: 900 }], 20),
    openTerminal: (opts) => mockTerminal(opts),
    artifactUrl: (id) => artifacts[id]?.() ?? generatedIllustration(id.length),
    // No server to fetch through in mock mode (dev only): the image loads directly.
    remoteImageUrl: (url) => delay(url),
    listProviderBindings: () =>
      delay([...providerBindings.values()].sort((a, b) => a.bindingId.localeCompare(b.bindingId))),
    async upsertProviderBinding(bindingId, body) {
      const parsed = ProviderBindingRequestSchema.parse(
        providerBindingRequestBody(bindingId, body),
      );
      const endpointErr = validateProviderEndpoint(
        parsed.harness,
        parsed.endpoint ?? null,
        world.snapshot.settings.providers.httpEndpointHosts,
      );
      if (endpointErr !== null) {
        throw new Error(endpointErr);
      }
      const previous = providerBindings.get(bindingId);
      const accountId =
        body.accountId !== undefined
          ? body.accountId
          : previous?.harness === parsed.harness
            ? (previous.accountId ?? null)
            : null;
      const stored = ProviderBindingSchema.parse({ ...parsed, bindingId, accountId });
      providerBindings.set(bindingId, stored);
      return delay(stored, 40);
    },
    previewProviderBinding: () => delay([], 40),
    previewBotBinding: () => delay([], 40),
    switchBotBinding: () => delay(undefined, 40),
    listBotRouteSteps: (botId, routineKey) =>
      delay(botRouteSteps.get(routeKey(botId, routineKey)) ?? [], 40),
    async setBotRouteSteps(botId, body) {
      const resolvedRoutineKey = body.routineKey?.trim() ?? "";
      const seenSeq = new Set<number>();
      for (const step of body.steps) {
        if (!Number.isInteger(step.seq) || step.seq < 1) {
          throw new Error("Route step seq must be an integer >= 1");
        }
        if (seenSeq.has(step.seq)) {
          throw new Error(`Duplicate route step seq ${step.seq}`);
        }
        seenSeq.add(step.seq);
      }
      const maxSeq = body.steps.reduce((acc, step) => Math.max(acc, step.seq), 0);
      const now = Date.now();
      const next: BotRouteStepRecord[] = body.steps
        .map((step) => {
          const binding = providerBindings.get(step.bindingId);
          if (!binding) {
            throw new Error(`Unknown provider binding '${step.bindingId}'`);
          }
          let normalizedParamsJson = step.paramsJson ?? "{}";
          if (step.slot === "bot_media") {
            if (binding.harness !== "http-media") {
              throw new Error(`Route step slot 'bot_media' requires 'http-media' harness`);
            }
            const parsedParams = BotMediaStepParamsSchema.parse(JSON.parse(normalizedParamsJson));
            if (parsedParams.kind === "video" && step.seq !== maxSeq) {
              throw new Error("Queued video step must be the final step in the route");
            }
            normalizedParamsJson = JSON.stringify(parsedParams);
          } else if (binding.harness === "http-media") {
            throw new Error(`Text slot '${step.slot}' cannot use 'http-media' harness`);
          }
          return {
            botId,
            routineKey: resolvedRoutineKey,
            seq: step.seq,
            stepKey: step.stepKey,
            slot: step.slot,
            bindingId: step.bindingId,
            requiredCaps: [...(step.requiredCaps ?? [])],
            paramsJson: normalizedParamsJson,
            createdAt: now,
            updatedAt: now,
          };
        })
        .sort((a, b) => a.seq - b.seq);
      botRouteSteps.set(routeKey(botId, resolvedRoutineKey), next);
      return delay(next, 40);
    },
  };
}
