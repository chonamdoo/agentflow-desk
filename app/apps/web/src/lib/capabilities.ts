import {
  CAPABILITIES_SCHEMA,
  type Capabilities,
  type CapabilityId,
  capabilityState,
} from "@codeden/contracts";

export function isCapabilityAvailable(
  capabilities: Capabilities | undefined,
  id: CapabilityId,
): boolean {
  return capabilityState(capabilities, id).state === "available";
}

export function isCapabilityKeyAvailable(
  capabilities: Capabilities | undefined,
  key: string,
): boolean {
  if (capabilities?.schema !== CAPABILITIES_SCHEMA) return false;
  return capabilities.items[key]?.state === "available";
}
