import type { AfCard, AfRecordUiRenderRequest, Snapshot } from "@codeden/contracts";

export interface UiDiagnosticTarget {
  projectId: string;
  runId?: string | null;
  requestId?: string | null;
  origin?: string | null;
}

interface UiTimingEntry {
  key: string;
  projectId: string;
  runId: string | null;
  requestId: string | null;
  origin: string | null;
  buttonPressedMono: number | null;
  afResponseMono: number | null;
  buttonToAfResponseMs: number | null;
  sawLiveState: boolean;
  sawTransitionToTerminalOrAbort: boolean;
  fromLiveUpdate: boolean;
  lastSnapshotState: string | null;
  boardSnapshotMono: number | null;
  afResponseToBoardSnapshotMs: number | null;
  reportedStates: Set<string>;
}

const MAX_UI_TIMINGS = 200;
const uiTimings = new Map<string, UiTimingEntry>();
const recordedAfObjects = new WeakSet<object>();

export function uiDiagnosticKey(target: UiDiagnosticTarget): string {
  if (target.runId) return `${target.projectId}:run:${target.runId}`;
  if (target.requestId) return `${target.projectId}:req:${target.requestId}`;
  if (target.origin) return `${target.projectId}:origin:${target.origin}`;
  return `${target.projectId}:unknown`;
}

function mergeTargetFields(entry: UiTimingEntry, target: UiDiagnosticTarget): void {
  if (target.runId && !entry.runId) entry.runId = target.runId;
  if (target.requestId && !entry.requestId) entry.requestId = target.requestId;
  if (target.origin && !entry.origin) entry.origin = target.origin;
}

function findMatchingUiEntry(target: UiDiagnosticTarget): UiTimingEntry | undefined {
  const direct = uiTimings.get(uiDiagnosticKey(target));
  if (direct) {
    const conflictsRun = target.runId && direct.runId && direct.runId !== target.runId;
    const conflictsReq =
      target.requestId && direct.requestId && direct.requestId !== target.requestId;
    const conflictsOrigin = target.origin && direct.origin && direct.origin !== target.origin;
    if (!conflictsRun && !conflictsReq && !conflictsOrigin) {
      return direct;
    }
  }
  const entries = Array.from(uiTimings.values());
  for (let i = entries.length - 1; i >= 0; i -= 1) {
    const entry = entries[i];
    if (!entry || entry.projectId !== target.projectId) continue;
    if (target.runId && entry.runId && entry.runId !== target.runId) continue;
    if (target.requestId && entry.requestId && entry.requestId !== target.requestId) continue;
    if (target.origin && entry.origin && entry.origin !== target.origin) continue;
    const matched =
      (target.runId && entry.runId === target.runId) ||
      (target.requestId && entry.requestId === target.requestId) ||
      (target.origin && entry.origin === target.origin);
    if (matched) return entry;
  }
  return undefined;
}

function getOrCreateEntry(target: UiDiagnosticTarget): UiTimingEntry {
  const existing = findMatchingUiEntry(target);
  if (existing) {
    mergeTargetFields(existing, target);
    uiTimings.delete(existing.key);
    uiTimings.set(existing.key, existing);
    return existing;
  }
  const key = uiDiagnosticKey(target);
  const created: UiTimingEntry = {
    key,
    projectId: target.projectId,
    runId: target.runId ?? null,
    requestId: target.requestId ?? null,
    origin: target.origin ?? null,
    buttonPressedMono: null,
    afResponseMono: null,
    buttonToAfResponseMs: null,
    sawLiveState: false,
    sawTransitionToTerminalOrAbort: false,
    fromLiveUpdate: false,
    lastSnapshotState: null,
    boardSnapshotMono: null,
    afResponseToBoardSnapshotMs: null,
    reportedStates: new Set(),
  };
  uiTimings.set(key, created);
  while (uiTimings.size > MAX_UI_TIMINGS) {
    const oldest = uiTimings.keys().next().value;
    if (oldest !== undefined) uiTimings.delete(oldest);
  }
  return created;
}

export function recordUiCancelClick(
  target: UiDiagnosticTarget,
  monoNow: () => number = () => performance.now(),
): void {
  const entry = getOrCreateEntry(target);
  entry.buttonPressedMono = monoNow();
  entry.afResponseMono = null;
  entry.buttonToAfResponseMs = null;
  entry.boardSnapshotMono = null;
  entry.afResponseToBoardSnapshotMs = null;
  entry.reportedStates.clear();
}

