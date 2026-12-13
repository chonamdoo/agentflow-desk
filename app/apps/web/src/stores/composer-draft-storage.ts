import type { ComposerAttachment, Draft } from "./composer";
import { useConnectionStore } from "./connection";

export const COMPOSER_SCOPED_DRAFT_STORAGE_KEY = "agentflow.session-drafts";
export const LEGACY_COMPOSER_LOCAL_STORAGE_SUFFIX = ".composer";
export const MAX_PERSISTED_ATTACHMENT_BYTES = 512 * 1024;
export const MAX_PERSISTED_TOTAL_ATTACHMENT_BYTES = 1024 * 1024;
export const MAX_PERSISTED_ATTACHMENTS_PER_DRAFT = 5;

export type DraftStorageWarning = "quota_exceeded" | "cap_exceeded" | null;

export interface DraftScopeSnapshot {
  readonly origin: string;
  readonly hostInstanceId: string | null;
  readonly hostEnvironmentId: string | null;
  readonly accountScope: string | null;
}

interface PersistedScopedDraftEnvelope {
  readonly v: 1;
  readonly origin: string;
  readonly hostInstanceId: string | null;
  readonly hostEnvironmentId?: string | null;
  readonly accountScope: string | null;
  readonly epoch: number;
  readonly drafts: Record<string, Draft>;
}

let draftAuthEpoch = 1;
let hydratedDraftScope: DraftScopeSnapshot | null = null;

export function resolveComposerOrigin(): string {
  const configured = import.meta.env.VITE_CODEDEN_SERVER as string | undefined;
  if (configured) return configured;
  return typeof globalThis.location !== "undefined" ? globalThis.location.origin : "";
}

function getSessionStorage(): Storage | null {
  try {
    return typeof globalThis.sessionStorage === "undefined" ? null : globalThis.sessionStorage;
  } catch {
    return null;
  }
}

export function isSessionStorageAvailable(): boolean {
  return getSessionStorage() !== null;
}

export function clearLegacyComposerLocalStorage(): void {
  try {
    if (typeof globalThis.localStorage === "undefined") return;
    for (let i = globalThis.localStorage.length - 1; i >= 0; i -= 1) {
      const key = globalThis.localStorage.key(i);
      if (key?.endsWith(LEGACY_COMPOSER_LOCAL_STORAGE_SUFFIX)) {
        globalThis.localStorage.removeItem(key);
      }
    }
  } catch {
    return;
  }
}

export function estimateBase64Bytes(data: string | undefined): number {
  if (!data) return 0;
  const trimmed = data.trim();
  if (trimmed.length === 0) return 0;
  const padding = trimmed.endsWith("==") ? 2 : trimmed.endsWith("=") ? 1 : 0;
  return Math.max(0, Math.floor((trimmed.length * 3) / 4) - padding);
}

function isValidPersistedAttachment(value: unknown): value is ComposerAttachment {
  if (!value || typeof value !== "object") return false;
  const item = value as Record<string, unknown>;
  if (typeof item.id !== "string" || item.id.length === 0) return false;
  if (typeof item.name !== "string" || item.name.length === 0) return false;
  if (item.type === "image") {
    return (
      typeof item.mediaType === "string" &&
      typeof item.data === "string" &&
      typeof item.previewUrl === "string" &&
      item.previewUrl.startsWith("data:image/") &&
      estimateBase64Bytes(item.data) <= MAX_PERSISTED_ATTACHMENT_BYTES
    );
  }
  if (item.type === "file") {
    if (typeof item.path !== "string" || item.path.length === 0) return false;
    if (item.mediaType !== undefined && typeof item.mediaType !== "string") return false;
    if (item.data !== undefined && typeof item.data !== "string") return false;
    return estimateBase64Bytes(item.data) <= MAX_PERSISTED_ATTACHMENT_BYTES;
  }
  return false;
}

function sanitizeScopedDrafts(drafts: Record<string, Draft>): {
  scoped: Record<string, Draft>;
  capExceeded: boolean;
} {
  const scoped: Record<string, Draft> = {};
  let totalBytes = 0;
  let capExceeded = false;

  for (const [key, draft] of Object.entries(drafts)) {
    if (!key) continue;
    const text = typeof draft.text === "string" ? draft.text : "";
    const rawAttachments = Array.isArray(draft.attachments) ? draft.attachments : [];
    const kept: ComposerAttachment[] = [];

    for (const item of rawAttachments) {
      if (kept.length >= MAX_PERSISTED_ATTACHMENTS_PER_DRAFT) {
        capExceeded = true;
        continue;
      }
      if (!isValidPersistedAttachment(item)) {
        capExceeded = true;
        continue;
      }
      const bytes = estimateBase64Bytes(item.data);
      if (bytes > MAX_PERSISTED_ATTACHMENT_BYTES) {
        capExceeded = true;
        continue;
      }
      if (totalBytes + bytes > MAX_PERSISTED_TOTAL_ATTACHMENT_BYTES) {
        capExceeded = true;
        continue;
      }
      kept.push(item);
      totalBytes += bytes;
    }

    if (text.length > 0 || kept.length > 0) {
      scoped[key] = { text, attachments: kept };
    }
  }

  return { scoped, capExceeded };
}

