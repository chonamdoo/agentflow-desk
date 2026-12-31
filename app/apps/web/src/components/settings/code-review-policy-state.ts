import type {
  AfBoardRunReview,
  AfReviewModelOption,
  AfReviewPolicy,
  AfReviewPolicyCandidate,
  AfReviewPolicySlot,
  AfReviewStatusResponse,
  AfReviewUnit,
  ProviderAccountWithStatus,
  RateLimitWindow,
  UpdateAfReviewPolicyRequest,
} from "@codeden/contracts";
import { limitResetLabel } from "@/lib/usage-limit";

export interface CodeReviewPolicyDraft {
  readonly revision: string | null;
  readonly parallel: boolean;
  readonly maxRounds: number;
  readonly slots: readonly AfReviewPolicySlot[];
}

export interface ReviewAccountOption {
  readonly id: string;
  readonly label: string;
}

export type ReviewLifecycleKind =
  | "quota_5h"
  | "quota_weekly"
  | "cancelled"
  | "auth_lost"
  | "failing_over"
  | "held"
  | "reauth"
  | "resume"
  | "unavailable"
  | "ready";

export interface ReviewLifecycleBadge {
  readonly kind: ReviewLifecycleKind;
  readonly label: string;
  readonly detail: string | null;
  readonly tone: "running" | "needs" | "done" | "failed" | "idle" | "refusal";
}

export interface FormattedReviewPolicyError {
  readonly code: string;
  readonly title: string;
  readonly detail: string;
  readonly isConflict: boolean;
  readonly isKitTooOld: boolean;
}

export interface ProviderAliasDescriptor {
  readonly id: string;
  readonly aliases?: readonly string[];
}

export function normalizeProvider(
  raw: string,
  descriptors?: readonly ProviderAliasDescriptor[],
): string {
  const lower = raw.trim().toLowerCase();
  if (!descriptors || descriptors.length === 0) return lower;
  for (const descriptor of descriptors) {
    if (descriptor.id.trim().toLowerCase() === lower) {
      return descriptor.id.trim().toLowerCase();
    }
    if (descriptor.aliases?.some((alias) => alias.trim().toLowerCase() === lower)) {
      return descriptor.id.trim().toLowerCase();
    }
  }
  return lower;
}

export function getUnitAccountOptions(
  unit: AfReviewUnit | undefined,
  dbAccounts: readonly ProviderAccountWithStatus[],
  descriptors?: readonly ProviderAliasDescriptor[],
): ReviewAccountOption[] {
  if (!unit) return [{ id: "default", label: "default" }];
  const provider = normalizeProvider(unit.provider, descriptors);
  const labelById = new Map<string, string>();
  for (const item of dbAccounts) {
    if (normalizeProvider(item.account.providerKind, descriptors) !== provider) continue;
    if (!item.account.enabled || item.account.archivedAt !== null) continue;
    labelById.set(item.account.id, item.account.label);
  }
  if (unit.accountIds !== undefined) {
    return unit.accountIds.map((id, idx) => ({
      id,
      label: labelById.get(id) ?? unit.accountLabels[idx] ?? id,
    }));
  }
  if (labelById.size > 0) {
    return Array.from(labelById.entries()).map(([id, label]) => ({ id, label }));
  }
  return [{ id: "default", label: unit.accountLabels[0] ?? "default" }];
}

export function getModelsForProvider(
  status: AfReviewStatusResponse,
  provider: string,
  descriptors?: readonly ProviderAliasDescriptor[],
): readonly AfReviewModelOption[] {
  const key = normalizeProvider(provider, descriptors);
  return status.availableModels[key] ?? status.availableModels[provider] ?? [];
}

export function getEffortsForModel(
  status: AfReviewStatusResponse,
  provider: string,
  modelId: string | null | undefined,
  descriptors?: readonly ProviderAliasDescriptor[],
): readonly string[] {
  const key = normalizeProvider(provider, descriptors);
  const supportsEffort = status.supportsEffort[key] ?? status.supportsEffort[provider] ?? false;
  if (!supportsEffort) return [];
  const models = getModelsForProvider(status, key, descriptors);
  const found = modelId ? models.find((m) => m.id === modelId) : models[0];
  if (found) return found.efforts;
  return ["low", "medium", "high"];
}

