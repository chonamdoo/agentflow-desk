import { create } from "zustand";
import type { BotModelSelection } from "@/components/bots/bots-api";
import {
  type ComposerSegment,
  syncSegmentsWithAttachments,
} from "@/components/composer/composer-document";
import { serverOrigin } from "@/lib/api";
import { isViewOnlyReason } from "@/lib/view-only";
import { useBotConversationSendStore } from "./bot-conversation-send";
import type { ComposerAttachment } from "./composer";
import { sameDraftScope, useComposerDraftAuthEpoch } from "./composer-draft-storage";
import { draftsLocked, useConnectionStore } from "./connection";

export interface BotDraftHandle {
  readonly scopeKey: string;
  readonly botId: string;
  readonly authEpoch: number;
  readonly editGen: number;
}

export interface BotDraftEntry {
  readonly text: string;
  readonly caret: number;
  readonly wasFocused: boolean;
  readonly attachments: readonly ComposerAttachment[];
  readonly segments?: readonly ComposerSegment[];
  readonly generation: number;
  readonly failedSend?: BotDraftFailedSend;
}

export interface BotDraftFailedSend {
  readonly error: string | null;
  readonly key: string;
  readonly clientMessageId: string;
  readonly modelSelection?: BotModelSelection;
}

export interface BotDraftSubmitToken {
  readonly handle: BotDraftHandle;
  readonly generation: number;
  readonly text: string;
  readonly caret: number;
  readonly attachments: readonly ComposerAttachment[];
  readonly segments?: readonly ComposerSegment[];
}

interface ComposingSlot {
  readonly handle: BotDraftHandle;
  readonly text: string;
  readonly caret: number;
  readonly segments?: readonly ComposerSegment[];
}

function normalizedChipSegments(
  segments: readonly ComposerSegment[] | undefined,
  attachments: readonly ComposerAttachment[],
): readonly ComposerSegment[] | undefined {
  if (segments === undefined) return undefined;
  const synced = syncSegmentsWithAttachments(segments, attachments);
  return synced.some((seg) => seg.kind === "chip") ? synced : undefined;
}

const EMPTY_ATTACHMENTS: readonly ComposerAttachment[] = Object.freeze([]);

let nextEditGen = 1;
let composingSlot: ComposingSlot | null = null;
let focusedHandle: BotDraftHandle | null = null;
const activeEditGenByBot = new Map<string, number>();
const rekeyedScopeMap = new Map<string, string>();

function isBotSendLocked(botId: string): boolean {
  return useBotConversationSendStore.getState().pending.some((send) => send.botId === botId);
}

function buildBotDraftScopeKey(host: string, account: string, botId: string): string {
  return JSON.stringify([host, account, `bot:${botId}`]);
}

function resolveBotDraftHost(hostInstanceId?: string | null, origin = serverOrigin): string {
  return `${origin}|${hostInstanceId ?? "local"}`;
}

function resolveCurrentAccount(auth: string, accountScope: string | null): string | null {
  if (auth === "unauthorized") return null;
  return accountScope ?? "default";
}

function resolveCurrentScopeKey(scopeKey: string): string {
  let cursor = scopeKey;
  let hops = 0;
  while (rekeyedScopeMap.has(cursor) && hops < 4) {
    const next = rekeyedScopeMap.get(cursor);
    if (!next || next === cursor) break;
    cursor = next;
    hops++;
  }
  return cursor;
}

function resolveValidHandleKey(
  handle: BotDraftHandle | null,
  state: Pick<BotDraftStoreState, "authEpoch">,
  requireActiveEditGen = true,
): string | null {
  if (!handle) return null;
  if (useConnectionStore.getState().auth === "unauthorized") return null;
  if (handle.authEpoch !== state.authEpoch) return null;
  if (requireActiveEditGen && activeEditGenByBot.get(handle.botId) !== handle.editGen) {
    return null;
  }
  return resolveCurrentScopeKey(handle.scopeKey);
}

