import type { AfCard, AfPr } from "@codeden/contracts";
import { create } from "zustand";

export type TaskDetailControl = "title" | "run";

export interface TaskDetailTrigger {
  readonly cardKey: string;
  readonly runId: string;
  readonly control: TaskDetailControl;
  readonly element: HTMLButtonElement | null;
}

export interface ProjectWorkNavState {
  readonly query: string;
  readonly stateFilter: string;
  readonly scrollTop: number;
}

export const EMPTY_WORK_NAV_STATE: ProjectWorkNavState = {
  query: "",
  stateFilter: "",
  scrollTop: 0,
};

const AF_TASK_STATE_ORDER = [
  "WORKING",
  "NEEDS_YOU",
  "BLOCKED",
  "READY_TO_MERGE",
  "PR_OPEN",
  "MERGED",
  "QUEUED",
  "PAUSED",
  "IDLE",
  "ABORTING",
  "CANCELLED",
] as const;

const AF_TASK_STATE_LABELS: Record<string, string> = {
  WORKING: "진행 중",
  NEEDS_YOU: "승인 대기",
  BLOCKED: "차단 · 실패",
  READY_TO_MERGE: "머지 준비",
  PR_OPEN: "PR 열림",
  MERGED: "머지됨",
  QUEUED: "대기 중",
  PAUSED: "멈춤",
  IDLE: "유휴",
  ABORTING: "중단 중",
  CANCELLED: "취소됨",
};

interface AfTaskNavStore {
  byProject: Record<string, ProjectWorkNavState>;
  setQuery: (projectId: string, query: string) => void;
  setStateFilter: (projectId: string, stateFilter: string) => void;
  setScrollTop: (projectId: string, scrollTop: number) => void;
  resetFilters: (projectId: string) => void;
  resetAll: () => void;
}

export const useAfTaskNavStore = create<AfTaskNavStore>()((set) => ({
  byProject: {},
  setQuery: (projectId, query) =>
    set((state) => {
      const prev = state.byProject[projectId] ?? EMPTY_WORK_NAV_STATE;
      if (prev.query === query) return state;
      return {
        byProject: {
          ...state.byProject,
          [projectId]: { ...prev, query },
        },
      };
    }),
  setStateFilter: (projectId, stateFilter) =>
    set((state) => {
      const prev = state.byProject[projectId] ?? EMPTY_WORK_NAV_STATE;
      if (prev.stateFilter === stateFilter) return state;
      return {
        byProject: {
          ...state.byProject,
          [projectId]: { ...prev, stateFilter },
        },
      };
    }),
  setScrollTop: (projectId, scrollTop) =>
    set((state) => {
      const prev = state.byProject[projectId] ?? EMPTY_WORK_NAV_STATE;
      if (prev.scrollTop === scrollTop) return state;
      return {
        byProject: {
          ...state.byProject,
          [projectId]: { ...prev, scrollTop },
        },
      };
    }),
  resetFilters: (projectId) =>
    set((state) => {
      const prev = state.byProject[projectId] ?? EMPTY_WORK_NAV_STATE;
      return {
        byProject: {
          ...state.byProject,
          [projectId]: { ...prev, query: "", stateFilter: "", scrollTop: 0 },
        },
      };
    }),
  resetAll: () => set({ byProject: {} }),
}));

export function getProjectWorkNavState(projectId: string): ProjectWorkNavState {
  return useAfTaskNavStore.getState().byProject[projectId] ?? EMPTY_WORK_NAV_STATE;
}