function defaultCandidateForProvider(
  status: AfReviewStatusResponse,
  provider: string,
  dbAccounts: readonly ProviderAccountWithStatus[],
  preferredAccountId?: string,
  descriptors?: readonly ProviderAliasDescriptor[],
): AfReviewPolicyCandidate {
  const unit = status.units.find(
    (u) => normalizeProvider(u.provider, descriptors) === normalizeProvider(provider, descriptors),
  );
  const accountOptions = getUnitAccountOptions(unit, dbAccounts, descriptors);
  const hasExplicitEmptyAllowlist = unit?.accountIds !== undefined && unit.accountIds.length === 0;
  const accountId =
    preferredAccountId && accountOptions.some((a) => a.id === preferredAccountId)
      ? preferredAccountId
      : (accountOptions[0]?.id ?? (hasExplicitEmptyAllowlist ? "" : "default"));
  const models = getModelsForProvider(status, provider, descriptors);
  const firstModel = models[0];
  const efforts = getEffortsForModel(status, provider, firstModel?.id, descriptors);
  const defaultEffort =
    firstModel?.defaultEffort && efforts.includes(firstModel.defaultEffort)
      ? firstModel.defaultEffort
      : undefined;
  return {
    provider: unit?.provider ?? provider,
    account_id: accountId,
    ...(firstModel ? { model: firstModel.id } : {}),
    ...(defaultEffort ? { effort: defaultEffort } : {}),
  };
}

function defaultProviderForNewSlot(
  status: AfReviewStatusResponse,
  existingSlots: readonly AfReviewPolicySlot[],
  descriptors?: readonly ProviderAliasDescriptor[],
): string {
  const usable = status.units.filter((u) => u.usable);
  const pool = usable.length > 0 ? usable : status.units;
  const usedProviders = new Set(
    existingSlots.map((s) => normalizeProvider(s.primary.provider, descriptors)),
  );
  const unused = pool.find((u) => !usedProviders.has(normalizeProvider(u.provider, descriptors)));
  return unused?.provider ?? pool[0]?.provider ?? "";
}

function nextSlotId(existingSlots: readonly AfReviewPolicySlot[]): string {
  const used = new Set(existingSlots.map((s) => s.id));
  for (let i = 1; i <= existingSlots.length + 32; i += 1) {
    const candidate = `slot-${i}`;
    if (!used.has(candidate)) return candidate;
  }
  return `slot-${Date.now()}`;
}

export function draftFromReviewStatus(
  status: AfReviewStatusResponse,
  dbAccounts: readonly ProviderAccountWithStatus[] = [],
  descriptors?: readonly ProviderAliasDescriptor[],
): CodeReviewPolicyDraft {
  const minCap = status.minRoundsCap ?? 1;
  const maxCap = status.maxRoundsCap ?? 3;
  const clampRounds = (value: number) => Math.max(minCap, Math.min(maxCap, Math.trunc(value)));
  if (status.policy && status.policy.slots.length > 0) {
    return {
      revision: status.revision ?? status.policy.revision ?? null,
      parallel: status.policy.parallel,
      maxRounds: clampRounds(status.policy.max_rounds),
      slots: status.policy.slots.map((slot) => ({
        id: slot.id,
        primary: { ...slot.primary },
        backups: slot.backups.map((b) => ({ ...b })),
      })),
    };
  }
  if (status.declared.slots.length > 0) {
    const slots: AfReviewPolicySlot[] = status.declared.slots.map((declared, idx) => {
      const unit = status.units.find(
        (u) =>
          normalizeProvider(u.provider, descriptors) ===
          normalizeProvider(declared.provider, descriptors),
      );
      const accounts = getUnitAccountOptions(unit, dbAccounts, descriptors);
      return {
        id: `slot-${idx + 1}`,
        primary: {
          provider: declared.provider,
          account_id: accounts[0]?.id ?? "default",
          ...(declared.model ? { model: declared.model } : {}),
          ...(declared.effort ? { effort: declared.effort } : {}),
        },
        backups: [],
      };
    });
    return {
      revision: status.revision ?? null,
      parallel: status.declared.maxParallel > 1,
      maxRounds: clampRounds(3),
      slots,
    };
  }
  const provider = defaultProviderForNewSlot(status, [], descriptors);
  return {
    revision: status.revision ?? null,
    parallel: false,
    maxRounds: clampRounds(3),
    slots: [
      {
        id: "slot-1",
        primary: defaultCandidateForProvider(status, provider, dbAccounts, undefined, descriptors),
        backups: [],
      },
    ],
  };
}