interface BotDraftStoreState {
  authEpoch: number;
  entries: Record<string, BotDraftEntry>;
  issueHandle: (botId: string) => BotDraftHandle | null;
  resolveHandleKey: (handle: BotDraftHandle | null) => string | null;
  readDraft: (handle: BotDraftHandle | null) => BotDraftEntry | undefined;
  writeDraft: (
    handle: BotDraftHandle | null,
    text: string,
    caret?: number,
    attachments?: readonly ComposerAttachment[],
    segments?: readonly ComposerSegment[],
  ) => number;
  writeAttachments: (
    handle: BotDraftHandle | null,
    attachments: readonly ComposerAttachment[],
  ) => void;
  writeCaret: (handle: BotDraftHandle | null, caret: number) => void;
  writeFocus: (handle: BotDraftHandle | null, wasFocused: boolean) => void;
  clearDraftWithHandle: (handle: BotDraftHandle | null) => number;
  beginComposition: (
    handle: BotDraftHandle | null,
    text: string,
    caret: number,
    segments?: readonly ComposerSegment[],
  ) => boolean;
  updateComposition: (
    handle: BotDraftHandle | null,
    text: string,
    caret: number,
    segments?: readonly ComposerSegment[],
  ) => boolean;
  endComposition: (
    handle: BotDraftHandle | null,
    text: string,
    caret: number,
    segments?: readonly ComposerSegment[],
  ) => boolean;
  discardComposition: (handle: BotDraftHandle) => void;
  flushComposition: (handle: BotDraftHandle | null) => boolean;
  beginSubmit: (handle: BotDraftHandle | null) => BotDraftSubmitToken | null;
  restoreFailedSubmit: (
    token: BotDraftSubmitToken | null,
    failedSend?: BotDraftFailedSend,
  ) => boolean;
  prefillIfEmpty: (
    callerHandle: BotDraftHandle | null,
    targetBotId: string,
    text: string,
  ) => { readonly applied: boolean; readonly existingNonEmpty: boolean };
  writeFailedSendModel: (
    handle: BotDraftHandle | null,
    modelSelection: BotModelSelection | undefined,
  ) => void;
  hasPendingComposition: () => boolean;
  rekeyScopeSegment: (
    segment: "host" | "account",
    fromValue: string,
    toValue: string,
    peerValue?: string,
  ) => void;
  purgeAll: () => void;
}

