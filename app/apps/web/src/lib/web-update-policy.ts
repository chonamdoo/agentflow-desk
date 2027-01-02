import { CODEDEN_VERSION, isNewerVersion, type UpdateStatus } from "@codeden/contracts";
import { create } from "zustand";
import { serverOrigin } from "@/lib/api";
import type { UpdatesApi } from "@/lib/api/updates-api";
import { useBrowserOnline } from "@/lib/browser-online";
import type { BotDraftEntry } from "@/stores/bot-drafts";
import type { Draft } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";

export { useBrowserOnline };

export const UPSTREAM_UPDATE_POLICY_DEPENDENCY = "UP0-1044" as const;

export type WebUpdatePhase =
  | "checking"
  | "available"
  | "current"
  | "unverified"
  | "offline"
  | "error"
  | "disabled";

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

const DEFERRED_UPDATES_STORAGE_PREFIX = "af.update-notice.deferred.v1:";

function resolveDeferredStorageKey(
  hostKey: string,
  conn: {
    readonly auth: string;
    readonly accountScope: string | null;
  } = useConnectionStore.getState(),
): string | null {
  if (conn.auth === "unauthorized") return null;
  const account = conn.accountScope ?? "default";
  return `${DEFERRED_UPDATES_STORAGE_PREFIX}${encodeURIComponent(serverOrigin)}|${encodeURIComponent(hostKey)}|${encodeURIComponent(account)}`;
}

