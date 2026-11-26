import { existsSync } from "node:fs";

export const MIN_MANAGED_LANDLOCK_ABI = 6;

export type HostContainmentMechanism = "landlock" | "seatbelt" | "none";

export interface HostDelegationCapabilityProbeInput {
  readonly platform: NodeJS.Platform;
  readonly landlockAbi?: number | null;
  readonly seatbeltAvailable?: boolean;
  readonly doctorContainment?: HostContainmentMechanism | null;
}

export interface AfDelegationHostCapabilities {
  readonly managed: {
    readonly supported: boolean;
    readonly requiredMechanism: "landlock";
    readonly minLandlockAbi: number;
    readonly observedLandlockAbi: number | null;
    readonly reasonCode:
      | "supported"
      | "unsupported_platform"
      | "landlock_unavailable"
      | "landlock_abi_too_low";
  };
  readonly reviewer: {
    readonly supported: boolean;
    readonly mechanism: HostContainmentMechanism;
    readonly reasonCode: "supported" | "containment_unavailable";
  };
}

export interface DoctorCapabilitySnapshot {
  readonly landlockAbi: number | null;
  readonly doctorContainment: HostContainmentMechanism | null;
}

function normalizePositiveInt(value: unknown): number | null {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 1) {
    return null;
  }
  return value;
}

function normalizeContainment(value: unknown): HostContainmentMechanism | null {
  if (value === "landlock" || value === "seatbelt" || value === "none") {
    return value;
  }
  return null;
}

export function parseLandlockAbiFromDoctorJson(rawStdout: string): DoctorCapabilitySnapshot {
  try {
    const parsed = JSON.parse(rawStdout) as Record<string, unknown>;
    const doctor =
      typeof parsed.doctor === "object" && parsed.doctor !== null
        ? (parsed.doctor as Record<string, unknown>)
        : null;
    const scope =
      doctor && typeof doctor.scope === "object" && doctor.scope !== null
        ? (doctor.scope as Record<string, unknown>)
        : null;
    const landlockAbi =
      normalizePositiveInt(scope?.landlock_abi) ??
      normalizePositiveInt(scope?.landlockAbi) ??
      normalizePositiveInt(doctor?.landlock_abi) ??
      normalizePositiveInt(doctor?.landlockAbi);
    const doctorContainment = normalizeContainment(scope?.containment);
    return { landlockAbi, doctorContainment };
  } catch {
    return { landlockAbi: null, doctorContainment: null };
  }
}

export function resolveDelegationHostCapabilities(
  probe: HostDelegationCapabilityProbeInput,
): AfDelegationHostCapabilities {
  const abi = normalizePositiveInt(probe.landlockAbi);
  const containment = normalizeContainment(probe.doctorContainment);

  if (probe.platform === "linux") {
    const landlockDisabled = containment === "none";
    const managed =
      landlockDisabled || abi === null
        ? {
            supported: false,
            requiredMechanism: "landlock" as const,
            minLandlockAbi: MIN_MANAGED_LANDLOCK_ABI,
            observedLandlockAbi: abi,
            reasonCode: "landlock_unavailable" as const,
          }
        : abi < MIN_MANAGED_LANDLOCK_ABI
          ? {
              supported: false,
              requiredMechanism: "landlock" as const,
              minLandlockAbi: MIN_MANAGED_LANDLOCK_ABI,
              observedLandlockAbi: abi,
              reasonCode: "landlock_abi_too_low" as const,
            }
          : {
              supported: true,
              requiredMechanism: "landlock" as const,
              minLandlockAbi: MIN_MANAGED_LANDLOCK_ABI,
              observedLandlockAbi: abi,
              reasonCode: "supported" as const,
            };

    const reviewerSupported = !landlockDisabled && (containment === "landlock" || abi !== null);
    const reviewer = reviewerSupported
      ? {
          supported: true,
          mechanism: "landlock" as const,
          reasonCode: "supported" as const,
        }
      : {
          supported: false,
          mechanism: "none" as const,
          reasonCode: "containment_unavailable" as const,
        };

    return { managed, reviewer };
  }

  const managed = {
    supported: false,
    requiredMechanism: "landlock" as const,
    minLandlockAbi: MIN_MANAGED_LANDLOCK_ABI,
    observedLandlockAbi: null,
    reasonCode: "unsupported_platform" as const,
  };

  if (probe.platform === "darwin") {
    const seatbeltOk = probe.seatbeltAvailable === true || containment === "seatbelt";
    const reviewer = seatbeltOk
      ? {
          supported: true,
          mechanism: "seatbelt" as const,
          reasonCode: "supported" as const,
        }
      : {
          supported: false,
          mechanism: "none" as const,
          reasonCode: "containment_unavailable" as const,
        };
    return { managed, reviewer };
  }

  return {
    managed,
    reviewer: {
      supported: false,
      mechanism: "none",
      reasonCode: "containment_unavailable",
    },
  };
}

export function probeDelegationHostCapabilities(
  opts: {
    readonly platform?: NodeJS.Platform;
    readonly readLandlockAbi?: () => number | null;
    readonly hasSeatbeltBinary?: () => boolean;
    readonly doctorContainment?: HostContainmentMechanism | null;
  } = {},
): AfDelegationHostCapabilities {
  const platform = opts.platform ?? process.platform;
  const landlockAbi = platform === "linux" ? (opts.readLandlockAbi?.() ?? null) : null;
  const seatbeltAvailable =
    platform === "darwin"
      ? (opts.hasSeatbeltBinary?.() ?? existsSync("/usr/bin/sandbox-exec"))
      : false;
  return resolveDelegationHostCapabilities({
    platform,
    landlockAbi,
    seatbeltAvailable,
    doctorContainment: opts.doctorContainment ?? null,
  });
}

export function checkManagedDelegationCapability(
  capabilities: AfDelegationHostCapabilities,
  request: {
    readonly composition?: string;
    readonly workerModel?: string;
    readonly managed?: boolean;
  },
):
  | { readonly allowed: true }
  | { readonly allowed: false; readonly reasonCode: string; readonly message: string } {
  const requiresManaged =
    request.managed === true ||
    request.composition?.trim() === "orchestrate@1" ||
    Boolean(request.workerModel?.trim());
  if (!requiresManaged) {
    return { allowed: true };
  }
  if (capabilities.managed.supported) {
    return { allowed: true };
  }
  return {
    allowed: false,
    reasonCode: capabilities.managed.reasonCode,
    message: `Managed af delegation requires Linux Landlock ABI >= ${capabilities.managed.minLandlockAbi} (${capabilities.managed.reasonCode})`,
  };
}
