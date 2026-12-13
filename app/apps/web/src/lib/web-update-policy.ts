import { CODEDEN_VERSION, isNewerVersion, type UpdateStatus } from "@codeden/contracts";
import { useSyncExternalStore } from "react";
import { create } from "zustand";
import type { UpdatesApi } from "@/lib/api/updates-api";
import type { Draft } from "@/stores/composer";

export const UPSTREAM_UPDATE_POLICY_DEPENDENCY = "UP0-1044" as const;

export type WebUpdatePhase = "checking" | "available" | "current" | "error" | "disabled";

export type WebUpdateSourceKind = "official-feed" | "unverified" | "disabled";

export interface WebUpdateLastSuccess {
  readonly latest: string | null;
  readonly checkedAt: string | null;
  readonly serverVersion: string | null;
}

export interface WebUpdateCheckFailure {
  readonly message: string;
  readonly atCheckedAt: string | null;
}

export interface WebReleaseNotes {
  readonly version: string;
  readonly body: string | null;
  readonly url: string;
  readonly notes: readonly string[];
}

export interface WebUpdateEvaluationInput {
  readonly webBundleVersion?: string;
  readonly snapshotServerVersion?: string | null;
  readonly status: UpdateStatus | undefined;
  readonly lastSuccess?: WebUpdateLastSuccess | null;
  readonly checkError?: string | null;
  readonly checkFailure?: WebUpdateCheckFailure | null;
  readonly isChecking?: boolean;
  readonly online?: boolean;
  readonly deferredVersion?: string | null;
  readonly noticesEnabled?: boolean;
}

export interface WebUpdateEvaluation {
  readonly phase: WebUpdatePhase;
  readonly webBundleVersion: string;
  readonly serverVersion: string | null;
  readonly targetVersion: string | null;
  readonly sourceKind: WebUpdateSourceKind;
  readonly versionMismatch: boolean;
  readonly isDeferred: boolean;
  readonly canShowRefreshGuide: boolean;
  readonly canShowSidebarNotice: boolean;
  readonly errorMessage: string | null;
  readonly lastKnownLatest: string | null;
  readonly lastCheckedAt: string | null;
  readonly upstreamDependency: typeof UPSTREAM_UPDATE_POLICY_DEPENDENCY;
}

interface UpdateNoticeState {
  deferredVersion: string | null;
  lastSuccess: WebUpdateLastSuccess | null;
  checkFailure: WebUpdateCheckFailure | null;
  sidebarNoticeOwners: number;
  deferVersion: (version: string) => void;
  clearDeferral: () => void;
  recordSuccess: (entry: WebUpdateLastSuccess) => void;
  recordFailure: (message: string, atCheckedAt: string | null) => void;
  clearFailure: () => void;
  registerSidebarNoticeOwner: () => () => void;
}

export const useUpdateNoticeStore = create<UpdateNoticeState>()((set) => ({
  deferredVersion: null,
  lastSuccess: null,
  checkFailure: null,
  sidebarNoticeOwners: 0,
  deferVersion: (version) => set({ deferredVersion: version }),
  clearDeferral: () => set({ deferredVersion: null }),
  recordSuccess: (entry) => set({ lastSuccess: entry, checkFailure: null }),
  recordFailure: (message, atCheckedAt) => set({ checkFailure: { message, atCheckedAt } }),
  clearFailure: () => set({ checkFailure: null }),
  registerSidebarNoticeOwner: () => {
    set((s) => ({ sidebarNoticeOwners: s.sidebarNoticeOwners + 1 }));
    return () => {
      set((s) => ({ sidebarNoticeOwners: Math.max(0, s.sidebarNoticeOwners - 1) }));
    };
  },
}));

function subscribeOnline(onStoreChange: () => void): () => void {
  if (typeof window === "undefined") return () => {};
  window.addEventListener("online", onStoreChange);
  window.addEventListener("offline", onStoreChange);
  return () => {
    window.removeEventListener("online", onStoreChange);
    window.removeEventListener("offline", onStoreChange);
  };
}

function getOnlineSnapshot(): boolean {
  return typeof navigator === "undefined" ? true : navigator.onLine;
}

function getServerOnlineSnapshot(): boolean {
  return true;
}

export function useBrowserOnline(): boolean {
  return useSyncExternalStore(subscribeOnline, getOnlineSnapshot, getServerOnlineSnapshot);
}

function resolveActiveCheckError(
  checkError: string | null | undefined,
  checkFailure: WebUpdateCheckFailure | null | undefined,
  status: UpdateStatus | undefined,
): string | null {
  if (checkError) return checkError;
  if (!checkFailure) return null;
  if (!status || status.error !== null) return checkFailure.message;
  if (status.checkedAt !== null && status.checkedAt !== checkFailure.atCheckedAt) {
    return null;
  }
  return checkFailure.message;
}