export const useBotDraftStore = create<BotDraftStoreState>()((set, get) => ({
  authEpoch: 1,
  entries: {},
  issueHandle: (botId) => {
    const conn = useConnectionStore.getState();
    const account = resolveCurrentAccount(conn.auth, conn.accountScope);
    if (!account) return null;
    const host = resolveBotDraftHost(conn.hostInstanceId);
    const editGen = nextEditGen++;
    activeEditGenByBot.set(botId, editGen);
    if (focusedHandle?.botId === botId) {
      focusedHandle = null;
    }
    return Object.freeze({
      scopeKey: buildBotDraftScopeKey(host, account, botId),
      botId,
      authEpoch: get().authEpoch,
      editGen,
    });
  },
  resolveHandleKey: (handle) => resolveValidHandleKey(handle, get(), true),
  readDraft: (handle) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key) return undefined;
    return state.entries[key];
  },
  writeDraft: (handle, text, caret, attachments, segments) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key || !handle || isBotSendLocked(handle.botId)) return 0;
    if (composingSlot && composingSlot.handle === handle) {
      composingSlot = null;
    }
    const prev = state.entries[key];
    const nextGeneration = (prev?.generation ?? 0) + 1;
    const nextCaret = caret ?? prev?.caret ?? text.length;
    const nextAttachments = attachments ?? prev?.attachments ?? EMPTY_ATTACHMENTS;
    const nextSegments = normalizedChipSegments(segments, nextAttachments);
    const maxCaret = nextSegments
      ? nextSegments.reduce((sum, seg) => sum + (seg.kind === "chip" ? 1 : seg.text.length), 0)
      : text.length;
    const entry: BotDraftEntry = {
      text,
      caret: Math.min(Math.max(0, nextCaret), maxCaret),
      wasFocused: prev ? prev.wasFocused : focusedHandle === handle,
      attachments: nextAttachments,
      ...(nextSegments ? { segments: nextSegments } : {}),
      generation: nextGeneration,
    };
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: entry,
      },
    }));
    return nextGeneration;
  },
  writeAttachments: (handle, attachments) => {
    const key = resolveValidHandleKey(handle, get());
    if (!key || !handle || isBotSendLocked(handle.botId)) return;
    set(({ entries }) => {
      const prev = entries[key];
      const nextSegments = normalizedChipSegments(prev?.segments, attachments);
      return {
        entries: {
          ...entries,
          [key]: {
            text: prev?.text ?? "",
            caret: prev?.caret ?? 0,
            wasFocused: prev?.wasFocused ?? focusedHandle === handle,
            generation: (prev?.generation ?? 0) + 1,
            attachments,
            ...(nextSegments ? { segments: nextSegments } : {}),
          },
        },
      };
    });
  },
  writeCaret: (handle, caret) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key) return;
    const prev = state.entries[key];
    if (!prev) return;
    const maxCaret = prev.segments
      ? prev.segments.reduce((sum, seg) => sum + (seg.kind === "chip" ? 1 : seg.text.length), 0)
      : prev.text.length;
    const clamped = Math.min(Math.max(0, caret), maxCaret);
    if (prev.caret === clamped) return;
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: { ...prev, caret: clamped },
      },
    }));
  },
  writeFocus: (handle, wasFocused) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key || !handle) return;
    if (wasFocused) {
      focusedHandle = handle;
    } else if (focusedHandle === handle) {
      focusedHandle = null;
    }
    const prev = state.entries[key];
    if (!prev) return;
    if (prev.wasFocused === wasFocused) return;
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: { ...prev, wasFocused },
      },
    }));
  },
  clearDraftWithHandle: (handle) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key || !handle || isBotSendLocked(handle.botId)) return 0;
    if (composingSlot && composingSlot.handle === handle) {
      composingSlot = null;
    }
    const prev = state.entries[key];
    const nextGeneration = (prev?.generation ?? 0) + 1;
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: {
          text: "",
          caret: 0,
          wasFocused: prev?.wasFocused ?? false,
          attachments: EMPTY_ATTACHMENTS,
          generation: nextGeneration,
        },
      },
    }));
    return nextGeneration;
  },
  beginComposition: (handle, text, caret, segments) => {
    const key = resolveValidHandleKey(handle, get(), true);
    if (!key || !handle || isBotSendLocked(handle.botId)) return false;
    const maxCaret = segments
      ? segments.reduce((sum, seg) => sum + (seg.kind === "chip" ? 1 : seg.text.length), 0)
      : text.length;
    composingSlot = {
      handle,
      text,
      caret: Math.min(Math.max(0, caret), maxCaret),
      ...(segments ? { segments } : {}),
    };
    return true;
  },
  updateComposition: (handle, text, caret, segments) => {
    const key = resolveValidHandleKey(handle, get(), true);
    if (!key || !handle || isBotSendLocked(handle.botId)) return false;
    const maxCaret = segments
      ? segments.reduce((sum, seg) => sum + (seg.kind === "chip" ? 1 : seg.text.length), 0)
      : text.length;
    composingSlot = {
      handle,
      text,
      caret: Math.min(Math.max(0, caret), maxCaret),
      ...(segments ? { segments } : {}),
    };
    return true;
  },
  endComposition: (handle, text, caret, segments) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key || !handle || isBotSendLocked(handle.botId)) {
      if (composingSlot && composingSlot.handle === handle) {
        composingSlot = null;
      }
      return false;
    }
    if (composingSlot && composingSlot.handle === handle) {
      composingSlot = null;
    }
    const prev = state.entries[key];
    const attachments = prev?.attachments ?? EMPTY_ATTACHMENTS;
    const nextSegments = normalizedChipSegments(segments, attachments);
    const maxCaret = nextSegments
      ? nextSegments.reduce((sum, seg) => sum + (seg.kind === "chip" ? 1 : seg.text.length), 0)
      : text.length;
    const nextGeneration = (prev?.generation ?? 0) + 1;
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: {
          text,
          caret: Math.min(Math.max(0, caret), maxCaret),
          wasFocused: prev ? prev.wasFocused : focusedHandle === handle,
          attachments,
          ...(nextSegments ? { segments: nextSegments } : {}),
          generation: nextGeneration,
        },
      },
    }));
    return true;
  },
  discardComposition: (handle) => {
    if (composingSlot?.handle === handle) composingSlot = null;
  },
  flushComposition: (handle) => {
    if (!handle || !composingSlot || composingSlot.handle !== handle) return false;
    const pending = composingSlot;
    composingSlot = null;
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key || isBotSendLocked(handle.botId)) return false;
    const prev = state.entries[key];
    const attachments = prev?.attachments ?? EMPTY_ATTACHMENTS;
    const nextSegments = normalizedChipSegments(pending.segments, attachments);
    const maxCaret = nextSegments
      ? nextSegments.reduce((sum, seg) => sum + (seg.kind === "chip" ? 1 : seg.text.length), 0)
      : pending.text.length;
    const nextGeneration = (prev?.generation ?? 0) + 1;
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: {
          text: pending.text,
          caret: Math.min(Math.max(0, pending.caret), maxCaret),
          wasFocused: prev ? prev.wasFocused : focusedHandle === handle,
          attachments,
          ...(nextSegments ? { segments: nextSegments } : {}),
          generation: nextGeneration,
        },
      },
    }));
    return true;
  },
  beginSubmit: (handle) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    if (!key || !handle || isBotSendLocked(handle.botId)) return null;
    if (composingSlot && composingSlot.handle === handle) {
      composingSlot = null;
    }
    const prev = state.entries[key];
    const text = prev?.text ?? "";
    const caret = prev?.caret ?? text.length;
    const attachments = prev?.attachments ?? EMPTY_ATTACHMENTS;
    const segments = normalizedChipSegments(prev?.segments, attachments);
    const nextGeneration = (prev?.generation ?? 0) + 1;
    set((current) => ({
      entries: {
        ...current.entries,
        [key]: {
          text: "",
          caret: 0,
          wasFocused: prev?.wasFocused ?? false,
          attachments: EMPTY_ATTACHMENTS,
          generation: nextGeneration,
        },
      },
    }));
    return {
      handle,
      generation: nextGeneration,
      text,
      caret,
      attachments,
      ...(segments ? { segments } : {}),
    };
  },
  restoreFailedSubmit: (token, failedSend) => {
    if (!token) return false;
    const state = get();
    const key = resolveValidHandleKey(token.handle, state, false);
    if (!key || isBotSendLocked(token.handle.botId)) return false;
    const current = state.entries[key];
    if (!current || current.generation !== token.generation) return false;
    if (current.text.length > 0 || current.attachments.length > 0) return false;
    const nextSegments = normalizedChipSegments(token.segments, token.attachments);
    const maxCaret = nextSegments
      ? nextSegments.reduce((sum, seg) => sum + (seg.kind === "chip" ? 1 : seg.text.length), 0)
      : token.text.length;
    const restoredGeneration = current.generation + 1;
    set((latest) => ({
      entries: {
        ...latest.entries,
        [key]: {
          text: token.text,
          caret: Math.min(Math.max(0, token.caret), maxCaret),
          wasFocused: current.wasFocused,
          attachments: token.attachments,
          ...(nextSegments ? { segments: nextSegments } : {}),
          generation: restoredGeneration,
          failedSend,
        },
      },
    }));
    return true;
  },
  writeFailedSendModel: (handle, modelSelection) => {
    const state = get();
    const key = resolveValidHandleKey(handle, state, true);
    const prev = key ? state.entries[key] : undefined;
    if (!key || !prev?.failedSend) return;
    const failedSend = { ...prev.failedSend, modelSelection };
    set((current) => ({ entries: { ...current.entries, [key]: { ...prev, failedSend } } }));
  },
  prefillIfEmpty: (callerHandle, targetBotId, text) => {
    const state = get();
    const callerKey = resolveValidHandleKey(callerHandle, state, true);
    if (!callerKey || !callerHandle) return { applied: false, existingNonEmpty: false };
    if (isBotSendLocked(targetBotId)) {
      return { applied: false, existingNonEmpty: false };
    }
    const [host, account] = JSON.parse(callerKey) as [string, string, string];
    const targetKey = buildBotDraftScopeKey(host, account, targetBotId);
    const prev = state.entries[targetKey];
    const hasExistingText = (prev?.text ?? "").length > 0;
    const hasExistingAttachments = (prev?.attachments.length ?? 0) > 0;
    if (hasExistingText || hasExistingAttachments) {
      return { applied: false, existingNonEmpty: true };
    }
    if (text.length === 0) {
      return { applied: false, existingNonEmpty: false };
    }
    const nextGeneration = (prev?.generation ?? 0) + 1;
    set((current) => ({
      entries: {
        ...current.entries,
        [targetKey]: {
          text,
          caret: text.length,
          wasFocused: prev?.wasFocused ?? false,
          attachments: prev?.attachments ?? EMPTY_ATTACHMENTS,
          generation: nextGeneration,
        },
      },
    }));
    return { applied: true, existingNonEmpty: false };
  },
  hasPendingComposition: () => composingSlot !== null,
  rekeyScopeSegment: (segment, fromValue, toValue, peerValue) => {
    if (fromValue === toValue) return;
    const current = get().entries;
    const next: Record<string, BotDraftEntry> = {};
    const idx = segment === "host" ? 0 : 1;
    let changed = false;
    for (const [rawKey, entry] of Object.entries(current)) {
      const parsed = JSON.parse(rawKey) as [string, string, string];
      if (parsed[idx] === fromValue) {
        parsed[idx] = toValue;
        const targetKey = JSON.stringify(parsed);
        next[targetKey] = current[targetKey] ?? entry;
        rekeyedScopeMap.set(rawKey, targetKey);
        changed = true;
      } else {
        next[rawKey] = entry;
      }
    }
    if (composingSlot) {
      const resolvedCompKey = resolveCurrentScopeKey(composingSlot.handle.scopeKey);
      const parsedComp = JSON.parse(resolvedCompKey) as [string, string, string];
      if (parsedComp[idx] === fromValue) {
        parsedComp[idx] = toValue;
        const targetCompKey = JSON.stringify(parsedComp);
        rekeyedScopeMap.set(resolvedCompKey, targetCompKey);
      }
    }
    const conn = useConnectionStore.getState();
    const currentAccount = resolveCurrentAccount(conn.auth, conn.accountScope);
    if (currentAccount) {
      const resolvedHost =
        segment === "account"
          ? (peerValue ?? resolveBotDraftHost(conn.hostInstanceId))
          : resolveBotDraftHost(conn.hostInstanceId);
      const resolvedAccount = segment === "host" ? (peerValue ?? currentAccount) : currentAccount;
      for (const botId of activeEditGenByBot.keys()) {
        const oldHost = segment === "host" ? fromValue : resolvedHost;
        const newHost = segment === "host" ? toValue : resolvedHost;
        const oldAccount = segment === "account" ? fromValue : resolvedAccount;
        const newAccount = segment === "account" ? toValue : resolvedAccount;
        const oldKey = buildBotDraftScopeKey(oldHost, oldAccount, botId);
        const newKey = buildBotDraftScopeKey(newHost, newAccount, botId);
        if (oldKey !== newKey) {
          rekeyedScopeMap.set(oldKey, newKey);
        }
      }
    }
    if (changed) {
      set({ entries: next });
    }
  },
  purgeAll: () => {
    composingSlot = null;
    focusedHandle = null;
    activeEditGenByBot.clear();
    rekeyedScopeMap.clear();
    set((state) => ({
      authEpoch: state.authEpoch + 1,
      entries: {},
    }));
  },
}));