function cleanCandidate(candidate: AfReviewPolicyCandidate): AfReviewPolicyCandidate {
  const model = candidate.model?.trim() || undefined;
  const effort = candidate.effort?.trim() || undefined;
  return {
    provider: candidate.provider.trim(),
    account_id: candidate.account_id.trim(),
    ...(model ? { model } : {}),
    ...(effort ? { effort } : {}),
  };
}

export function getDraftAccountBlockers(
  draft: CodeReviewPolicyDraft,
  status: AfReviewStatusResponse,
  descriptors?: readonly ProviderAliasDescriptor[],
): string[] {
  const blockers: string[] = [];
  const checkCandidate = (label: string, candidate: AfReviewPolicyCandidate) => {
    const unit = status.units.find(
      (u) =>
        normalizeProvider(u.provider, descriptors) ===
        normalizeProvider(candidate.provider, descriptors),
    );
    const explicitlyEmpty = unit?.accountIds !== undefined && unit.accountIds.length === 0;
    if (explicitlyEmpty || !candidate.account_id.trim()) {
      blockers.push(`${label} (${candidate.provider})`);
    }
  };
  for (const slot of draft.slots) {
    checkCandidate(slot.id, slot.primary);
    for (let i = 0; i < slot.backups.length; i += 1) {
      const backup = slot.backups[i];
      if (backup) {
        checkCandidate(`${slot.id} 대체 #${i + 1}`, backup);
      }
    }
  }
  return blockers;
}

export function buildUpdatePolicyPayload(
  projectId: string,
  draft: CodeReviewPolicyDraft,
): UpdateAfReviewPolicyRequest {
  const revision = draft.revision?.trim() || undefined;
  const policy: AfReviewPolicy = {
    ...(revision ? { revision } : {}),
    parallel: draft.parallel,
    max_rounds: draft.maxRounds,
    slots: draft.slots.map((slot) => ({
      id: slot.id.trim(),
      primary: cleanCandidate(slot.primary),
      backups: slot.backups.map(cleanCandidate),
    })),
  };
  return {
    projectId,
    ...(revision ? { revision } : {}),
    policy,
  };
}

export function addReviewerSlot(
  draft: CodeReviewPolicyDraft,
  status: AfReviewStatusResponse,
  dbAccounts: readonly ProviderAccountWithStatus[],
  descriptors?: readonly ProviderAliasDescriptor[],
): CodeReviewPolicyDraft {
  const provider = defaultProviderForNewSlot(status, draft.slots, descriptors);
  const unit = status.units.find(
    (u) => normalizeProvider(u.provider, descriptors) === normalizeProvider(provider, descriptors),
  );
  const accountOptions = getUnitAccountOptions(unit, dbAccounts, descriptors);
  const usedKeys = new Set(
    draft.slots.map(
      (s) => `${normalizeProvider(s.primary.provider, descriptors)}:${s.primary.account_id}`,
    ),
  );
  const unusedAccount = accountOptions.find(
    (acc) => !usedKeys.has(`${normalizeProvider(provider, descriptors)}:${acc.id}`),
  );
  const primary = defaultCandidateForProvider(
    status,
    provider,
    dbAccounts,
    unusedAccount?.id,
    descriptors,
  );
  return {
    ...draft,
    slots: [
      ...draft.slots,
      {
        id: nextSlotId(draft.slots),
        primary,
        backups: [],
      },
    ],
  };
}

export function removeReviewerSlot(
  draft: CodeReviewPolicyDraft,
  slotIndex: number,
): CodeReviewPolicyDraft {
  if (draft.slots.length <= 1) return draft;
  if (slotIndex < 0 || slotIndex >= draft.slots.length) return draft;
  return {
    ...draft,
    slots: draft.slots.filter((_, idx) => idx !== slotIndex),
  };
}

