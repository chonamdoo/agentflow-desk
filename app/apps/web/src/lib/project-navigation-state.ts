import type { GithubIssue, GithubPr, ReviewDecision } from "@codeden/contracts";
import type { GithubState } from "@/lib/api/feature-apis";

export const GITHUB_PAGE_SIZE = 50;
const GITHUB_SYNC_BATCH_LIMIT = 100;

export type ProjectNavigationTab = "tasks" | "issues" | "prs";
export type GithubSubTab = "issues" | "prs";
export type PrReviewFilter = ReviewDecision | "all";

export interface ProjectTabNavigationState {
  query: string;
  stateFilter: string;
  assigneeFilter: string | null;
  labelFilter: string | null;
  reviewFilter: PrReviewFilter;
  page: number;
  scrollTop: number;
  selectedItemId: string | null;
}

export interface GithubTabNavigationState extends ProjectTabNavigationState {
  stateFilter: GithubState;
}

export interface PaginationResult<T> {
  items: T[];
  page: number;
  pageCount: number;
  total: number;
  startIndex: number;
  endIndex: number;
}

export interface StaleRequestToken {
  readonly id: number;
  readonly scopeKey: string;
}

export interface StaleRequestGuard {
  begin(scopeKey: string): StaleRequestToken;
  invalidate(scopeKey?: string): void;
  isCurrent(token: StaleRequestToken): boolean;
}

const DEFAULT_STATE: ProjectTabNavigationState = {
  query: "",
  stateFilter: "open",
  assigneeFilter: null,
  labelFilter: null,
  reviewFilter: "all",
  page: 1,
  scrollTop: 0,
  selectedItemId: null,
};

const navigationMemory = new Map<string, ProjectTabNavigationState>();
const githubSubTabMemory = new Map<string, GithubSubTab>();
const workSectionMemory = new Map<string, ProjectNavigationTab>();

function tabKey(projectId: string, tab: ProjectNavigationTab): string {
  return `${projectId}::${tab}`;
}

function normalizeGithubState(value: string): GithubState {
  if (value === "closed" || value === "all") return value;
  return "open";
}

function getProjectTabNavigationState(
  projectId: string,
  tab: ProjectNavigationTab,
): ProjectTabNavigationState {
  const existing = navigationMemory.get(tabKey(projectId, tab));
  return existing ? { ...existing } : { ...DEFAULT_STATE };
}

function setProjectTabNavigationState(
  projectId: string,
  tab: ProjectNavigationTab,
  patch: Partial<ProjectTabNavigationState>,
): ProjectTabNavigationState {
  const prev = getProjectTabNavigationState(projectId, tab);
  const next: ProjectTabNavigationState = {
    ...prev,
    ...patch,
    page: Math.max(1, Math.floor(patch.page ?? prev.page)),
    scrollTop: Math.max(0, patch.scrollTop ?? prev.scrollTop),
  };
  navigationMemory.set(tabKey(projectId, tab), next);
  return { ...next };
}

export function getGithubTabState(
  projectId: string,
  subTab: GithubSubTab,
): GithubTabNavigationState {
  const base = getProjectTabNavigationState(projectId, subTab);
  return {
    ...base,
    stateFilter: normalizeGithubState(base.stateFilter),
  };
}

export function setGithubTabState(
  projectId: string,
  subTab: GithubSubTab,
  patch: Partial<GithubTabNavigationState>,
): GithubTabNavigationState {
  const updated = setProjectTabNavigationState(projectId, subTab, patch);
  return {
    ...updated,
    stateFilter: normalizeGithubState(updated.stateFilter),
  };
}

export function getGithubActiveSubTab(projectId: string): GithubSubTab {
  return githubSubTabMemory.get(projectId) ?? "issues";
}

export function setGithubActiveSubTab(projectId: string, subTab: GithubSubTab): void {
  githubSubTabMemory.set(projectId, subTab);
}

export function getProjectWorkSection(projectId: string): ProjectNavigationTab {
  return workSectionMemory.get(projectId) ?? "tasks";
}

