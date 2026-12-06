export type HostMode = "normal" | "boot-hold" | "quarantine" | "adopting";

export type HostModeChangedPayload = { mode: HostMode, instanceId: string, };

export type HostResumeResponse = { ok: boolean, mode: HostMode, restarting: boolean, };

export type HostStatusResponse = { mode: HostMode, headlessHost: boolean, canResume: boolean, instanceId: string, reason?: string, };