function patchCandidate(
  current: AfReviewPolicyCandidate,
  patch: Partial<AfReviewPolicyCandidate>,
  status: AfReviewStatusResponse,
  dbAccounts: readonly ProviderAccountWithStatus[],
  descriptors?: readonly ProviderAliasDescriptor[],
): AfReviewPolicyCandidate {
  const nextProvider = patch.provider ?? current.provider;
  const providerChanged =
    normalizeProvider(nextProvider, descriptors) !==
    normalizeProvider(current.provider, descriptors);
  if (providerChanged) {
    return defaultCandidateForProvider(status, nextProvider, dbAccounts, undefined, descriptors);
  }
  const nextModel =
    patch.model !== undefined ? patch.model || undefined : current.model || undefined;
  const validEfforts = getEffortsForModel(status, nextProvider, nextModel, descriptors);
  const rawEffort =
    patch.effort !== undefined ? patch.effort || undefined : current.effort || undefined;
  const nextEffort = rawEffort && validEfforts.includes(rawEffort) ? rawEffort : undefined;
  return {
    provider: nextProvider,
    account_id: patch.account_id ?? current.account_id,
    ...(nextModel ? { model: nextModel } : {}),
    ...(nextEffort ? { effort: nextEffort } : {}),
  };
}

export function updateSlotPrimary(
  draft: CodeReviewPolicyDraft,
  slotIndex: number,
  patch: Partial<AfReviewPolicyCandidate>,
  status: AfReviewStatusResponse,
  dbAccounts: readonly ProviderAccountWithStatus[],
  descriptors?: readonly ProviderAliasDescriptor[],
): CodeReviewPolicyDraft {
  return {
    ...draft,
    slots: draft.slots.map((slot, idx) =>
      idx === slotIndex
        ? { ...slot, primary: patchCandidate(slot.primary, patch, status, dbAccounts, descriptors) }
        : slot,
    ),
  };
}

export function addSlotBackup(
  draft: CodeReviewPolicyDraft,
  slotIndex: number,
  status: AfReviewStatusResponse,
  dbAccounts: readonly ProviderAccountWithStatus[],
  descriptors?: readonly ProviderAliasDescriptor[],
): CodeReviewPolicyDraft {
  const target = draft.slots[slotIndex];
  if (!target) return draft;
  const existingKeys = new Set([
    `${normalizeProvider(target.primary.provider, descriptors)}:${target.primary.account_id}`,
    ...target.backups.map((b) => `${normalizeProvider(b.provider, descriptors)}:${b.account_id}`),
  ]);
  const usable = status.units.filter((u) => u.usable);
  const pool = usable.length > 0 ? usable : status.units;
  let chosen: AfReviewPolicyCandidate | null = null;
  for (const unit of pool) {
    for (const acc of getUnitAccountOptions(unit, dbAccounts, descriptors)) {
      const key = `${normalizeProvider(unit.provider, descriptors)}:${acc.id}`;
      if (!existingKeys.has(key)) {
        chosen = defaultCandidateForProvider(
          status,
          unit.provider,
          dbAccounts,
          acc.id,
          descriptors,
        );
        break;
      }
    }
    if (chosen) break;
  }
  if (!chosen) {
    const fallbackProvider = pool[0]?.provider ?? target.primary.provider;
    chosen = defaultCandidateForProvider(
      status,
      fallbackProvider,
      dbAccounts,
      undefined,
      descriptors,
    );
  }
  return {
    ...draft,
    slots: draft.slots.map((slot, idx) =>
      idx === slotIndex ? { ...slot, backups: [...slot.backups, chosen] } : slot,
    ),
  };
}

export function updateSlotBackup(
  draft: CodeReviewPolicyDraft,
  slotIndex: number,
  backupIndex: number,
  patch: Partial<AfReviewPolicyCandidate>,
  status: AfReviewStatusResponse,
  dbAccounts: readonly ProviderAccountWithStatus[],
  descriptors?: readonly ProviderAliasDescriptor[],
): CodeReviewPolicyDraft {
  return {
    ...draft,
    slots: draft.slots.map((slot, idx) =>
      idx === slotIndex
        ? {
            ...slot,
            backups: slot.backups.map((b, bIdx) =>
              bIdx === backupIndex ? patchCandidate(b, patch, status, dbAccounts, descriptors) : b,
            ),
          }
        : slot,
    ),
  };
}

