import type { ProjectCheck } from "@codeden/contracts";
import { useCompletionChecksAvailable, useCompletionChecksSettings } from "./api";

const NONE: ProjectCheck[] = [];

export function useDraftChecks(projectId: string): ProjectCheck[] | undefined {
  const available = useCompletionChecksAvailable();
  const { data } = useCompletionChecksSettings(projectId, available);
  if (!available) return NONE;
  if (!data) return undefined;
  if (!data.enabled || data.approval.state !== "approved" || data.unavailableReason !== null) {
    return NONE;
  }
  return data.current?.checks ?? NONE;
}
