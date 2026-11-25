import {
  type CapabilityGateResult,
  type ExtensionCapability,
  ExtensionCapabilitySchema,
} from "@codeden/contracts";
import { isNativeCapabilityNegotiated } from "../../extensions/capability-gate";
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

export function evaluateCapabilityGate(input: EvaluateCapabilityGateInput): CapabilityGateResult {
  const capability = ExtensionCapabilitySchema.parse(input.capability);
  if (isNativeCapabilityNegotiated(capability, { capabilities: input.capabilities })) {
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