export function setProjectWorkSection(projectId: string, section: ProjectNavigationTab): void {
  workSectionMemory.set(projectId, section);
  if (section === "issues" || section === "prs") {
    githubSubTabMemory.set(projectId, section);
  }
}

export function resetProjectNavigationState(): void {
  navigationMemory.clear();
  githubSubTabMemory.clear();
  workSectionMemory.clear();
}

export function createStaleRequestGuard(): StaleRequestGuard {
  let seq = 0;
  let activeScope: string | null = null;
  let activeId = 0;

  return {
    begin(scopeKey: string): StaleRequestToken {
      seq += 1;
      activeId = seq;
      activeScope = scopeKey;
      return { id: activeId, scopeKey };
    },
    invalidate(scopeKey?: string): void {
      if (scopeKey === undefined || activeScope === scopeKey) {
        seq += 1;
        activeId = seq;
        activeScope = null;
      }
    },
    isCurrent(token: StaleRequestToken): boolean {
      return token.id === activeId && token.scopeKey === activeScope;
    },
  };
}

export function isImeComposingEvent(event: {
  isComposing?: boolean;
  keyCode?: number;
  nativeEvent?: { isComposing?: boolean; keyCode?: number };
}): boolean {
  return Boolean(
    event.isComposing ||
      event.keyCode === 229 ||
      event.nativeEvent?.isComposing ||
      event.nativeEvent?.keyCode === 229,
  );
}

