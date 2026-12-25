import type { AutonomyLevel } from "@codeden/contracts";
import { useI18n } from "@/lib/i18n";
import { raisesLevel } from "@/lib/project-permissions";
import { useOptionalSnapshotData } from "@/lib/queries";

export function useOwnerCap(): AutonomyLevel {
  return useOptionalSnapshotData((s) => s.settings.autonomy.ownerCap, "full");
}

export function useUnattendedCap(): AutonomyLevel {
  return useOptionalSnapshotData((s) => {
    const { ownerCap, unattendedCap } = s.settings.autonomy;
    return raisesLevel(unattendedCap, ownerCap) ? unattendedCap : ownerCap;
  }, "full");
}

export function useCapNote(cap: AutonomyLevel): (level: AutonomyLevel) => string | null {
  const { t } = useI18n();
  return (level) =>
    raisesLevel(cap, level) ? t("composer.capLowers", { level: t(`composer.level.${cap}`) }) : null;
}