function readDeferredByItem(storageKey: string | null): Record<string, string> {
  if (!storageKey || typeof window === "undefined") return {};
  try {
    const raw = window.localStorage.getItem(storageKey);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<string, string> = {};
    for (const [key, value] of Object.entries(parsed)) {
      if (typeof value === "string" && value.trim().length > 0) {
        out[key] = value;
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeDeferredByItem(storageKey: string | null, items: Record<string, string>): void {
  if (!storageKey || typeof window === "undefined") return;
  try {
    if (Object.keys(items).length === 0) {
      window.localStorage.removeItem(storageKey);
    } else {
      window.localStorage.setItem(storageKey, JSON.stringify(items));
    }
  } catch {
    return;
  }
}

interface UpdateNoticeState {
  activeHostKey: string | null;
  activeStorageKey: string | null;
  deferredVersion: string | null;
  deferredByItem: Record<string, string>;
  lastSuccess: WebUpdateLastSuccess | null;
  checkFailure: WebUpdateCheckFailure | null;
  sidebarNoticeOwners: number;
  ensureHost: (hostKey: string) => void;
  deferVersion: (version: string) => void;
  clearDeferral: () => void;
  deferItem: (itemKey: string, version: string) => void;
  clearItemDeferral: (itemKey: string) => void;
  recordSuccess: (entry: WebUpdateLastSuccess, expectedHostKey?: string) => void;
  recordFailure: (message: string, atCheckedAt: string | null, expectedHostKey?: string) => void;
  clearFailure: () => void;
  registerSidebarNoticeOwner: () => () => void;
}

export const useUpdateNoticeStore = create<UpdateNoticeState>()((set) => ({
  activeHostKey: null,
  activeStorageKey: null,
  deferredVersion: null,
  deferredByItem: {},
  lastSuccess: null,
  checkFailure: null,
  sidebarNoticeOwners: 0,
  ensureHost: (hostKey) =>
    set((s) => {
      const storageKey = resolveDeferredStorageKey(hostKey);
      if (s.activeHostKey === hostKey && s.activeStorageKey === storageKey) return s;
      const restored = readDeferredByItem(storageKey);
      return {
        activeHostKey: hostKey,
        activeStorageKey: storageKey,
        deferredVersion: restored.app ?? restored[`${hostKey}|app`] ?? null,
        deferredByItem: restored,
        lastSuccess: null,
        checkFailure: null,
      };
    }),
  deferVersion: (version) =>
    set((s) => {
      const hostKey = s.activeHostKey ?? useConnectionStore.getState().hostInstanceId ?? "local";
      const storageKey = resolveDeferredStorageKey(hostKey);
      if (!storageKey) return s;
      const next = { ...s.deferredByItem, app: version, [`${hostKey}|app`]: version };
      writeDeferredByItem(storageKey, next);
      return {
        activeHostKey: hostKey,
        activeStorageKey: storageKey,
        deferredVersion: version,
        deferredByItem: next,
      };
    }),
  clearDeferral: () =>
    set((s) => {
      const hostKey = s.activeHostKey ?? useConnectionStore.getState().hostInstanceId ?? "local";
      const storageKey = resolveDeferredStorageKey(hostKey);
      const next = { ...s.deferredByItem };
      delete next.app;
      delete next[`${hostKey}|app`];
      writeDeferredByItem(storageKey, next);
      return { deferredVersion: null, deferredByItem: next };
    }),
  deferItem: (itemKey, version) =>
    set((s) => {
      const hostKey = s.activeHostKey ?? useConnectionStore.getState().hostInstanceId ?? "local";
      const storageKey = resolveDeferredStorageKey(hostKey);
      if (!storageKey) return s;
      const next = { ...s.deferredByItem, [itemKey]: version };
      writeDeferredByItem(storageKey, next);
      return {
        activeHostKey: hostKey,
        activeStorageKey: storageKey,
        deferredVersion:
          itemKey === "app" || itemKey === `${hostKey}|app` ? version : s.deferredVersion,
        deferredByItem: next,
      };
    }),
  clearItemDeferral: (itemKey) =>
    set((s) => {
      const hostKey = s.activeHostKey ?? useConnectionStore.getState().hostInstanceId ?? "local";
      const storageKey = resolveDeferredStorageKey(hostKey);
      const next = { ...s.deferredByItem };
      delete next[itemKey];
      writeDeferredByItem(storageKey, next);
      return {
        deferredVersion:
          itemKey === "app" || itemKey === `${hostKey}|app` ? null : s.deferredVersion,
        deferredByItem: next,
      };
    }),
  recordSuccess: (entry, expectedHostKey) =>
    set((s) => {
      if (expectedHostKey !== undefined && s.activeHostKey !== expectedHostKey) {
        return s;
      }
      return {
        lastSuccess: {
          ...entry,
          latest: entry.latest && isStrictSemver(entry.latest) ? entry.latest : null,
        },
        checkFailure: null,
      };
    }),
  recordFailure: (message, atCheckedAt, expectedHostKey) =>
    set((s) => {
      if (expectedHostKey !== undefined && s.activeHostKey !== expectedHostKey) {
        return s;
      }
      return { checkFailure: { message, atCheckedAt } };
    }),
  clearFailure: () => set({ checkFailure: null }),
  registerSidebarNoticeOwner: () => {
    set((s) => ({ sidebarNoticeOwners: s.sidebarNoticeOwners + 1 }));
    return () => {
      set((s) => ({ sidebarNoticeOwners: Math.max(0, s.sidebarNoticeOwners - 1) }));
    };
  },
}));

useUpdateNoticeStore.getState().ensureHost(useConnectionStore.getState().hostInstanceId ?? "local");
useConnectionStore.subscribe((state, prev) => {
  const nextHost = state.hostInstanceId ?? "local";
  const prevHost = prev.hostInstanceId ?? "local";
  if (
    nextHost !== prevHost ||
    state.accountScope !== prev.accountScope ||
    state.auth !== prev.auth
  ) {
    useUpdateNoticeStore.getState().ensureHost(nextHost);
  }
});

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

const SEMVER_IDENT_RE = /^[A-Za-z0-9-]+$/;
const SEMVER_DIGITS_RE = /^[0-9]+$/;

function normalizeSemverForCompare(raw: string): string {
  const trimmed = raw.trim().replace(/^[vV]/, "");
  const plusIndex = trimmed.indexOf("+");
  return plusIndex >= 0 ? trimmed.slice(0, plusIndex) : trimmed;
}

export function isStrictSemver(raw: string): boolean {
  const trimmed = raw.trim();
  const withoutPrefix =
    trimmed.startsWith("v") || trimmed.startsWith("V") ? trimmed.slice(1) : trimmed;
  if (withoutPrefix.length === 0 || withoutPrefix.length > 128) {
    return false;
  }
  const plusIndex = withoutPrefix.indexOf("+");
  const main = plusIndex >= 0 ? withoutPrefix.slice(0, plusIndex) : withoutPrefix;
  const build = plusIndex >= 0 ? withoutPrefix.slice(plusIndex + 1) : null;
  if (build !== null) {
    if (build.length === 0 || !build.split(".").every((seg) => SEMVER_IDENT_RE.test(seg))) {
      return false;
    }
  }
  const dashIndex = main.indexOf("-");
  const core = dashIndex >= 0 ? main.slice(0, dashIndex) : main;
  const pre = dashIndex >= 0 ? main.slice(dashIndex + 1) : null;
  const coreParts = core.split(".");
  if (coreParts.length < 2 || coreParts.length > 3) {
    return false;
  }
  for (const seg of coreParts) {
    if (!SEMVER_DIGITS_RE.test(seg)) return false;
    const parsed = Number(seg);
    if (!Number.isSafeInteger(parsed) || parsed < 0) return false;
  }
  if (pre !== null) {
    if (pre.length === 0 || !pre.split(".").every((seg) => SEMVER_IDENT_RE.test(seg))) {
      return false;
    }
  }
  return true;
}

function sanitizeReleaseUrl(raw: unknown): string {
  if (typeof raw !== "string") return "";
  const trimmed = raw.trim();
  if (trimmed.length === 0) return "";
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "http:" || parsed.protocol === "https:") {
      return parsed.toString();
    }
    return "";
  } catch {
    return "";
  }
}

export function evaluateWebUpdate(input: WebUpdateEvaluationInput): WebUpdateEvaluation {
  const webBundleVersion = input.webBundleVersion ?? CODEDEN_VERSION;
  const status = input.status;
  const serverVersion = status?.current ?? input.snapshotServerVersion ?? null;
  const versionMismatch = serverVersion !== null && serverVersion !== webBundleVersion;
  const online = input.online ?? true;
  const noticesEnabled =
    input.noticesEnabled ?? (status ? status.enabled && status.mode !== "off" : true);
  const validStatusLatest = status?.latest && isStrictSemver(status.latest) ? status.latest : null;
  const validLastSuccessLatest =
    input.lastSuccess?.latest && isStrictSemver(input.lastSuccess.latest)
      ? input.lastSuccess.latest
      : null;
  const lastKnownLatest = validLastSuccessLatest ?? validStatusLatest ?? null;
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

  if (status && (!status.enabled || status.mode === "off")) {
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
      phase: "offline",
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
      phase: "unverified",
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

  if (
    status.latest === null ||
    !isStrictSemver(status.latest) ||
    !isStrictSemver(webBundleVersion)
  ) {
    return {
      ...base,
      phase: "unverified",
      targetVersion: null,
      sourceKind: "unverified",
      isDeferred: false,
      canShowRefreshGuide: false,
      canShowSidebarNotice: false,
      errorMessage: null,
    };
  }

  if (
    isNewerVersion(
      normalizeSemverForCompare(status.latest),
      normalizeSemverForCompare(webBundleVersion),
    )
  ) {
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
  const url = sanitizeReleaseUrl(obj.url);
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

export interface UnsavedWorkScope {
  readonly locked: boolean;
  readonly host: string;
  readonly account: string | null;
}

export function resolveCurrentUnsavedWorkScope(
  connection: {
    readonly auth: string;
    readonly checkingDrafts: boolean;
    readonly hostInstanceId: string | null;
    readonly accountScope: string | null;
  },
  origin = serverOrigin,
): UnsavedWorkScope {
  return {
    locked: connection.auth === "unauthorized" || connection.checkingDrafts,
    host: `${origin}|${connection.hostInstanceId ?? "local"}`,
    account: connection.auth === "unauthorized" ? null : (connection.accountScope ?? "default"),
  };
}

function matchesBotDraftScope(scopeKey: string, scope: UnsavedWorkScope): boolean {
  if (scope.locked || scope.account === null) return false;
  try {
    const parsed: unknown = JSON.parse(scopeKey);
    if (!Array.isArray(parsed) || parsed.length !== 3) return false;
    const [entryHost, entryAccount, entryTarget] = parsed;
    return (
      typeof entryHost === "string" &&
      typeof entryAccount === "string" &&
      typeof entryTarget === "string" &&
      entryTarget.startsWith("bot:") &&
      entryHost === scope.host &&
      entryAccount === scope.account
    );
  } catch {
    return false;
  }
}

export function summarizeUnsavedWork(
  drafts: Record<string, Draft>,
  botEntries?: Record<string, Pick<BotDraftEntry, "text" | "attachments">>,
  scope?: UnsavedWorkScope,
): UnsavedWorkSummary {
  if (scope?.locked) {
    return { draftCount: 0, attachmentCount: 0, hasUnsavedWork: false };
  }
  let draftCount = 0;
  let attachmentCount = 0;
  for (const draft of Object.values(drafts)) {
    const hasText = draft.text.length > 0;
    const count = draft.attachments.length;
    if (hasText || count > 0) {
      draftCount += 1;
      attachmentCount += count;
    }
  }
  if (botEntries && scope) {
    for (const [scopeKey, entry] of Object.entries(botEntries)) {
      if (!matchesBotDraftScope(scopeKey, scope)) continue;
      const hasText = entry.text.length > 0;
      const count = entry.attachments.length;
      if (hasText || count > 0) {
        draftCount += 1;
        attachmentCount += count;
      }
    }
  }
  return {
    draftCount,
    attachmentCount,
    hasUnsavedWork: draftCount > 0 || attachmentCount > 0,
  };
}

export interface ConfirmedToolUpdateEntry {
  readonly itemKey: string;
  readonly provider: string;
  readonly latestVersion: string;
  readonly executablePath?: string | null;
}

export interface ConfirmedUpdateNoticeSummary {
  readonly hasUpdate: boolean;
  readonly appVersion: string | null;
  readonly toolUpdates: readonly ConfirmedToolUpdateEntry[];
  readonly accessibleLabel: string | null;
}

export function collectConfirmedToolUpdates(
  summaryItems: UpdateStatus["cliUpdateSummary"],
  deferredByItem: Record<string, string>,
  hostKey = "local",
): ConfirmedToolUpdateEntry[] {
  if (!summaryItems || summaryItems.length === 0) return [];
  const seenProviders = new Set<string>();
  const out: ConfirmedToolUpdateEntry[] = [];
  for (const item of summaryItems) {
    if (item.displayState !== "update_available") continue;
    const latest = item.latestVersion?.trim();
    if (!latest) continue;
    const providerKey = item.provider.trim().toLowerCase();
    if (!providerKey || seenProviders.has(providerKey)) continue;
    const itemKey = `cli:${providerKey}`;
    const scopedKey = `${hostKey}|${itemKey}`;
    if (deferredByItem[scopedKey] === latest || deferredByItem[itemKey] === latest) continue;
    seenProviders.add(providerKey);
    out.push({
      itemKey,
      provider: item.provider,
      latestVersion: latest,
    });
  }
  return out;
}

export function summarizeConfirmedUpdateNotice(input: {
  readonly evaluation: WebUpdateEvaluation;
  readonly status: UpdateStatus | undefined;
  readonly deferredByItem: Record<string, string>;
  readonly hostKey?: string;
  readonly noticesEnabled: boolean;
  readonly online: boolean;
  readonly isKo?: boolean;
}): ConfirmedUpdateNoticeSummary {
  if (!input.noticesEnabled || !input.online) {
    return { hasUpdate: false, appVersion: null, toolUpdates: [], accessibleLabel: null };
  }
  const appVersion = input.evaluation.canShowSidebarNotice ? input.evaluation.targetVersion : null;
  const toolUpdates = collectConfirmedToolUpdates(
    input.status?.cliUpdateSummary,
    input.deferredByItem,
    input.hostKey ?? "local",
  );
  const hasUpdate = appVersion !== null || toolUpdates.length > 0;
  if (!hasUpdate) {
    return { hasUpdate: false, appVersion: null, toolUpdates: [], accessibleLabel: null };
  }
  const isKo = input.isKo ?? true;
  const hasApp = appVersion !== null;
  const hasCli = toolUpdates.length > 0;
  const accessibleLabel =
    hasApp && hasCli
      ? isKo
        ? "앱과 CLI 업데이트 있음"
        : "App and CLI updates available"
      : hasCli
        ? isKo
          ? "CLI 업데이트 있음"
          : "CLI update available"
        : isKo
          ? "확인된 새 버전 업데이트 있음"
          : "Confirmed update available";
  return { hasUpdate: true, appVersion, toolUpdates, accessibleLabel };
}