export function moveSlotBackup(
  draft: CodeReviewPolicyDraft,
  slotIndex: number,
  backupIndex: number,
  direction: "up" | "down",
): CodeReviewPolicyDraft {
  const slot = draft.slots[slotIndex];
  if (!slot) return draft;
  const swapIndex = direction === "up" ? backupIndex - 1 : backupIndex + 1;
  if (
    backupIndex < 0 ||
    backupIndex >= slot.backups.length ||
    swapIndex < 0 ||
    swapIndex >= slot.backups.length
  ) {
    return draft;
  }
  const nextBackups = [...slot.backups];
  const current = nextBackups[backupIndex];
  const neighbor = nextBackups[swapIndex];
  if (!current || !neighbor) return draft;
  nextBackups[backupIndex] = neighbor;
  nextBackups[swapIndex] = current;
  return {
    ...draft,
    slots: draft.slots.map((s, idx) => (idx === slotIndex ? { ...s, backups: nextBackups } : s)),
  };
}

export function removeSlotBackup(
  draft: CodeReviewPolicyDraft,
  slotIndex: number,
  backupIndex: number,
): CodeReviewPolicyDraft {
  return {
    ...draft,
    slots: draft.slots.map((slot, idx) =>
      idx === slotIndex
        ? { ...slot, backups: slot.backups.filter((_, bIdx) => bIdx !== backupIndex) }
        : slot,
    ),
  };
}

export function isPolicyDraftDirty(
  draft: CodeReviewPolicyDraft,
  baseline: CodeReviewPolicyDraft,
): boolean {
  return JSON.stringify(draft) !== JSON.stringify(baseline);
}

export function formatSubscriptionTier(usableAccountCount: number): {
  readonly tier: "zero" | "single" | "multi";
  readonly label: string;
  readonly summary: string;
} {
  if (usableAccountCount <= 0) {
    return {
      tier: "zero",
      label: "구독 0개",
      summary:
        "사용 가능한 리뷰어 구독이 없습니다. 프로바이더 계정을 연결한 뒤 리뷰 정책을 저장하세요.",
    };
  }
  if (usableAccountCount === 1) {
    return {
      tier: "single",
      label: "단일 구독 (1개)",
      summary:
        "단일 구독으로 순차 또는 단일 슬롯 리뷰를 구성할 수 있습니다. 단일 슬롯의 실제 동시성은 항상 1입니다.",
    };
  }
  return {
    tier: "multi",
    label: `복수 구독 (${usableAccountCount}개)`,
    summary:
      "복수 구독을 슬롯별 주 후보와 명시적 대체 후보로 배치해 병렬 리뷰를 실행할 수 있습니다.",
  };
}

function classifyWindowLimit(window: RateLimitWindow): ReviewLifecycleBadge | null {
  if (
    window.stale ||
    window.quotaOrigin === "stale" ||
    (window.status !== "warning" && window.status !== "limited" && window.status !== "restricted")
  ) {
    return null;
  }
  const id = window.windowId.toLowerCase();
  const isFiveHour = id.includes("5h") || id.includes("five") || id.includes("session");
  const isWeekly = id.includes("week") || id.includes("7d");
  if (!isFiveHour && !isWeekly) return null;
  const exhausted = window.status === "limited" || window.status === "restricted";
  const formattedReset = window.resetsAt ? limitResetLabel(window.resetsAt, "ko") : "";
  const resetNote = window.resetsAt
    ? `초기화 ${formattedReset || window.resetsAt}`
    : "초기화 시각 미확인";
  const pct = (() => {
    if (window.usedPercent === null || !Number.isFinite(window.usedPercent)) {
      return "한도 상태 보고됨";
    }
    const clamped = Math.max(0, Math.min(100, window.usedPercent));
    if (clamped > 99 && clamped < 100 && window.remainingIsZero === false) {
      return "1% 미만 남음 (99% 초과 사용)";
    }
    if (window.remainingIsZero === true || clamped >= 100) {
      return "0% 남음 (100% 사용)";
    }
    const remaining = Math.max(0, Math.min(100, 100 - Math.round(clamped)));
    const used = 100 - remaining;
    return `${remaining}% 남음 (${used}% 사용)`;
  })();
  return {
    kind: isFiveHour ? "quota_5h" : "quota_weekly",
    label: isFiveHour
      ? exhausted
        ? "5시간 한도 소진"
        : "5시간 한도 임박"
      : exhausted
        ? "주간 한도 소진"
        : "주간 한도 임박",
    detail: `${pct} · ${resetNote}`,
    tone: exhausted ? "failed" : "needs",
  };
}

