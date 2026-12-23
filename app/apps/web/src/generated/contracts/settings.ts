export type AfAttachBackoffSettings = { fastExitThresholdMs: number, maxFastExits: number, backoffMs: number, maxStalledTurns: number, };

export type AfProgressSettings = { providerBackoffDeadlineMs: number, ciDeadlineMs: number, workerTurnDeadlineMs: number, maxRetries: number, };

export type ImageEngineSetting = "auto" | "codex" | "gemini" | "openai" | "none";

export type ReadAloudContent = "summary" | "full";

export type ResponseStylePreset = "default" | "concise" | "friendly" | "custom" | "none";

export type UiLanguage = "en" | "ko";
