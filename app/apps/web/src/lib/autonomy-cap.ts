import type { AutonomyLevel } from "@codeden/contracts";
import { AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import { raisesLevel } from "@/lib/project-permissions";
import { useOptionalSnapshotData } from "@/lib/queries";

export function withinCap(level: AutonomyLevel, cap: AutonomyLevel): AutonomyLevel {
  return raisesLevel(cap, level) ? cap : level;
}

export function levelsWithin(cap: AutonomyLevel): AutonomyLevel[] {
  return AUTONOMY_LEVELS.filter((level) => !raisesLevel(cap, level));
}

export function useOwnerCap(): AutonomyLevel {
  return useOptionalSnapshotData((s) => s.settings.autonomy.ownerCap, "full");
}
