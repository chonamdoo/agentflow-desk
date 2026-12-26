export type HostLocalServer = { port: number, host: string, url: string, label: string, source: HostServerSource, projectId?: string, };

export type HostMode = "normal" | "boot-hold" | "quarantine" | "adopting";

export type HostModeChangedPayload = { mode: HostMode, instanceId: string, };

export type HostPressureKind = "cpu" | "memory" | "disk";

export type HostResourcesChangedPayload = { hostResources: HostResourcesSnapshot, servers?: Array<HostLocalServer>, };

export type HostResourcesSnapshot = { hostName: string | null, cpuCores: number, loadAvg1m: number | null, cpuBusyRatio: number | null, overloaded: boolean, pressureKind: HostPressureKind | null, memoryTotalBytes: number | null, memoryUsedBytes: number | null, diskTotalBytes: number | null, diskFreeBytes: number | null, diskLow: boolean, waitingTasksCount: number, sampledAt: string, };

export type HostResumeResponse = { ok: true, mode: "normal", restarting: true, };

export type HostServerSource = "project" | "agent" | "host";

export type HostStatusResponse = { mode: HostMode, headlessHost: boolean, canResume: boolean, instanceId: string, reason?: string, hostResources?: HostResourcesSnapshot, servers?: Array<HostLocalServer>, };
