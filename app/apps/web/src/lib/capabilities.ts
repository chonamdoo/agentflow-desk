import { type Capabilities, type CapabilityId, capabilityState } from "@codeden/contracts";

export function isCapabilityAvailable(
  capabilities: Capabilities | undefined,
  id: CapabilityId,
): boolean {
  return capabilityState(capabilities, id).state === "available";
}
