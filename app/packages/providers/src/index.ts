/** @codeden/providers: provider adapters behind the normalized `ProviderAdapter` interface (§7.1). */
export * from "./acp";
export * from "./adapter";
export * from "./agy";
export { ApprovalBroker, type ItemCtx } from "./approvals";
export * from "./async-queue";
export * from "./claude";
export * from "./codex";
export * from "./cursor";
export { FakeProvider, type FakeProviderOptions } from "./fake/adapter";
export { FakeSession } from "./fake/session";
export * from "./gemini";
export * from "./grok";
export * from "./harness-map";
export * from "./image";
export { ModelCatalog } from "./models";
export * from "./opencode";
export { isInWorkspace, isSecretPath, type PathContext } from "./policy/paths";
export { isProviderLoginFile } from "./policy/provider-logins";
export { readOnlyCommandDenial } from "./policy/read-only";
export {
  classifyCommand,
  classifyFetch,
  classifyRead,
  classifyWrite,
  type RiskAssessment,
  type RiskContext,
} from "./policy/risk";
export * from "./registry";
export * from "./replay";
export {
  type AgentEnvFilterOptions,
  agentEnv,
  isAllowedAgentEnvKey,
} from "./util/agent-env";
export {
  isTextAttachment,
  isUtf8File,
  omittedNonUtf8Placeholder,
  stripHiddenDocumentText,
  validateOrDecodeTextBytes,
} from "./util/attachment-encoding";
export { brokenInstallMessage } from "./util/detect-exe";
export { type DiskStat, DiskWorkspace, tempPathFor } from "./util/disk-workspace";
export {
  isElectronRuntime,
  logSpawn,
  ownNodeEnv,
  type ResolvedCommand,
  resolveExecutable,
  scriptRuntime,
} from "./util/exec";
export {
  asExecutablePath,
  assertScopeSupported,
  buildProviderEnv,
  type ExecutablePathResult,
  type ExecutionEnvelope,
  isPinnedAfPath,
  type PreparedSpawnInput,
  type ProviderEnvOptions,
  type ProviderScopeTier,
  resolveNativeProviderExec,
  SCOPE_TIER_BY_PROVIDER,
  scopeTierForProvider,
  spawnPreparedProcess,
  spawnWithEnvelope,
  stripPathIfPinned,
} from "./util/execution-envelope";
export { noAutoMaintenanceOverrides, withNoAutoMaintenanceEnv } from "./util/git-env";
export { acquireInstallLock, type InstallLockOptions } from "./util/install-lock";
export { type KnownLocationOptions, knownLocations } from "./util/known-locations";
export {
  clearExecutableCache,
  type ExecutableLookup,
  findExecutable,
  type LocateOptions,
  quickLocate,
  runsVersion,
  type Validation,
} from "./util/locate";
export {
  applyLoginShellPath,
  type LoginShellPathOptions,
  mergeShellPath,
  parseMarkedPath,
  readLoginShellPath,
  resolvePosixShell,
  sanitizePosixPath,
  usesLoginShellPath,
} from "./util/login-shell-path";
export { resolveNpm } from "./util/npm";
export { npmFailure, type RunNpmOptions, runNpm } from "./util/npm-run";
export {
  type AfScope,
  readScopeStatus,
  shellQuote,
  wrapCommand,
  wrapperScript,
} from "./util/scope";
export { currentSession, withSession } from "./util/session-context";
export {
  defaultShell,
  defaultShellArgs,
  quoteForShell,
  type ShellSyntax,
  shellCommandLine,
  shellSyntax,
} from "./util/shell-command";
export { inspectFile, shimTarget } from "./util/shim";
export {
  expandWindowsVars,
  parseRegQuery,
  type RefreshPathOptions,
  type RegistryPathReader,
  refreshProcessPath,
} from "./util/system-path";
export {
  assertWorkspaceReadable,
  assertWorkspaceWritable,
  isCodedenCredentialFile,
  isInsidePath,
  isRunnerState,
  lexicalTarget,
  platformPath,
  WorkspaceFsError,
  workspaceRelative,
  workspaceRoot,
  workspaceTarget,
} from "./util/workspace-guard";
export { type OneShotRequest, oneShotSignal, type UtilityModel } from "./utility";
