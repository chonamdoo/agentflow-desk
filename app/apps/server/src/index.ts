/** @codeden/server public API. */
export {
  type AfBootstrapCall,
  type AfCall,
  type AfInvoker,
  type AfInvokerOptions,
  type AfResult,
  type AfStartupCheckResult,
  af,
  checkAfStartup,
  createAfInvoker,
  defaultTimeoutMs,
  isPublishAfCall,
  resetDefaultAfInvoker,
  runAfBootstrap,
  scopeExecArgv,
  setDefaultAfHome,
} from "./af/invoke";
export {
  AfPrObserver,
  type AfPrObserverDeps,
  type AfPrObserverOptions,
  getPrUnreachableInboxItems,
  type PrObserverTickResult,
  type PrPollState,
  resolvePrApiUrl,
} from "./af/pr-observer";
export {
  type AfBoardAllSnapshot,
  type AfBoardProjectEntry,
  ProjectionDb,
  projectionDbPath,
} from "./af/projection-db";
export {
  AFDESK_DATA_VOLUME_ROOT_ENV,
  CODEDEN_GIT_CREDENTIAL_FILE_ENV,
  DEFAULT_DATA_VOLUME_ROOT,
  DEFAULT_PUBLISH_GIT_SCOPE,
  DEFAULT_PUBLISH_GIT_USERNAME,
  type LoadPublishCredentialOptions,
  loadPublishCredential,
  PUBLISH_CREDENTIAL_REDACTION,
  PUBLISH_GIT_PASSWORD_ENV,
  PUBLISH_GIT_USERNAME_ENV,
  type PublishCredentialConfig,
  PublishCredentialError,
  type PublishCredentialErrorCode,
  type PublishCredentialHandle,
  resolvePublishCredentialFilePath,
  type ValidatedPublishCredentialPath,
  validatePublishCredentialPath,
} from "./af/publish-credential";
export {
  type AfToolDiagnostic,
  AfToolsError,
  type AfToolsErrorCode,
  assertLoginShellPathApplied,
  diagnoseAfExit,
  isLoginShellPathApplied,
  type LockedToolEntry,
  markLoginShellPathApplied,
  type OptionalProviderEntry,
  type ProjectAddOutcome,
  parseProjectAddOutput,
  parseV1RegistrationRefusal,
  type ReadToolsLockOptions,
  readToolsLock,
  resetLoginShellPathApplied,
  resolveLockedAfPath,
  type ToolsLock,
  type V1RegistrationRefusal,
} from "./af/tools";
export {
  AFDESK_AUTOMATIONS_ENV,
  AFDESK_HEADLESS_HOST_ENV,
  AFDESK_TAILSCALE_MOBILE_ENV,
  type AfdeskFeature,
  type AfdeskFlagOverrides,
  type AfdeskFlags,
  DEFAULT_AFDESK_FLAGS,
  disabledFeatureBody,
  type FeatureDisabledBody,
  isAfdeskFeatureEnabled,
  readAfdeskEnvFlags,
  resolveAfdeskFlags,
  resolveCliHeadlessHost,
  resolveCliTailscaleMobile,
} from "./afdesk-flags";
export {
  type AdoptGlobalHoldInput,
  type AdoptRestoredHostOptions,
  type AdoptRestoredHostResult,
  AFDESK_HOST_MODE_FILE_ENV,
  adoptRestoredHost,
  BOOT_HOLD_ENABLED_STARTUP_STEPS,
  type BootHoldEnabledStartupStep,
  createDefaultResumeHelper,
  DEFAULT_HOST_MODE_FILE,
  DEFAULT_HOSTCTL_BIN,
  HostAdoptError,
  type HostAdoptErrorCode,
  HostModeError,
  type HostModeErrorCode,
  type HostResumeHelper,
  isBootHoldBlockedStartPath,
  NORMAL_ONLY_STARTUP_STEPS,
  type NormalOnlyStartupStep,
  type QaAdoptSanitizationReport,
  readBootEstopFlag,
  readHostMode,
  resolveHostModeFilePath,
  resolveStartupHostMode,
  runPostListenStartup,
  runPreListenStartup,
  runServerStartupPhases,
  type ServerStartupConfig,
  type ServerStartupTargets,
  type StartupHostModeResolution,
} from "./host";
export type { NetworkAccess } from "./network/access";
export { isLoopbackAddress, listAddresses } from "./network/addresses";
export { generatePassphrase } from "./network/password";
export {
  AFDESK_SSH_ATTACH_PORT_ENV,
  DEFAULT_SSH_ATTACH_PORT,
  type DeviceExchangeOutcome,
  type DeviceExchangeResponse,
  type DeviceIssueResponse,
  resolveSshAttachPort,
  SSH_ATTACH_COOKIE_NAME,
  SSH_ATTACH_SESSION_TTL_SEC,
  SshAttachManager,
  type SshAttachManagerOptions,
} from "./network/ssh-attach";
export { PasswordRuleError, RemoteAccessStore } from "./network/store";
export { ensureHome, type HomePaths, homePaths, resolveHome } from "./paths";
export {
  DEFAULT_QA_LEASE_SWEEP_INTERVAL_MS,
  DEFAULT_QA_LEASE_TTL_MS,
  type QaLeaseSweepResult,
  QaNodeLeaseManager,
  type QaNodeLeaseManagerOptions,
  type QaNodeLeaseTargetInput,
  type QaNodeRecord,
  type QaNodeReportInput,
  type QaNodeStartedResponse,
  type QaNodeUploadArtifactInput,
} from "./qa";
export {
  type BotEventStoreSink,
  BotRealtimeBroadcaster,
  type BotRealtimeBroadcasterOptions,
  type BotRealtimeSink,
  createBotRealtimeBroadcaster,
} from "./realtime/bot-events";
export { RunnerClient, RunnerCommandError, type RunnerHostInfo } from "./runner/client";
export { RunnerHub, type RunnerSpec, type RunnersStatus } from "./runner/hub";
export { defaultRunnerLaunch, type RunnerLaunchConfig } from "./runner/launcher";
export { isProcessAlive, readLiveRunnerLock } from "./runner/lock";
export type { RunnerTransport, RunnerTransportHandlers } from "./runner/transport";
export {
  type ExecLinkConfig,
  execLink,
  type LinkProcess,
  openExecTransport,
  spawnLinkProcess,
} from "./runner/transport-exec";
export {
  type AppType,
  createLiveAfLegacyGuard,
  type RunningServer,
  type StartServerOptions,
  startServer,
} from "./server";
export { FILE_RESET_NOTICES, fileResetMessage } from "./services/file-reset-notice";
export { checkSetup } from "./services/setup/check-setup";
export {
  appDir,
  applyRollback,
  clearPointer,
  cliEntry,
  installProblem,
  isVersionName,
  listInstalled,
  packageRoot,
  pruneInstalled,
  readPointer,
  rollbackTarget,
  writePointer,
} from "./services/updates/app-dir";
export { type InstallAppOptions, installAppVersion } from "./services/updates/installer";
export { type UpdateResult, writeUpdateResult } from "./services/updates/last-result";
export { fetchLatestVersion, updateRegistry } from "./services/updates/registry";
export { type SelfUpdateHost, UpdateService } from "./services/updates/service";
export { ensureInstallToken, generateToken } from "./token";
