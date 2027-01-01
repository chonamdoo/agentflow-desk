import {
  AutonomyLevel,
  ImageMediaType,
  MAX_ATTACHMENTS_PER_MESSAGE,
  MAX_CHECK_ROUNDS,
  ProjectMaterialKind,
  ProjectMaterialSha256,
  QuoteRef,
  RECALL_MAX_EXCLUDED_MEMORY_IDS,
  RECALL_MAX_QUOTE_REFS,
  ReasoningEffort,
} from "@codeden/contracts";
import { z } from "zod";
import { create } from "zustand";
import {
  serializeSegments,
  syncSegmentsWithAttachments,
} from "@/components/composer/composer-document";
import webPackage from "../../package.json" with { type: "json" };
import type { ComposerAttachment, Draft } from "./composer";
import { forgetAllComposerFocus } from "./composer-reload-focus";
import { type DraftScope, useConnectionStore } from "./connection";
import type { NewSessionDraft } from "./new-session";

export const COMPOSER_SCOPED_DRAFT_STORAGE_KEY = "agentflow.session-drafts";
export const MAX_PERSISTED_ATTACHMENT_BYTES = 512 * 1024;
export const MAX_PERSISTED_TOTAL_ATTACHMENT_BYTES = 1024 * 1024;
export const MAX_PERSISTED_ATTACHMENTS_PER_DRAFT = MAX_ATTACHMENTS_PER_MESSAGE;

export type DraftStorageWarning = "quota_exceeded" | "cap_exceeded" | "unavailable" | null;

export interface DraftBundle {
  drafts: Record<string, Draft>;
  newSessions: Record<string, NewSessionDraft>;
}

const attachment = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("image"),
    id: z.string().min(1),
    name: z.string().min(1),
    mediaType: ImageMediaType,
    data: z.base64(),
  }),
  z.object({
    type: z.literal("file"),
    id: z.string().min(1),
    name: z.string().min(1),
    path: z.string().min(1),
    mediaType: z.string().optional(),
    data: z.base64().optional(),
  }),
]);

const issueRef = z.object({
  repo: z.string().min(1),
  number: z.int().positive(),
  title: z.string(),
  syncedAt: z.string().nullable(),
});

const materialRef = z.object({
  id: z.string().min(1),
  projectId: z.string().min(1),
  sha256: ProjectMaterialSha256,
  kind: ProjectMaterialKind,
  relPath: z.string(),
  title: z.string(),
});

const segment = z.discriminatedUnion("kind", [
  z.object({ kind: z.literal("text"), text: z.string() }),
  z.object({ kind: z.literal("chip"), id: z.string().min(1) }),
]);

const envelope = z.object({
  v: z.literal(2),
  origin: z.string().min(1),
  hostEnvironmentId: z.string().min(1),
  accountScope: z.string().min(1).nullable(),
  deviceId: z.string().min(1).nullable(),
  drafts: z.record(
    z.string().min(1),
    z.object({
      text: z.string(),
      segments: z.array(segment).optional(),
      recipient: z.object({ id: z.string().min(1), createdAt: z.string().min(1) }).optional(),
      pmIssue: issueRef.optional(),
      attachments: z.array(attachment).max(MAX_PERSISTED_ATTACHMENTS_PER_DRAFT),
    }),
  ),
  newSessions: z.record(
    z.string().min(1),
    z.object({
      workKey: z.string(),
      starterIssue: issueRef.nullish(),
      materialRef: materialRef.nullish().catch(undefined),
      quoteRefs: z
        .array(QuoteRef)
        .max(RECALL_MAX_QUOTE_REFS)
        .readonly()
        .optional()
        .catch(undefined),
      excludedMemoryIds: z
        .array(z.string().min(1))
        .max(RECALL_MAX_EXCLUDED_MEMORY_IDS)
        .readonly()
        .optional()
        .catch(undefined),
      choice: z.object({
        provider: z.string().nullable(),
        accountId: z.string().nullish(),
        model: z.string().nullable(),
        effort: ReasoningEffort.nullable(),
        serviceTier: z.string().min(1).nullish(),
        autonomy: AutonomyLevel.nullable(),
        planMode: z.boolean(),
        untilChecksPass: z.boolean().optional(),
        checkRounds: z.int().min(1).max(MAX_CHECK_ROUNDS).optional(),
      }),
    }),
  ),
});

export const useComposerDraftAuthEpoch = create<number>(() => 1);
export const getComposerDraftAuthEpoch = useComposerDraftAuthEpoch.getState;

export function sameDraftScope(a: DraftScope, b: DraftScope): boolean {
  return (
    a.origin === b.origin &&
    a.hostEnvironmentId === b.hostEnvironmentId &&
    a.accountScope === b.accountScope &&
    a.deviceId === b.deviceId
  );
}

function storage(): Storage | undefined {
  try {
    return globalThis.sessionStorage;
  } catch {
    return undefined;
  }
}

const legacyStorageScope = webPackage.name.slice(1, webPackage.name.indexOf("/"));

export function clearLegacyComposerLocalStorage(): void {
  try {
    globalThis.localStorage?.removeItem(`${legacyStorageScope}.composer`);
    globalThis.localStorage?.removeItem(`${legacyStorageScope}.new-session`);
  } catch {
    return;
  }
}

