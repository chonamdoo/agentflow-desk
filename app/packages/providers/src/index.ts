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
  type VerifiedToolsLock,
  verifyToolsLock,
} from "./util/af-provider";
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
  checkEgressIp,
  EgressIpError,
  type EgressIpErrorCode,
  type EgressIpResult,
  ipv4IntToString,
  isBlockedIpv4Int,
  isBlockedIpv6Bytes,
  isLoopbackIpv4Int,
  isLoopbackIpv6Bytes,
  MAX_EGRESS_IP_BYTES,
  parseIpv4Aton,
  parseIpv6Bytes,
} from "./util/egress-ip";
export {
  type EnvelopeKind,
  EnvelopeValidateError,
  type EnvelopeValidateErrorCode,
  type NormalizedExtensionEnvelope,
  type NormalizedSubscriptionEnvelope,
  SUBSCRIPTION_SOURCES,
  type SubscriptionEnvelopeSource,
  type SubscriptionEnvelopeTrust,
  validateEnvelope,
  validateExtensionEnvelope,
  validateSubscriptionEnvelope,
} from "./util/envelope-validate";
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
  type ResolveNativeExecOptions,
  resolveNativeProviderExec,
  resolveNativeProviderExecInfo,
  SCOPE_TIER_BY_PROVIDER,
  scopeTierForProvider,
  spawnPreparedProcess,
  spawnWithEnvelope,
  stripPathIfPinned,
} from "./util/execution-envelope";
export {
  DEFAULT_MAX_RPC_LINE_BYTES,
  FrameRpcError,
  type FrameRpcErrorCode,
  frameRpcLines,
  MAX_ALLOWED_RPC_LINE_BYTES,
  validateJsonRpcFrame,
  validateJsonRpcLine,
} from "./util/frame-rpc";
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
export {
  MAX_MCP_REDACT_INPUT_BYTES,
  McpRedactError,
  type McpRedactErrorCode,
  type RedactedMcpTarget,
  redactMcpTarget,
} from "./util/mcp-redact";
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
  computeShimReport,
  MAX_SHIM_ZERO_DAYS,
  ShimReportError,
  type ShimReportErrorCode,
} from "./util/shim-report";
export {
  MAX_SKILL_FILE_BYTES,
  MAX_SKILL_MANIFEST_BYTES,
  MAX_SKILL_RESOURCES,
  SkillManifestError,
  type SkillManifestErrorCode,
  verifySkillManifest,
} from "./util/skill-manifest";
export {
  fromSubscriptionStepWire,
  SubscriptionFsmError,
  type SubscriptionFsmErrorCode,
  type SubscriptionStepAction,
  type SubscriptionStepInput,
  type SubscriptionStepWireOutput,
  stepSubscription,
  subscriptionStep,
  toSubscriptionStepWire,
} from "./util/subscription-fsm";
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
