import type { ProjectCheck } from "@codeden/contracts";
import { useProjectChecks } from "@/lib/queries";
import { useCompletionChecksAvailable, useCompletionChecksSettings } from "./api";

const NONE: ProjectCheck[] = [];

export function useDraftChecks(projectId: string): ProjectCheck[] {
  const listed = useProjectChecks(projectId);
  const available = useCompletionChecksAvailable();
  const settings = useCompletionChecksSettings(projectId, available);
  if (!available || settings.isError) return listed;
  const data = settings.data;
  if (!data?.enabled || data.approval.state !== "approved" || data.unavailableReason !== null) {
    return NONE;
  }
  return data.current?.checks ?? NONE;
}
