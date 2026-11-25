import {
  type CapabilityGateResult,
  type ExtensionCapability,
  ExtensionCapabilitySchema,
} from "@codeden/contracts";
import type { McpServerDiscoverCapabilities } from "./wire-normalize";

export interface ExtensionGateCandidate {
  readonly extensionId: string;
  readonly shimId: string;
  readonly capability: ExtensionCapability;
}

export interface EvaluateCapabilityGateInput {
  readonly capabilities: McpServerDiscoverCapabilities | undefined;
  readonly capability: ExtensionCapability;
  readonly extension?: ExtensionGateCandidate | null;
  readonly classBEnabled?: boolean;
}

function hasNativeCapability(
  capabilities: McpServerDiscoverCapabilities | undefined,
  capability: ExtensionCapability,
): boolean {
  if (!capabilities) return false;
  const ext = capabilities.extensions?.[capability];
  if (ext === true) return true;
  if (ext !== null && typeof ext === "object" && !Array.isArray(ext)) {
    const rec = ext as Record<string, unknown>;
    return rec.supported !== false;
  }
  return false;
}

export function evaluateCapabilityGate(input: EvaluateCapabilityGateInput): CapabilityGateResult {
  const capability = ExtensionCapabilitySchema.parse(input.capability);
  if (hasNativeCapability(input.capabilities, capability)) {
    return { mode: "native", capability };
  }
  const classBEnabled = input.classBEnabled ?? process.env.AFDESK_B_OFF !== "1";
  if (
    classBEnabled &&
    input.extension &&
    input.extension.capability === capability &&
    input.extension.extensionId.length > 0 &&
    input.extension.shimId.length > 0
  ) {
    return {
      mode: "extension",
      capability,
      extensionId: input.extension.extensionId,
      shimId: input.extension.shimId,
    };
  }
  return {
    mode: "unavailable",
    capability,
    code: "capability_unavailable",
  };
}
