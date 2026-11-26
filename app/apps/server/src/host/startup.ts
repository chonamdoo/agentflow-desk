export const BOOT_HOLD_ENABLED_STARTUP_STEPS = Object.freeze([
  "extensionHostInit",
  "readBootEstop",
  "afStart",
  "afInboxBridge",
  "subscribeUpdateEvents",
  "afPrepareHost",
  "tailscaleRecoverPendingCleanup",
  "httpListen",
  "writeServerLock",
  "startHomeRunner",
] as const);

export type BootHoldEnabledStartupStep = (typeof BOOT_HOLD_ENABLED_STARTUP_STEPS)[number];

export const NORMAL_ONLY_STARTUP_STEPS = Object.freeze([
  "recoverBotPlatformOnBoot",
  "markEstopMediaEffects",
  "reconcileInFlightMediaEffects",
  "reconcileUncertainMediaRuns",
  "wireBotTriggerQueueDrain",
  "imagesRefresh",
  "lifecycleStart",
  "orchestrationStart",
  "githubStart",
  "redetectorStart",
  "usageStart",
  "prObserverStart",
  "automationsStart",
  "factoryStart",
  "worktreeCleanupStart",
  "unwatchedApprovalsStart",
  "generatedImagesStart",
  "prFeedbackStart",
  "autoRetryStart",
  "checksLoopStart",
  "inboxSettlerStart",
  "botRunDriverStart",
  "updatesStart",
  "qaStartup",
  "discoverBotMcpEndpoints",
  "searchBackfillStart",
  "setupStatusRefresh",
  "afRuntimeStart",
  "sandboxesReattach",
] as const);

export type NormalOnlyStartupStep = (typeof NORMAL_ONLY_STARTUP_STEPS)[number];

export interface BootRecoverySummary {
  readonly estopActive: boolean;
  readonly mediaRestoreReconcile: unknown;
}

export interface PreListenStartupTargets {
  readonly extensionHostInit: () => Promise<void>;
  readonly readBootEstop: () => boolean;
  readonly recoverBotPlatformOnBoot: () => BootRecoverySummary;
  readonly markEstopMediaEffects: () => void;
  readonly reconcileInFlightMediaEffects: () => Promise<void>;
  readonly reconcileUncertainMediaRuns: () => void;
  readonly wireBotTriggerQueueDrain: () => void;
  readonly afStart: () => Promise<void> | undefined;
  readonly imagesRefresh: () => void;
  readonly lifecycleStart: () => void;
  readonly orchestrationStart: () => void;
  readonly githubStart: () => void;
  readonly redetectorStart: () => void;
  readonly usageStart: () => void;
  readonly afInboxBridge: (opts: { readonly observePr: boolean }) => void;
  readonly automationsStart: () => void;
  readonly factoryStart: () => void;
  readonly worktreeCleanupStart: () => void;
  readonly unwatchedApprovalsStart: () => void;
  readonly generatedImagesStart: () => void;
  readonly prFeedbackStart: () => void;
  readonly autoRetryStart: () => void;
  readonly checksLoopStart: () => void;
  readonly inboxSettlerStart: () => void;
  readonly botRunDriverStart: () => void;
  readonly subscribeUpdateEvents: () => void;
  readonly updatesStart: () => void;
}

export interface PostListenStartupTargets {
  readonly qaStartup: () => Promise<void>;
  readonly afPrepareHost: () => Promise<void>;
  readonly tailscaleRecoverPendingCleanup: () => Promise<void>;
  readonly httpListen: () => Promise<void>;
  readonly writeServerLock: () => void;
  readonly discoverBotMcpEndpoints: () => void;
  readonly searchBackfillStart: () => void;
  readonly setupStatusRefresh: () => void;
  readonly startHomeRunner: () => Promise<void>;
  readonly afRuntimeStart: (afStarted: Promise<void> | undefined) => void;
  readonly sandboxesReattach: () => void;
}