export function useBotDraftSendError(botId: string | null): string | null {
  const key = useConnectionStore((state) => {
    if (draftsLocked(state)) return null;
    const account = resolveCurrentAccount(state.auth, state.accountScope);
    return account && botId
      ? buildBotDraftScopeKey(resolveBotDraftHost(state.hostInstanceId), account, botId)
      : null;
  });
  return useBotDraftStore((state) => (key && state.entries[key]?.failedSend?.error) || null);
}

function clearFailedSendErrors(matches: (error: string | null) => boolean): void {
  useBotDraftStore.setState(({ entries }) => ({
    entries: Object.fromEntries(
      Object.entries(entries).map(([key, entry]) => [
        key,
        entry.failedSend && matches(entry.failedSend.error)
          ? { ...entry, failedSend: { ...entry.failedSend, error: null } }
          : entry,
      ]),
    ),
  }));
}

useComposerDraftAuthEpoch.subscribe(() => clearFailedSendErrors(() => true));

useConnectionStore.subscribe((next, prev) => {
  if (prev.viewOnly && !next.viewOnly) clearFailedSendErrors(isViewOnlyReason);
});

let verifiedScope = useConnectionStore.getState().draftScope;
let settledUnknown = false;
useConnectionStore.subscribe((next, prev) => {
  if (next.auth !== "ok") {
    verifiedScope = null;
    settledUnknown = false;
    return;
  }
  const settled = next.draftScope !== null || (prev.checkingDrafts && !next.checkingDrafts);
  if (!settled) return;
  if (next.draftScope === null) {
    if (verifiedScope !== null) {
      verifiedScope = null;
      useBotDraftStore.getState().purgeAll();
    }
    settledUnknown = true;
    return;
  }
  if (
    settledUnknown ||
    (verifiedScope !== null && !sameDraftScope(verifiedScope, next.draftScope))
  ) {
    useBotDraftStore.getState().purgeAll();
  }
  settledUnknown = false;
  verifiedScope = next.draftScope;
});