export function classifyUnitLifecycleBadges(params: {
  readonly unit: AfReviewUnit;
  readonly accounts: readonly ProviderAccountWithStatus[];
  readonly windows: readonly RateLimitWindow[];
  readonly projectHeld: boolean;
  readonly activeRunReviews: readonly AfBoardRunReview[];
  readonly descriptors?: readonly ProviderAliasDescriptor[];
}): ReviewLifecycleBadge[] {
  const { unit, accounts, windows, projectHeld, activeRunReviews, descriptors } = params;
  const provider = normalizeProvider(unit.provider, descriptors);
  const badges: ReviewLifecycleBadge[] = [];
  const matchingAccounts = accounts.filter(
    (a) => normalizeProvider(a.account.providerKind, descriptors) === provider,
  );
  const matchingWindows = [
    ...windows.filter((w) => normalizeProvider(w.provider, descriptors) === provider),
    ...matchingAccounts.flatMap((a) => a.status.quotaSnapshot.windows),
  ];

  const seenKinds = new Set<ReviewLifecycleKind>();
  for (const w of matchingWindows) {
    const badge = classifyWindowLimit(w);
    if (badge && !seenKinds.has(badge.kind)) {
      seenKinds.add(badge.kind);
      badges.push(badge);
    }
  }

  const hasAuthLost =
    unit.loggedIn === false ||
    unit.reason === "logged_out" ||
    unit.reason === "no_credential" ||
    matchingAccounts.some((a) =>
      ["not_connected", "needs_login", "missing_key", "error"].includes(a.status.authState),
    );
  const hasReauth = matchingAccounts.some((a) => a.status.authState === "expiring");
  const hasCancelled = matchingAccounts.some(
    (a) => a.account.archivedAt !== null || !a.account.enabled,
  );

  if (hasCancelled) {
    seenKinds.add("cancelled");
    badges.push({
      kind: "cancelled",
      label: "취소·비활성 계정",
      detail: "비활성화되었거나 해제된 계정으로 이전 응답은 채택되지 않습니다.",
      tone: "idle",
    });
  }
  if (hasAuthLost) {
    badges.push({
      kind: "auth_lost",
      label: "권한 상실",
      detail: "인증이 해제되었거나 로그인 확인이 필요합니다. 재인증 후 새 시도로만 채택됩니다.",
      tone: "failed",
    });
  } else if (hasReauth) {
    badges.push({
      kind: "reauth",
      label: "재인증 필요",
      detail: "로그인 만료가 임박해 재인증이 필요합니다.",
      tone: "needs",
    });
  }

  for (const rev of activeRunReviews) {
    for (const slot of rev.slots) {
      if (normalizeProvider(slot.reviewer, descriptors) !== provider) continue;
      const verdict = (slot.verdict ?? "").toLowerCase();
      if (verdict.includes("fallback") || verdict.includes("failover")) {
        if (!seenKinds.has("failing_over")) {
          seenKinds.add("failing_over");
          badges.push({
            kind: "failing_over",
            label: "대체 중",
            detail: "지정된 대체 후보 순서대로 새 시도를 진행 중입니다.",
            tone: "running",
          });
        }
      } else if (verdict.includes("cancel")) {
        if (!seenKinds.has("cancelled")) {
          seenKinds.add("cancelled");
          badges.push({
            kind: "cancelled",
            label: "시도 취소됨",
            detail: "취소된 시도는 승인으로 집계되지 않습니다.",
            tone: "idle",
          });
        }
      } else if (verdict.includes("hold") || verdict.includes("wait")) {
        if (!seenKinds.has("held")) {
          seenKinds.add("held");
          badges.push({
            kind: "held",
            label: "보류 중",
            detail: "한도 확인 또는 대체 후보 대기로 보류 상태입니다.",
            tone: "needs",
          });
        }
      }
    }
  }

  if (projectHeld && !seenKinds.has("held")) {
    badges.push({
      kind: "held",
      label: "보류",
      detail: "프로젝트 또는 전체 보류 상태에서는 새 리뷰 시도를 시작하지 않습니다.",
      tone: "refusal",
    });
  }

  if (badges.length === 0 && unit.usable) {
    badges.push({
      kind: "resume",
      label: "재개·실행 가능",
      detail: "소유자 계정과 샌드박스 조건이 확인되어 바로 검토할 수 있습니다.",
      tone: "done",
    });
  } else if (badges.length === 0 && !unit.usable) {
    const reasonDetail: Record<string, string> = {
      disabled: "설정에서 비활성화된 프로바이더입니다.",
      not_pinned: "프로젝트 kit에 고정(pinned)되지 않아 리뷰어로 실행할 수 없습니다.",
      no_launcher: "프로바이더 실행기(CLI)가 확인되지 않았습니다.",
      no_backend: "샌드박스 실행 백엔드가 준비되지 않았습니다.",
      unknown: "프로바이더 실행 가능 여부를 확인할 수 없습니다.",
    };
    const reasonKey = unit.reason ?? (unit.disabled ? "disabled" : "unknown");
    badges.push({
      kind: "unavailable",
      label: "사용 불가",
      detail: reasonDetail[reasonKey] ?? `리뷰어 실행 조건 미충족 (${reasonKey}).`,
      tone: "idle",
    });
  }

  return badges;
}