export function extractPrNumber(pr?: AfPr | null, origin?: string | null): string | null {
  if (pr?.url) {
    const pullMatch = pr.url.match(/\/pull\/(\d+)(?:[/?#]|$)/i);
    if (pullMatch?.[1]) return pullMatch[1];
    const hashMatch = pr.url.match(/#(\d+)$/);
    if (hashMatch?.[1]) return hashMatch[1];
  }
  if (origin) {
    const originMatch = origin.trim().match(/^pr[:#](\d+)$/i);
    if (originMatch?.[1]) return originMatch[1];
  }
  return null;
}

export function extractRunNumber(runId?: string | null): string | null {
  if (!runId) return null;
  const trimmed = runId.trim();
  if (/^\d+$/.test(trimmed)) return trimmed;
  const suffixMatch = trimmed.match(/(?:^|[:_-])(\d+)$/);
  return suffixMatch?.[1] ?? null;
}

export function formatTaskStateLabel(state: string): string {
  const upper = state.toUpperCase();
  const label = AF_TASK_STATE_LABELS[upper];
  return label ? `${label} (${upper})` : state;
}

export function collectTaskStateOptions(cards: readonly AfCard[]): string[] {
  const present = new Set(cards.map((card) => card.card_state.toUpperCase()));
  const options: string[] = [];
  for (const state of AF_TASK_STATE_ORDER) {
    if (present.has(state) || state === "WORKING" || state === "NEEDS_YOU" || state === "BLOCKED") {
      options.push(state);
      present.delete(state);
    }
  }
  for (const extra of present) {
    options.push(extra);
  }
  return options;
}

export function matchesAfCardFilter(
  card: AfCard,
  pr: AfPr | undefined,
  query: string,
  stateFilter: string,
): boolean {
  if (stateFilter && card.card_state.toUpperCase() !== stateFilter.toUpperCase()) {
    return false;
  }
  const needle = query.trim().normalize("NFC").toLowerCase();
  if (!needle) return true;

  const prNum = extractPrNumber(pr, card.origin);
  const numeric = needle.match(/^(?:(run[:\-\s]*|pr\s*#?|#))?(\d+)$/i);
  if (numeric) {
    const prefix = (numeric[1] ?? "").trim().toLowerCase();
    const digits = numeric[2] ?? "";
    const targetNum = Number(digits);
    if (prefix.startsWith("pr") || prefix === "#") {
      return prNum !== null && Number(prNum) === targetNum;
    }
    if (!card.run) return false;
    const runLower = card.run.trim().toLowerCase();
    if (runLower === needle || runLower === digits) return true;
    const runDigits = extractRunNumber(card.run);
    return runDigits !== null && Number(runDigits) === targetNum;
  }

  const upperState = card.card_state.toUpperCase();
  const stateLabel = AF_TASK_STATE_LABELS[upperState] ?? "";
  const fields: Array<string | null | undefined> = [
    card.title,
    card.key,
    card.run,
    card.run ? `run: ${card.run}` : null,
    card.card_state,
    stateLabel,
    card.origin,
    card.provider,
    card.host,
    prNum ? `PR #${prNum}` : null,
    prNum ? `PR ${prNum}` : null,
  ];
  return fields.some((field) => Boolean(field?.normalize("NFC").toLowerCase().includes(needle)));
}

export function isImeComposingEvent(
  event: {
    isComposing?: boolean;
    keyCode?: number;
    nativeEvent?: { isComposing?: boolean; keyCode?: number };
  },
  composingRefActive = false,
): boolean {
  return (
    composingRefActive ||
    Boolean(event.isComposing) ||
    Boolean(event.nativeEvent?.isComposing) ||
    event.keyCode === 229 ||
    event.nativeEvent?.keyCode === 229
  );
}

export function escapeAttrValue(value: string): string {
  if (typeof CSS !== "undefined" && typeof CSS.escape === "function") {
    return CSS.escape(value);
  }
  return value.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

export function resolveRestoreFocusTarget(
  container: ParentNode | null,
  origin: {
    cardKey?: string | null;
    runId?: string | null;
    control?: TaskDetailControl;
    element?: HTMLElement | null;
  } | null,
): HTMLElement | null {
  if (origin?.element?.isConnected && (!container || container.contains(origin.element))) {
    return origin.element;
  }
  if (!container) return null;

  if (origin?.cardKey) {
    const escapedKey = escapeAttrValue(origin.cardKey);
    const control = origin.control ?? "title";
    const exact = container.querySelector<HTMLElement>(
      `[data-af-card-key="${escapedKey}"][data-af-nav-control="${control}"]`,
    );
    if (exact) return exact;
    const anyOnCard = container.querySelector<HTMLElement>(
      `[data-af-card-key="${escapedKey}"][data-af-nav-control]`,
    );
    if (anyOnCard) return anyOnCard;
  }

  if (origin?.runId) {
    const escapedRun = escapeAttrValue(origin.runId);
    const control = origin.control ?? "run";
    const exact = container.querySelector<HTMLElement>(
      `[data-af-run-id="${escapedRun}"][data-af-nav-control="${control}"]`,
    );
    if (exact) return exact;
    const anyOnRun = container.querySelector<HTMLElement>(
      `[data-af-run-id="${escapedRun}"][data-af-nav-control]`,
    );
    if (anyOnRun) return anyOnRun;
  }

  return (
    container.querySelector<HTMLElement>("[data-af-nav-control]") ??
    container.querySelector<HTMLElement>('[data-testid="af-task-search-input"]') ??
    container.querySelector<HTMLElement>('[data-testid="af-action-new-task"]') ??
    null
  );
}