export function evaluateWebUpdate(input: WebUpdateEvaluationInput): WebUpdateEvaluation {
  const webBundleVersion = input.webBundleVersion ?? CODEDEN_VERSION;
  const status = input.status;
  const serverVersion = status?.current ?? input.snapshotServerVersion ?? null;
  const versionMismatch = serverVersion !== null && serverVersion !== webBundleVersion;
  const online = input.online ?? true;
  const noticesEnabled =
    input.noticesEnabled ?? (status ? status.enabled && status.mode !== "off" : true);
  const lastKnownLatest = input.lastSuccess?.latest ?? status?.latest ?? null;
  const lastCheckedAt = input.lastSuccess?.checkedAt ?? status?.checkedAt ?? null;
  const deferredVersion = input.deferredVersion ?? null;
  const activeCheckError = resolveActiveCheckError(input.checkError, input.checkFailure, status);

  const base = {
    webBundleVersion,
    serverVersion,
    versionMismatch,
    lastKnownLatest,
    lastCheckedAt,
    upstreamDependency: UPSTREAM_UPDATE_POLICY_DEPENDENCY,
  } as const;

  if (input.isChecking) {
    return {
      ...base,
      phase: "checking",
      targetVersion: null,
      sourceKind: "unverified",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: null,
    };
  }

  if (input.noticesEnabled === false || (status && (!status.enabled || status.mode === "off"))) {
    return {
      ...base,
      phase: "disabled",
      targetVersion: null,
      sourceKind: "disabled",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: null,
    };
  }

  if (!online) {
    return {
      ...base,
      phase: "error",
      targetVersion: null,
      sourceKind: "unverified",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: activeCheckError,
    };
  }

  if (activeCheckError) {
    return {
      ...base,
      phase: "error",
      targetVersion: null,
      sourceKind: "unverified",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: activeCheckError,
    };
  }

  if (!status) {
    return {
      ...base,
      phase: "error",
      targetVersion: null,
      sourceKind: "unverified",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: null,
    };
  }

  if (status.error) {
    return {
      ...base,
      phase: "error",
      targetVersion: null,
      sourceKind: "unverified",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: status.error,
    };
  }

  if (status.latest === null) {
    return {
      ...base,
      phase: "error",
      targetVersion: null,
      sourceKind: "unverified",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: null,
    };
  }

  if (isNewerVersion(status.latest, webBundleVersion)) {
    const targetVersion = status.latest;
    const isDeferred = deferredVersion === targetVersion;
    return {
      ...base,
      phase: "available",
      targetVersion,
      sourceKind: "official-feed",
      isDeferred,
      canShowRefreshGuide: true,
      canShowSidebarNotice: noticesEnabled && !isDeferred,
      errorMessage: null,
    };
  }

  return {
    ...base,
    phase: "current",
    targetVersion: null,
    sourceKind: "official-feed",
    isDeferred: false,
    canShowRefreshGuide: false,
    canShowSidebarNotice: false,
    errorMessage: null,
  };
}

export interface UpdateCheckCoordinator {
  isInFlight(): boolean;
  start(): number | null;
  isLatest(token: number): boolean;
  finish(token: number): boolean;
  invalidate(): void;
}

export function createUpdateCheckCoordinator(): UpdateCheckCoordinator {
  let latestSeq = 0;
  let activeSeq: number | null = null;
  return {
    isInFlight() {
      return activeSeq !== null;
    },
    start() {
      if (activeSeq !== null) return null;
      latestSeq += 1;
      activeSeq = latestSeq;
      return activeSeq;
    },
    isLatest(token: number) {
      return token === latestSeq;
    },
    finish(token: number) {
      if (token !== activeSeq) return false;
      activeSeq = null;
      return true;
    },
    invalidate() {
      latestSeq += 1;
      activeSeq = null;
    },
  };
}

export function parseWebReleaseNotes(raw: unknown, fallbackVersion: string): WebReleaseNotes {
  if (!raw || typeof raw !== "object") {
    return { version: fallbackVersion, body: null, url: "", notes: [] };
  }
  const obj = raw as Record<string, unknown>;
  const version =
    typeof obj.version === "string" && obj.version.trim().length > 0
      ? obj.version.trim()
      : fallbackVersion;
  const body = typeof obj.body === "string" ? obj.body : null;
  const url = typeof obj.url === "string" ? obj.url : "";
  const notes = Array.isArray(obj.notes)
    ? obj.notes
        .filter((item): item is string => typeof item === "string")
        .map((item) => item.trim())
        .filter((item) => item.length > 0)
        .slice(0, 12)
    : [];
  return { version, body, url, notes };
}

export async function fetchWebReleaseNotes(
  updatesApi: UpdatesApi,
  version: string,
): Promise<WebReleaseNotes> {
  if (updatesApi.http) {
    return updatesApi.http.get(`/updates/notes?version=${encodeURIComponent(version)}`, (raw) =>
      parseWebReleaseNotes(raw, version),
    );
  }
  const fallback = await updatesApi.notes(version);
  return parseWebReleaseNotes(fallback, version);
}

export function extractReleaseNoteBullets(
  body: string | null | undefined,
  notes?: readonly string[] | null,
): string[] {
  if (body) {
    const lines = body
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
    const bullets = lines
      .filter((line) => /^[-*•]\s+/.test(line))
      .map((line) => line.replace(/^[-*•]\s+/, "").trim())
      .filter((line) => line.length > 0);
    if (bullets.length > 0) return bullets.slice(0, 12);
    const nonHeadings = lines.filter((line) => !line.startsWith("#")).slice(0, 6);
    if (nonHeadings.length > 0) return nonHeadings;
  }
  if (notes && notes.length > 0) {
    return notes
      .map((line) => line.trim())
      .filter((line) => line.length > 0)
      .slice(0, 12);
  }
  return [];
}

export interface UnsavedWorkSummary {
  readonly draftCount: number;
  readonly attachmentCount: number;
  readonly hasUnsavedWork: boolean;
}

export function summarizeUnsavedWork(drafts: Record<string, Draft>): UnsavedWorkSummary {
  let draftCount = 0;
  let attachmentCount = 0;
  for (const draft of Object.values(drafts)) {
    const hasText = draft.text.trim().length > 0;
    const count = draft.attachments.length;
    if (hasText || count > 0) {
      draftCount += 1;
      attachmentCount += count;
    }
  }
  return {
    draftCount,
    attachmentCount,
    hasUnsavedWork: draftCount > 0 || attachmentCount > 0,
  };
}