export function formatReviewPolicyError(err: unknown): FormattedReviewPolicyError {
  const code =
    typeof err === "object" &&
    err !== null &&
    "code" in err &&
    typeof (err as { code?: unknown }).code === "string"
      ? (err as { code: string }).code
      : "unknown_error";
  const rawMessage = err instanceof Error ? err.message : String(err);

  switch (code) {
    case "kit_too_old":
      return {
        code,
        title: "구버전 kit에서는 확장 리뷰 정책을 저장할 수 없습니다",
        detail: `프로젝트 kit에 afdesk/9 지원이 필요합니다. (${rawMessage})`,
        isConflict: false,
        isKitTooOld: true,
      };
    case "review_revision_conflict":
      return {
        code,
        title: "다른 기기나 세션에서 리뷰 정책이 먼저 변경되었습니다",
        detail:
          "입력 중인 초안은 덮어쓰지 않고 유지했습니다. 최신 정책을 다시 불러온 뒤 반영하세요.",
        isConflict: true,
        isKitTooOld: false,
      };
    case "stack_conflict":
      return {
        code,
        title: "스택별 리뷰 정책이 서로 다릅니다",
        detail:
          "모든 스택이 같은 정책을 가리키도록 최신 정책을 확인한 뒤 전체 정책을 다시 저장하세요.",
        isConflict: true,
        isKitTooOld: false,
      };
    case "review_policy_required":
      return {
        code,
        title: "확장 정책을 지원하는 실행기가 필요합니다",
        detail: rawMessage,
        isConflict: false,
        isKitTooOld: true,
      };
    case "unauthorized_account":
      return {
        code,
        title: "허용되지 않은 계정입니다",
        detail: `소유자에게 허용된 실행기 계정만 선택할 수 있습니다. (${rawMessage})`,
        isConflict: false,
        isKitTooOld: false,
      };
    case "duplicate_primary_candidate":
    case "duplicate_slot_candidate":
    case "duplicate_slot_id":
      return {
        code,
        title: "중복된 슬롯 또는 리뷰어 후보가 있습니다",
        detail: rawMessage,
        isConflict: false,
        isKitTooOld: false,
      };
    case "unsupported_combination":
    case "invalid_model":
    case "invalid_effort":
      return {
        code,
        title: "실행기에서 지원하지 않는 모델 또는 추론 강도 조합입니다",
        detail: rawMessage,
        isConflict: false,
        isKitTooOld: false,
      };
    default:
      return {
        code,
        title: "리뷰 정책을 저장하지 못했습니다",
        detail: rawMessage,
        isConflict: false,
        isKitTooOld: false,
      };
  }
}