useConnectionStore.subscribe((next, prev) => {
  if (next.auth === "unauthorized") {
    useBotDraftStore.getState().purgeAll();
    return;
  }
  if (prev.auth === "unauthorized") {
    useBotDraftStore.getState().purgeAll();
    return;
  }
  if (prev.auth === "ok" && next.auth !== "ok") {
    useBotDraftStore.getState().purgeAll();
    return;
  }
  const hostChanged = prev.hostInstanceId !== next.hostInstanceId;
  const accountChanged = prev.accountScope !== next.accountScope;
  if (
    (hostChanged && (prev.hostInstanceId !== null || next.hostInstanceId === null)) ||
    (accountChanged && (prev.accountScope !== null || next.accountScope === null))
  ) {
    useBotDraftStore.getState().purgeAll();
    return;
  }
  if (hostChanged && next.hostInstanceId !== null) {
    const prevAccount = resolveCurrentAccount(prev.auth, prev.accountScope);
    useBotDraftStore
      .getState()
      .rekeyScopeSegment(
        "host",
        resolveBotDraftHost(null),
        resolveBotDraftHost(next.hostInstanceId),
        prevAccount ?? undefined,
      );
  }
  if (accountChanged && next.accountScope !== null) {
    useBotDraftStore
      .getState()
      .rekeyScopeSegment(
        "account",
        "default",
        next.accountScope,
        resolveBotDraftHost(next.hostInstanceId),
      );
  }
});
