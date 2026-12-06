export type HostMode = "normal" | "boot-hold" | "quarantine" | "adopting";

export type HostModeChangedPayload = { mode: HostMode, instanceId: string, };

export type HostResumeResponse = { ok: true, mode: "normal", restarting: true, };

export type HostStatusResponse = { mode: HostMode, headlessHost: boolean, canResume: boolean, instanceId: string, reason?: string, };