function removeEnvelope() {
  try {
    storage()?.removeItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
  } catch {
    return;
  }
}

export function removeScopedComposerDraftStorage(): void {
  clearLegacyComposerLocalStorage();
  removeEnvelope();
  forgetAllComposerFocus();
}

export function clearScopedComposerDraftStorage(): void {
  useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
  removeScopedComposerDraftStorage();
}

function attachmentBytes(data: string | undefined): number {
  if (!data) return 0;
  const padding = data.endsWith("==") ? 2 : data.endsWith("=") ? 1 : 0;
  return Math.floor((data.length * 3) / 4) - padding;
}

function readEnvelope(store: Storage) {
  let raw: string | null;
  try {
    raw = store.getItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY);
  } catch {
    return null;
  }
  if (!raw) return null;
  try {
    return envelope.parse(JSON.parse(raw));
  } catch {
    removeEnvelope();
    return null;
  }
}

function writeEnvelope(store: Storage, saved: z.infer<typeof envelope>): DraftStorageWarning {
  if (!Object.keys(saved.drafts).length && !Object.keys(saved.newSessions).length) {
    removeEnvelope();
    return null;
  }
  try {
    store.setItem(COMPOSER_SCOPED_DRAFT_STORAGE_KEY, JSON.stringify(saved));
    return null;
  } catch {
    return "quota_exceeded";
  }
}

export function readScopedComposerDrafts(): DraftBundle | null {
  const { auth, draftScope } = useConnectionStore.getState();
  if (auth !== "ok" || !draftScope) return null;
  const store = storage();
  const saved = store && readEnvelope(store);
  if (!saved) return null;
  if (!sameDraftScope(saved, draftScope)) {
    removeEnvelope();
    return null;
  }
  let total = 0;
  const drafts: Record<string, Draft> = {};
  for (const [key, draft] of Object.entries(saved.drafts)) {
    const attachments: ComposerAttachment[] = [];
    for (const item of draft.attachments) {
      const bytes = attachmentBytes(item.data);
      total += bytes;
      if (bytes > MAX_PERSISTED_ATTACHMENT_BYTES || total > MAX_PERSISTED_TOTAL_ATTACHMENT_BYTES) {
        removeEnvelope();
        return null;
      }
      attachments.push(
        item.type === "image"
          ? { ...item, previewUrl: `data:${item.mediaType};base64,${item.data}` }
          : item,
      );
    }
    const { segments, ...rest } = draft;
    if (segments !== undefined) {
      const synced = syncSegmentsWithAttachments(segments, attachments);
      const hasChip = synced.some((seg) => seg.kind === "chip");
      drafts[key] = hasChip
        ? { ...rest, text: serializeSegments(synced, attachments), segments: synced, attachments }
        : { ...rest, text: serializeSegments(synced, attachments), attachments };
    } else {
      drafts[key] = { ...rest, attachments };
    }
  }
  return { drafts, newSessions: saved.newSessions };
}

export function writeScopedComposerDrafts(
  draftScope: DraftScope,
  { drafts, newSessions }: DraftBundle,
): DraftStorageWarning {
  const store = storage();
  if (!store) return "unavailable";
  const kept: z.infer<typeof envelope>["drafts"] = {};
  let total = 0;
  let capped = false;
  for (const [key, draft] of Object.entries(drafts)) {
    const attachments: z.infer<typeof attachment>[] = [];
    for (const item of draft.attachments) {
      const bytes = attachmentBytes(item.data);
      if (
        attachments.length >= MAX_PERSISTED_ATTACHMENTS_PER_DRAFT ||
        bytes > MAX_PERSISTED_ATTACHMENT_BYTES ||
        total + bytes > MAX_PERSISTED_TOTAL_ATTACHMENT_BYTES
      ) {
        capped = true;
        continue;
      }
      total += bytes;
      if (item.type === "image") {
        const { previewUrl: _preview, ...image } = item;
        attachments.push(image);
      } else {
        attachments.push(item);
      }
    }
    if (draft.text || attachments.length || draft.pmIssue || draft.recipient) {
      const { segments, ...rest } = draft;
      if (segments !== undefined) {
        const synced = syncSegmentsWithAttachments(
          segments,
          attachments.map((item) =>
            item.type === "image"
              ? { ...item, previewUrl: `data:${item.mediaType};base64,${item.data}` }
              : item,
          ),
        );
        const text = serializeSegments(
          synced,
          attachments.map((item) =>
            item.type === "image"
              ? { ...item, previewUrl: `data:${item.mediaType};base64,${item.data}` }
              : item,
          ),
        );
        const hasChip = synced.some((seg) => seg.kind === "chip");
        kept[key] = hasChip
          ? { ...rest, text, segments: synced, attachments }
          : { ...rest, text, attachments };
      } else {
        kept[key] = { ...rest, attachments };
      }
    }
  }
  const warning = writeEnvelope(store, { v: 2, ...draftScope, drafts: kept, newSessions });
  return warning ?? (capped ? "cap_exceeded" : null);
}
