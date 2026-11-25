export {
  type CapabilityGateInput,
  type DiscoveredServerCapabilities,
  evaluateCapabilityGate,
  isExtensionNegotiatedValue,
  isNativeCapabilityNegotiated,
  type LoadedExtensionDescriptor,
} from "./capability-gate";
export { ExtensionHost, type ExtensionHostOptions } from "./host";
export {
  ALLOWED_BUILTIN_EXTENSION_IDS,
  assertUntrustedImportBlocked,
  type BuiltinExtensionId,
  type ExtensionHostContext,
  ExtensionLoadError,
  type ExtensionScopedPorts,
  isClassBExtensionsDisabled,
  type LoadExtensionsOptions,
  type LoadExtensionsResult,
  loadBuiltinExtensions,
  resolveBuiltinExtensionsDir,
  validateExtensionEnvelope,
} from "./loader";
export {
  computeMcpTargetRef,
  isMcpRedactionDisabledForTest,
  type McpLogRedactedRecord,
  type McpRedactInput,
  normalizeStructuredErrorCode,
  redactMcpError,
  redactMcpTarget,
  withMcpRedactionDisabledForTest,
} from "./redact";
export {
  BUILTIN_SHIM_ENTRIES,
  computeShimReport,
  formatUtcBucketDay,
  ShimRegistry,
  UnregisteredShimError,
} from "./shim-registry";
export {
  reconcileUnshippedExtensions,
  type UnshipReconcileOptions,
  type UnshipReconcileResult,
} from "./unship-guard";