function parseNumericLookup(rawQuery: string): { number: number; prefixed: boolean } | null {
  const trimmed = rawQuery.trim();
  const match = trimmed.match(/^(#)?(\d+)$/);
  if (!match) return null;
  const parsed = Number.parseInt(match[2] ?? "", 10);
  if (!Number.isSafeInteger(parsed) || parsed <= 0) return null;
  return { number: parsed, prefixed: Boolean(match[1]) };
}

export function filterGithubIssues(
  issues: readonly GithubIssue[],
  filters: {
    query: string;
    assigneeFilter: string | null;
    labelFilter: string | null;
  },
): GithubIssue[] {
  const normalizedQuery = filters.query.trim().normalize().toLowerCase();
  const numeric = parseNumericLookup(normalizedQuery);

  return issues.filter((issue) => {
    if (filters.assigneeFilter === "__unassigned__" && issue.author !== null) {
      return false;
    }
    if (
      filters.assigneeFilter &&
      filters.assigneeFilter !== "__unassigned__" &&
      issue.author !== filters.assigneeFilter
    ) {
      return false;
    }
    if (filters.labelFilter && !issue.labels.includes(filters.labelFilter)) {
      return false;
    }
    if (!normalizedQuery) return true;
    if (numeric) {
      if (issue.number === numeric.number) return true;
      return !numeric.prefixed && issue.title.normalize().toLowerCase().includes(normalizedQuery);
    }
    const haystack = [
      `#${issue.number}`,
      issue.title,
      issue.author ?? "",
      issue.state,
      ...issue.labels,
    ]
      .join(" ")
      .normalize()
      .toLowerCase();
    return haystack.includes(normalizedQuery);
  });
}

export function filterGithubPrs(
  prs: readonly GithubPr[],
  filters: {
    query: string;
    reviewFilter: PrReviewFilter;
  },
): GithubPr[] {
  const normalizedQuery = filters.query.trim().normalize().toLowerCase();
  const numeric = parseNumericLookup(normalizedQuery);

  return prs.filter((pr) => {
    if (filters.reviewFilter !== "all" && pr.reviewDecision !== filters.reviewFilter) {
      return false;
    }
    if (!normalizedQuery) return true;
    if (numeric) {
      if (pr.number === numeric.number) return true;
      return !numeric.prefixed && pr.title.normalize().toLowerCase().includes(normalizedQuery);
    }
    const haystack = [
      `#${pr.number}`,
      pr.title,
      pr.author ?? "",
      pr.headBranch,
      pr.baseBranch,
      pr.reviewDecision,
      pr.reviewDecision.replaceAll("_", " "),
      pr.state,
    ]
      .join(" ")
      .normalize()
      .toLowerCase();
    return haystack.includes(normalizedQuery);
  });
}

export function paginateItems<T>(
  items: readonly T[],
  requestedPage: number,
  perPage: number = GITHUB_PAGE_SIZE,
): PaginationResult<T> {
  const safePerPage = Math.max(1, Math.floor(perPage));
  const total = items.length;
  const pageCount = Math.max(1, Math.ceil(total / safePerPage));
  const page = Math.min(pageCount, Math.max(1, Math.floor(requestedPage)));
  const start = (page - 1) * safePerPage;
  const slice = items.slice(start, start + safePerPage);
  return {
    items: slice,
    page,
    pageCount,
    total,
    startIndex: total === 0 ? 0 : start + 1,
    endIndex: total === 0 ? 0 : start + slice.length,
  };
}

export type PaginationEntry = number | "ellipsis-start" | "ellipsis-end";

export function buildPaginationPages(currentPage: number, pageCount: number): PaginationEntry[] {
  if (pageCount <= 7) {
    return Array.from({ length: pageCount }, (_, i) => i + 1);
  }
  const pages: PaginationEntry[] = [1];
  const windowStart = Math.max(2, currentPage - 1);
  const windowEnd = Math.min(pageCount - 1, currentPage + 1);

  if (windowStart > 2) {
    pages.push("ellipsis-start");
  }
  for (let p = windowStart; p <= windowEnd; p += 1) {
    pages.push(p);
  }
  if (windowEnd < pageCount - 1) {
    pages.push("ellipsis-end");
  }
  pages.push(pageCount);
  return pages;
}

export function describeSyncedScope(params: {
  kind: GithubSubTab;
  totalSynced: number;
  filteredCount: number;
  hasActiveFilter: boolean;
  locale?: "ko" | "en";
}): {
  summary: string;
  mayBeTruncated: boolean;
} {
  const syncedText = params.totalSynced.toLocaleString("en-US");
  const filteredText = params.filteredCount.toLocaleString("en-US");
  const mayBeTruncated = params.totalSynced >= GITHUB_SYNC_BATCH_LIMIT;

  if (params.locale === "ko") {
    const nounKo = params.kind === "issues" ? "이슈" : "PR";
    if (params.hasActiveFilter) {
      return {
        summary: mayBeTruncated
          ? `동기화된 ${nounKo} ${syncedText}건 중 ${filteredText}건 일치 (동기화당 최대 ${GITHUB_SYNC_BATCH_LIMIT}건 · 저장소 전체 건수 미확인)`
          : `동기화된 ${nounKo} ${syncedText}건 중 ${filteredText}건 일치 (동기화 캐시 범위)`,
        mayBeTruncated,
      };
    }
    return {
      summary: mayBeTruncated
        ? `동기화된 ${nounKo} ${syncedText}건 (동기화당 최대 ${GITHUB_SYNC_BATCH_LIMIT}건 · 저장소 전체 건수 미확인)`
        : `동기화된 ${nounKo} ${syncedText}건 (동기화 캐시 범위)`,
      mayBeTruncated,
    };
  }

  const noun = params.kind === "issues" ? "issues" : "PRs";
  if (params.hasActiveFilter) {
    return {
      summary: mayBeTruncated
        ? `${filteredText} matches in ${syncedText} synced ${noun} (up to ${GITHUB_SYNC_BATCH_LIMIT}/sync · repo total unknown)`
        : `${filteredText} matches in ${syncedText} synced ${noun} (synced cache scope)`,
      mayBeTruncated,
    };
  }
  return {
    summary: mayBeTruncated
      ? `${syncedText} synced ${noun} (up to ${GITHUB_SYNC_BATCH_LIMIT}/sync · repo total unknown)`
      : `${syncedText} synced ${noun} (synced cache scope)`,
    mayBeTruncated,
  };
}
