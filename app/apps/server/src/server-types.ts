import type { HostMode } from "@codeden/contracts";
import type { ImageEngineRegistry } from "@codeden/providers";
import type { AfLegacyRouteGuard } from "./af/legacy-guard";
import type { AfPrObserver } from "./af/pr-observer";
import type { AfBoardAllSnapshot, ProjectionDb } from "./af/projection-db";
import type { Projector } from "./af/projector";
import type { PublishCredentialConfig } from "./af/publish-credential";
import type { AfInvokerLike } from "./af/routes-table";
import type { AfdeskFlagOverrides } from "./afdesk-flags";
import type { BotPlatformWiring } from "./bots/p45-wiring/adapters";
import type { P45RunDriver } from "./bots/p45-wiring/run-driver";
import type { ChannelGateway } from "./channels/gateway";
import type { ChannelPairingStore, PairingCodeDeliverySink } from "./channels/pairing-store";
import type { SignedWebhookIngress } from "./channels/webhook-ingress";
import type { Database } from "./db/client";
import type { EventStore } from "./events/store";
import type { ExecutionBackend } from "./execution/backend";
import type { ExtensionHost } from "./extensions/host";
import type { HostResumeHelper } from "./host/host-mode";
import type { NetworkAccess } from "./network/access";
import type { InterfaceMap } from "./network/addresses";
import type { SshAttachManager } from "./network/ssh-attach";
import type { TailscaleServeAdapterOptions } from "./network/tailscale";
import type { TailscaleMobileManager } from "./network/tailscale-mobile";
import type { HomePaths } from "./paths";
import type {
  QaNodeLeaseManager,
  QaP0Executor,
  QaP0LocalRunner,
  QaService,
  QaSuiteCatalog,
} from "./qa";
import type { createApi } from "./routes/api";
import type { RunnerClient } from "./runner/client";
import type { RunnerHub } from "./runner/hub";
import type { RunnerLaunchConfig, RunnerStartTimeouts } from "./runner/launcher";
import type { AppServices, ServicesOptions } from "./services/container";
import type { Exec } from "./services/exec";
import type { SecretStore } from "./services/secrets";
import type { Locate } from "./services/setup/tool-lookup";
import type { UtilityService } from "./services/utility";

