import { type Capabilities, type CapabilityId, capabilityState } from "@codeden/contracts";
import { useOptionalSnapshotData } from "./queries";

export function isCapabilityAvailable(
  capabilities: Capabilities | undefined,
  id: CapabilityId,
): boolean {
  return capabilityState(capabilities, id).state === "available";
}

export function useCapabilities(): Capabilities | undefined {
  return useOptionalSnapshotData((s) => s.capabilities, undefined);
}