function buildTextOnlyDrafts(drafts: Record<string, Draft>): Record<string, Draft> {
  const textOnly: Record<string, Draft> = {};
  for (const [key, draft] of Object.entries(drafts)) {
    if (key && typeof draft.text === "string" && draft.text.length > 0) {
      textOnly[key] = { text: draft.text, attachments: [] };
    }
  }
  return textOnly;
}

export function writeScopedComposerDrafts(drafts: Record<string, Draft>): DraftStorageWarning {
  const storage = getSessionStorage();
  if (!storage) return null;
  const conn = useConnectionStore.getState();
  if (conn.auth === "unauthorized") {
    try {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    } catch {
      return null;
    }
    return null;
  }

  const { scoped, capExceeded } = sanitizeScopedDrafts(drafts);
  if (Object.keys(scoped).length === 0) {
    try {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    } catch {
      return null;
    }
    return capExceeded ? "cap_exceeded" : null;
  }

  const envelope: PersistedScopedDraftEnvelope = {
    v: 1,
    origin: resolveComposerOrigin(),
    hostInstanceId: conn.hostInstanceId ?? hydratedDraftScope?.hostInstanceId ?? null,
    hostEnvironmentId: conn.hostEnvironmentId ?? hydratedDraftScope?.hostEnvironmentId ?? null,
    accountScope: conn.accountScope ?? hydratedDraftScope?.accountScope ?? null,
    epoch: draftAuthEpoch,
    drafts: scoped,
  };

  try {
    storage.setItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY, JSON.stringify(envelope));
    return capExceeded ? "cap_exceeded" : null;
  } catch {
    const textOnly = buildTextOnlyDrafts(drafts);
    if (Object.keys(textOnly).length > 0) {
      try {
        storage.setItem(
          COMPOSER_SCOPED_DRAFT_STORAGE_KEY,
          JSON.stringify({ ...envelope, drafts: textOnly }),
        );
      } catch {
        try {
          storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
        } catch {
          return "quota_exceeded";
        }
      }
    } else {
      try {
        storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
      } catch {
        return "quota_exceeded";
      }
    }
    return "quota_exceeded";
  }
}

export function readScopedComposerDrafts(): Record<string, Draft> {
  const storage = getSessionStorage();
  if (!storage) return {};
  const conn = useConnectionStore.getState();
  if (conn.auth === "unauthorized") {
    try {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    } catch {
      return {};
    }
    return {};
  }

  let raw: string | null = null;
  try {
    raw = storage.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
  } catch {
    return {};
  }
  if (!raw) return {};

  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
      return {};
    }
    const envelope = parsed as Partial<PersistedScopedDraftEnvelope>;
    if (
      envelope.v !== 1 ||
      envelope.origin !== resolveComposerOrigin() ||
      !envelope.drafts ||
      typeof envelope.drafts !== "object" ||
      Array.isArray(envelope.drafts)
    ) {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
      return {};
    }
    const envelopeEnvironmentId =
      typeof envelope.hostEnvironmentId === "string" && envelope.hostEnvironmentId.length > 0
        ? envelope.hostEnvironmentId
        : null;
    if (
      conn.hostEnvironmentId !== null &&
      envelopeEnvironmentId !== null &&
      envelopeEnvironmentId !== conn.hostEnvironmentId
    ) {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
      return {};
    }
    if (
      conn.hostEnvironmentId === null &&
      envelopeEnvironmentId === null &&
      conn.hostInstanceId !== null &&
      envelope.hostInstanceId !== null &&
      envelope.hostInstanceId !== conn.hostInstanceId
    ) {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
      return {};
    }
    if (
      conn.accountScope !== null &&
      envelope.accountScope !== null &&
      envelope.accountScope !== conn.accountScope
    ) {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
      return {};
    }

    hydratedDraftScope = {
      origin: envelope.origin,
      hostInstanceId: envelope.hostInstanceId ?? null,
      hostEnvironmentId: envelopeEnvironmentId,
      accountScope: envelope.accountScope ?? null,
    };

    const { scoped } = sanitizeScopedDrafts(envelope.drafts);
    return scoped;
  } catch {
    try {
      storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
    } catch {
      return {};
    }
    return {};
  }
}

export function clearScopedComposerDraftStorage(): void {
  draftAuthEpoch += 1;
  hydratedDraftScope = null;
  clearLegacyComposerLocalStorage();
  const storage = getSessionStorage();
  if (!storage) return;
  try {
    storage.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
  } catch {
    return;
  }
}

export function getHydratedDraftScope(): DraftScopeSnapshot | null {
  return hydratedDraftScope;
}

export function getComposerDraftAuthEpoch(): number {
  return draftAuthEpoch;
}