export type ServerStartupTargets = PreListenStartupTargets & PostListenStartupTargets;

export interface PreListenStartupConfig {
  readonly automationsEnabled: boolean;
  readonly factoryEnabled: boolean;
  readonly selfUpdateEnabled: boolean;
  readonly observePrInNormal: boolean;
  readonly hasMediaJobPoller?: boolean;
}

export interface PostListenStartupConfig {
  readonly dockerBackendEnabled: boolean;
  readonly checkSetupOnStart: boolean;
}

export type ServerStartupConfig = PreListenStartupConfig & PostListenStartupConfig;

export async function runPreListenStartup(
  mode: "normal" | "boot-hold",
  targets: PreListenStartupTargets,
  config: PreListenStartupConfig,
): Promise<{
  readonly afStarted: Promise<void> | undefined;
  readonly bootEstopActive: boolean;
}> {
  await targets.extensionHostInit();

  if (mode === "boot-hold") {
    const bootEstopActive = targets.readBootEstop();
    const afStarted = targets.afStart();
    targets.afInboxBridge({ observePr: false });
    targets.subscribeUpdateEvents();
    return { afStarted, bootEstopActive };
  }

  const recovery = targets.recoverBotPlatformOnBoot();
  if (recovery.estopActive) {
    targets.markEstopMediaEffects();
  } else if (!recovery.mediaRestoreReconcile && config.hasMediaJobPoller !== false) {
    await targets.reconcileInFlightMediaEffects();
  }
  targets.reconcileUncertainMediaRuns();
  targets.wireBotTriggerQueueDrain();
  const afStarted = targets.afStart();
  targets.imagesRefresh();
  targets.lifecycleStart();
  targets.orchestrationStart();
  targets.githubStart();
  targets.redetectorStart();
  targets.usageStart();
  targets.afInboxBridge({ observePr: config.observePrInNormal });
  if (config.automationsEnabled) targets.automationsStart();
  if (config.factoryEnabled) targets.factoryStart();
  targets.worktreeCleanupStart();
  targets.unwatchedApprovalsStart();
  targets.generatedImagesStart();
  targets.prFeedbackStart();
  targets.autoRetryStart();
  targets.checksLoopStart();
  targets.inboxSettlerStart();
  targets.botRunDriverStart();
  targets.subscribeUpdateEvents();
  if (config.selfUpdateEnabled) targets.updatesStart();

  return { afStarted, bootEstopActive: recovery.estopActive };
}

export async function runPostListenStartup(
  mode: "normal" | "boot-hold",
  targets: PostListenStartupTargets,
  config: PostListenStartupConfig,
  afStarted: Promise<void> | undefined,
): Promise<void> {
  if (mode === "boot-hold") {
    await targets.afPrepareHost();
    await targets.tailscaleRecoverPendingCleanup();
    await targets.httpListen();
    targets.writeServerLock();
    await targets.startHomeRunner();
    return;
  }

  await targets.qaStartup();
  await targets.afPrepareHost();
  await targets.tailscaleRecoverPendingCleanup();
  await targets.httpListen();
  targets.writeServerLock();
  targets.discoverBotMcpEndpoints();
  targets.searchBackfillStart();
  if (config.checkSetupOnStart) targets.setupStatusRefresh();
  await targets.startHomeRunner();
  targets.afRuntimeStart(afStarted);
  if (config.dockerBackendEnabled) targets.sandboxesReattach();
}

export async function runServerStartupPhases(
  mode: "normal" | "boot-hold",
  targets: ServerStartupTargets,
  config: ServerStartupConfig,
): Promise<{ readonly bootEstopActive: boolean }> {
  const pre = await runPreListenStartup(mode, targets, config);
  await runPostListenStartup(mode, targets, config, pre.afStarted);
  return { bootEstopActive: pre.bootEstopActive };
}