export function recordUiCancelAfResponse(
  target: UiDiagnosticTarget,
  monoNow: () => number = () => performance.now(),
): void {
  const entry = findMatchingUiEntry(target);
  if (!entry || entry.buttonPressedMono === null) return;
  mergeTargetFields(entry, target);
  const now = monoNow();
  entry.afResponseMono = now;
  entry.buttonToAfResponseMs = Math.max(0, now - entry.buttonPressedMono);
}

export function recordUiBoardSnapshotSeen(
  target: UiDiagnosticTarget,
  cardState: string,
  monoNow: () => number = () => performance.now(),
  fromLiveUpdate = false,
): void {
  const normalized = cardState.trim().toUpperCase();
  const entry = getOrCreateEntry(target);
  if (normalized !== "ABORTING" && normalized !== "CANCELLED") {
    entry.sawLiveState = true;
    entry.lastSnapshotState = normalized;
    return;
  }
  const hadPriorState = entry.lastSnapshotState !== null && entry.lastSnapshotState !== normalized;
  if (entry.sawLiveState || hadPriorState) {
    entry.sawTransitionToTerminalOrAbort = true;
  }
  if (fromLiveUpdate && entry.lastSnapshotState === null) {
    entry.fromLiveUpdate = true;
  }
  if (entry.lastSnapshotState === normalized && entry.boardSnapshotMono !== null) return;
  const now = monoNow();
  entry.lastSnapshotState = normalized;
  entry.boardSnapshotMono = now;
  if (entry.afResponseMono !== null) {
    entry.afResponseToBoardSnapshotMs = Math.max(0, now - entry.afResponseMono);
  }
}

export function recordAfSnapshotCards(
  af: Snapshot["af"] | null | undefined,
  options?: { fromLiveUpdate?: boolean; monoNow?: () => number },
): void {
  if (!af || typeof af !== "object" || recordedAfObjects.has(af)) return;
  recordedAfObjects.add(af);
  const monoNow = options?.monoNow;
  const fromLiveUpdate = options?.fromLiveUpdate ?? false;
  const recordCard = (projectId: string, card: AfCard) => {
    recordUiBoardSnapshotSeen(
      {
        projectId,
        runId: card.run ?? null,
        requestId: card.request_id ?? null,
        origin: card.origin ?? null,
      },
      card.card_state,
      monoNow,
      fromLiveUpdate,
    );
  };
  if (Array.isArray(af.projects) && af.projects.length > 0) {
    for (const proj of af.projects) {
      for (const card of proj.cards ?? []) {
        recordCard(proj.id, card);
      }
    }
    return;
  }
  for (const card of af.cards ?? []) {
    if (card.project) {
      recordCard(card.project, card);
    }
  }
}

export function recordUiCardRendered(
  target: UiDiagnosticTarget,
  cardState: string,
  monoNow: () => number = () => performance.now(),
  options?: { autoPostOnly?: boolean },
): AfRecordUiRenderRequest | null {
  const normalized = cardState.trim().toUpperCase();
  if (normalized !== "ABORTING" && normalized !== "CANCELLED") return null;
  const entry = findMatchingUiEntry(target);
  if (!entry || entry.boardSnapshotMono === null || entry.reportedStates.has(normalized)) {
    return null;
  }
  if (
    options?.autoPostOnly &&
    entry.buttonPressedMono === null &&
    !entry.sawTransitionToTerminalOrAbort &&
    !entry.fromLiveUpdate
  ) {
    return null;
  }
  entry.reportedStates.add(normalized);
  const boardSnapshotToUiRenderMs = Math.max(0, monoNow() - entry.boardSnapshotMono);
  return {
    projectId: target.projectId,
    runId: target.runId ?? entry.runId ?? null,
    requestId: target.requestId ?? entry.requestId ?? null,
    origin: target.origin ?? entry.origin ?? null,
    uiCardState: normalized,
    buttonToAfResponseMs: entry.buttonToAfResponseMs,
    afResponseToBoardSnapshotMs: entry.afResponseToBoardSnapshotMs,
    boardSnapshotToUiRenderMs,
  };
}

export function resetUiDiagnostics(): void {
  uiTimings.clear();
}
