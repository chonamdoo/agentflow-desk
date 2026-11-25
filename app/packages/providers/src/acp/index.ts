/**
 * Generic Agent Client Protocol (ACP) client: drives any agent that serves ACP version 1 on
 * stdio. Vendor layers (Cursor, Gemini CLI) add discovery, models and their extensions on top.
 */
export { answerPermission, approvalItem, select } from "./approvals";
export { acpMcpServers, findOption, modeIds, modelsOf, optionId, optionValues } from "./config";
export { classifyAcpError, failedPrompt, stopOutcome } from "./errors";
export type {
  AcpAgentSpec,
  AcpExtensionHost,
  AcpExtensions,
  AcpSessionConfig,
} from "./extensions";
export {
  AcpFlavorAdapter,
  type AcpFlavorAdapterOptions,
  type AcpSessionLaunch,
} from "./flavor-adapter";
export {
  GenericAcpAdapter,
  type GenericAcpAdapterOptions,
  type GenericAcpConfig,
} from "./generic-adapter";
export {
  type AcpToolFacts,
  type AcpToolState,
  mcpOf,
  mergeToolCall,
  promptBlocks,
  toolCallItem,
} from "./items";
export { AcpEventMapper, planTodos, todoStatus } from "./mapper";
export { AcpPolicy } from "./policy";
export {
  type AcpEnvPolicy,
  clientCapabilities,
  type StartAgentOptions,
  sanitizeAcpEnv,
  startAgent,
} from "./process";
export * from "./protocol";
export {
  AcpRpc,
  AcpRpcError,
  type AcpRpcOptions,
  DEFAULT_MAX_ACP_LINE_BYTES,
  MAX_ACP_STDERR_BYTES,
  METHOD_NOT_FOUND,
} from "./rpc";
export { AcpSession } from "./session";
export type { AcpResumeMethod } from "./setup";
export { AcpSubagents, type AcpTaskReport, agentTypeOf } from "./subagents";