export interface StartServerOptions {
  /**
   * Port to listen on: 127.0.0.1, or 0.0.0.0 while network access is on (§15.1). 0 picks a
   * free port; a later switch keeps the port.
   */
  port: number;
  /** Data directory (`~/.codeden` by default; resolve it with `resolveHome`). */
  dataDir: string;
  /** Per-install token required on every request (§15). */
  token: string;
  /**
   * How to start the runner. `undefined` = auto-detect (bundle or monorepo source),
   * `false` = don't use a runner (tests, UI-only work).
   */
  runner?: RunnerLaunchConfig | false;
  /** How long to wait for a runner this server spawns (tests shorten the slow-start note). */
  runnerStartTimeouts?: RunnerStartTimeouts;
  /**
   * No command to the runner gives up sooner than this (tests on a busy machine raise it above
   * the product's 5-30 s deadlines). Default: each command's own deadline.
   */
  runnerRequestTimeoutFloorMs?: number;
  /** Load the scripted Fake provider in the runner (development and tests). */
  enableFakeProvider?: boolean;
  /**
   * Load the real Claude Code, Codex and OpenCode adapters in a runner this server starts.
   * Default true, unless `CODEDEN_BUILTIN_PROVIDERS=0` (the server test suite sets it).
   */
  builtinProviders?: boolean;
  /**
   * Run OpenCode from this executable in a runner this server starts (`--opencode`): an
   * install outside PATH, or the fake OpenCode in tests.
   */
  openCodeExecutable?: string;
  /** Built web assets to serve; auto-detected when omitted. */
  webDir?: string;
  /** Extra allowed origins, e.g. the Vite dev server. */
  allowedOrigins?: string[];
  channelPairingStore?: ChannelPairingStore;
  channelGateway?: ChannelGateway;
  deliverChannelPairingCode?: PairingCodeDeliverySink;
  webhookIngress?: SignedWebhookIngress;
  powerStateProvider?: ServicesOptions["powerStateProvider"];
  /** Drizzle migrations folder; auto-detected when omitted. */
  migrationsDir?: string;
  /** Wait for the runner handshake before resolving. Default false. */
  waitForRunner?: boolean;
  onShutdownStart?: () => void;
  /** Called when a client requests shutdown via the API (the CLI exits the process). */
  onShutdownRequest?: (exitCode: number) => void;
  shutdownTimeoutMs?: number;
  /** Secret storage: the OS keychain by default; `"memory"` for tests. */
  secrets?: SecretStore | "memory";
  /** Utility-model jobs (§7.4); one-shots through the runner's providers by default. */
  utility?: UtilityService;
  /** Runs CLI tools (detection, git); injectable for tests. */
  exec?: Exec;
  /** Finds claude, codex and gh for the setup checks; injectable for tests. */
  locate?: Locate;
  /**
   * Picks up PATH changes before a setup re-check (default: the Windows registry's `Path`).
   * Tests that pin PATH pass a no-op.
   */
  refreshPath?: () => Promise<unknown>;
  /** User home for provider config files and the default clone folder. */
  userHome?: string;
  /** Where clones go by default (`~/codeden-projects`). */
  projectsDir?: string;
  /** How long `ask_user` waits for an answer before returning "pending" (default 4 min). */
  askUserWaitMs?: number;
  /** Batching window for live UI updates (default 40ms). */
  realtimeFlushMs?: number;
  /**
   * Image engines for `generate_image` (§12.5). Default: Codex, Gemini and OpenAI, or none
   * when built-in providers are off (`CODEDEN_BUILTIN_PROVIDERS=0`, the server test suite).
   */
  imageEngines?: ImageEngineRegistry;
  /** Cloud voice API base URLs (tests). */
  voice?: { elevenLabsBaseUrl?: string; openAiBaseUrl?: string };
  /** Local Whisper downloads and runtime (tests). */
  localStt?: ServicesOptions["localStt"];
  /** Orchestration seams and timings (§8): GitHub/automation ports, wake debounce, ask_pm wait. */
  orchestration?: ServicesOptions["orchestration"];
  /**
   * GitHub (§9): API transport and poll intervals for tests, and `sync: false` to skip
   * background polling (default on unless `CODEDEN_GITHUB_SYNC=0`).
   */
  github?: ServicesOptions["github"] & { sync?: boolean };
  /** Automations (§10): clock, scheduler timings and file rescans for tests. */
  automations?: ServicesOptions["automations"];
  /** Factory loop (§10.1): tick interval, background ticking, a scripted GitHub for tests. */
  factory?: ServicesOptions["factory"];
  /** Run first-run detection in the background on launch (default true). */
  checkSetupOnStart?: boolean;
  /**
   * How the hosting process was started and how it restarts into another CodeDen version
   * (§16). The `codeden` CLI passes it; without it the server counts as running from source.
   */
  selfUpdate?: ServicesOptions["selfUpdate"];
  /** Update check transport and interval (tests). */
  updates?: ServicesOptions["updates"];
  /** Worktree cleanup clock and sweep timings (tests). */
  worktreeCleanup?: ServicesOptions["worktreeCleanup"];
  /** Automatic retry waits (tests). */
  autoRetry?: ServicesOptions["autoRetry"];
  /** Clone URLs and brokered git credentials for sandbox runners (tests inject one). */
  gitBroker?: ServicesOptions["gitBroker"];
  /**
   * Execution backends for projects whose sessions run in sandboxes (`docs/remote-runners.md`
   * §5): Docker through the `docker` CLI by default; tests script one.
   */
  executionBackends?: { docker?: ExecutionBackend };
  /** How long a new sandbox's runner may take to answer (default 2 minutes). */
  sandboxConnectTimeoutMs?: number;
  /** Network interfaces for the address list (tests). */
  networkInterfaces?: () => InterfaceMap;
  tailscaleMobile?: {
    adapter?: TailscaleServeAdapterOptions;
    now?: () => number;
  };
  sshAttach?: {
    port?: number;
    now?: () => number;
  };
  afdeskFlags?: AfdeskFlagOverrides;
  afDiagnostics?: boolean;
  afLegacyGuard?: AfLegacyRouteGuard;
  afInvoker?: AfInvokerLike;
  invoker?: AfInvokerLike;
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  prObserver?: AfPrObserver;
  hostId?: string | (() => string | Promise<string>);
  extensionsDir?: string;
  classBEnabled?: boolean;
  qa?: {
    dispatchEnabled?: boolean | (() => boolean);
    executor?: QaP0Executor;
    catalog?: QaSuiteCatalog;
    appQaSha?: string;
    leaseTtlMs?: number;
  };
  host?: {
    modeFile?: string;
    instanceId?: string;
    resumeHelper?: HostResumeHelper;
    hostctlBin?: string;
  };
  publishCredential?: PublishCredentialConfig;
  testMode?: boolean;
  log?: (message: string) => void;
}

export interface RunningServer {
  port: number;
  /** Base URL, e.g. `http://127.0.0.1:4317`. */
  url: string;
  /** URL that authenticates the browser on first load. */
  launchUrl: string;
  instanceId: string;
  readonly hostMode: HostMode;
  paths: HomePaths;
  store: EventStore;
  database: Database;
  services: AppServices;
  /** The home runner's client (none when the runner is off). */
  runner: RunnerClient | undefined;
  /** Every runner the server drives, and which one serves each session. */
  runners: RunnerHub;
  /** Network access (§15.1): the switch, password, remote sessions and the listener binding. */
  network: NetworkAccess;
  tailscale: TailscaleMobileManager;
  sshAttach: SshAttachManager;
  sshAttachPort: number | null;
  projectionDb?: ProjectionDb | null;
  afInvoker?: AfInvokerLike;
  afGuard?: AfLegacyRouteGuard;
  botPlatform?: BotPlatformWiring;
  botRunDriver?: P45RunDriver;
  extensionHost?: ExtensionHost;
  projector?: Projector;
  qaService?: QaService;
  qaRunner?: QaP0LocalRunner;
  qaNodeLease?: QaNodeLeaseManager;
  broadcastResync?: (
    reason?: "gap" | "too_far_behind" | "server_restarted" | "projection_updated",
  ) => void;
  getProjectionSnapshot?: () => AfBoardAllSnapshot | null;
  /** Stop listening and disconnect from the runner (which keeps running). */
  close(opts?: { stopRunner?: boolean }): Promise<void>;
}

/** Type of the HTTP API for the Hono RPC client (`hc<AppType>(baseUrl + "/api")`). */
export type AppType = ReturnType<typeof createApi>;
