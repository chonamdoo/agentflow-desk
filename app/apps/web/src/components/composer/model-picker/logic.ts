import type {
  ModelInfo,
  ModelRef,
  ProviderAccountWithStatus,
  ProviderInfo,
  ReasoningEffort,
  ServiceTierInfo,
  SetupCheck,
} from "@codeden/contracts";
import { translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { aliasFor, DEFAULT_MODEL_ID } from "./alias";
import { resolveProviderDiscoverySummary } from "./discovery-status";

const isKoLocale = () => useLocaleStore.getState().language === "ko";

/**
 * Pure rules behind the provider, model and effort picker. Nothing here branches on a provider
 * id: models, effort levels and capabilities all come from the provider itself.
 */

/** What the picker edits. `model: null` and `effort: null` mean "use the default". */
export interface AccountBadgeState {
  text: string;
  kind: "multi" | "host" | "unknown";
}

export interface ModelChoice {
  provider: string;
  accountId?: string | null;
  model: string | null;
  effort: ReasoningEffort | null;
  serviceTier?: string | null;
}

export const STANDARD_SERVICE_TIER = "standard";

export function speedTiers(model: ModelInfo | undefined): ServiceTierInfo[] {
  return model?.serviceTiers ?? [];
}

export function clampServiceTier(
  tiers: readonly ServiceTierInfo[],
  serviceTier: string | null | undefined,
): string | null {
  if (!serviceTier || serviceTier === STANDARD_SERVICE_TIER) return null;
  return tiers.some((tier) => tier.id === serviceTier) ? serviceTier : null;
}

export function speedTierLabel(
  tierId: string | null | undefined,
  tiers: readonly ServiceTierInfo[],
  lang: "ko" | "en",
): string {
  if (!tierId || tierId === STANDARD_SERVICE_TIER) {
    return lang === "ko" ? "보통" : "Standard";
  }
  if (tierId === "fast") return lang === "ko" ? "빠름" : "Fast";
  if (tierId === "ultrafast") return lang === "ko" ? "초고속" : "Ultrafast";
  return tiers.find((tier) => tier.id === tierId)?.label ?? tierId;
}

export const EFFORT_ORDER: readonly ReasoningEffort[] = [
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
];

/** A model's effort levels from lowest to highest, without duplicates. */
export function sortEfforts(efforts: readonly ReasoningEffort[]): ReasoningEffort[] {
  return EFFORT_ORDER.filter((e) => efforts.includes(e));
}

export { aliasFor, DEFAULT_MODEL_ID };

/** The model a choice points at, and how it got there. */
export interface ResolvedModel {
  model: ModelInfo | undefined;
  /** The choice is "the default" (null or `default`), resolved to the provider's default model. */
  followsDefault: boolean;
  /** A stored id the provider no longer lists; shown as-is rather than swapped for another. */
  missing: string | null;
}

/**
 * Resolve a stored model id: an exact match; `null` or `default` as the provider's default model
 * (its `isDefault` entry, else its first); a full id as the alias entry that runs it (see
 * `aliasFor`); anything else as missing.
 */
export function resolveModel(
  provider: ProviderInfo | undefined,
  modelId: string | null,
): ResolvedModel {
  const exact = modelId !== null ? provider?.models.find((m) => m.id === modelId) : undefined;
  if (exact) return { model: exact, followsDefault: false, missing: null };
  if (modelId === null || modelId === DEFAULT_MODEL_ID) {
    const listed = provider?.models.find((m) => m.id === DEFAULT_MODEL_ID);
    if (listed) return { model: listed, followsDefault: false, missing: null };
    const model = provider?.models.find((m) => m.isDefault) ?? provider?.models[0];
    return { model, followsDefault: Boolean(model), missing: null };
  }
  const alias = aliasFor(provider, modelId);
  if (alias) return { model: alias, followsDefault: false, missing: null };
  return { model: undefined, followsDefault: false, missing: modelId };
}

/** How a resolved model is named: "Default (x)" when it follows the provider's default. */
export function modelName(resolved: ResolvedModel): string | null {
  if (resolved.missing) return resolved.missing;
  if (!resolved.model) return null;
  return resolved.followsDefault ? `Default (${resolved.model.label})` : resolved.model.label;
}

const KO_MODEL_DESCRIPTIONS: Readonly<Record<string, string>> = {
  "Best for everyday, complex tasks": "일상적이고 복잡한 작업에 가장 좋아요",
  "Most capable for complex work": "복잡한 작업에 가장 뛰어난 모델",
  "Fast and capable for everyday tasks": "일상 작업에 빠르고 유능한 모델",
  "Fastest, for quick answers": "빠른 답변을 위한 가장 빠른 모델",
  "Flagship model for agentic coding": "에이전트 코딩을 위한 대표 모델",
  "Faster and cheaper Sol": "더 빠르고 저렴한 Sol",
  "Long-running, project-scale work": "장시간 프로젝트 규모 작업용",
  "Smaller Astra for routine changes": "반복 수정용 소형 Astra",
  "General reasoning across domains": "다양한 분야의 범용 추론",
  "Previous generation": "이전 세대",
  "Previous generation, smaller": "이전 세대 소형 모델",
  "Older model, kept for compatibility": "호환성을 위해 유지되는 구형 모델",
  "The model selected in Antigravity (agy)": "Antigravity (agy)에서 선택된 모델",
};

export function localizeModelLabel(
  raw: string,
  lang: "ko" | "en",
  translate: (
    key:
      | "composer.model.defaultRecommended"
      | "composer.model.defaultShort"
      | "composer.model.defaultWithName",
    vars?: Record<string, string>,
  ) => string,
): string {
  if (lang !== "ko") return raw;
  if (raw === "Default (recommended)") return translate("composer.model.defaultRecommended");
  if (raw === "Default") return translate("composer.model.defaultShort");
  if (raw.startsWith("Default (") && raw.endsWith(")")) {
    return translate("composer.model.defaultWithName", { name: raw.slice("Default (".length, -1) });
  }
  return raw;
}

export function localizeModelDescription(raw: string, lang: "ko" | "en"): string {
  if (lang !== "ko") return raw;
  const direct = KO_MODEL_DESCRIPTIONS[raw];
  if (direct) return direct;
  const parts = raw.split(" · ");
  if (parts.length > 1) {
    let changed = false;
    const translated = parts.map((part) => {
      const hit = KO_MODEL_DESCRIPTIONS[part];
      if (hit) {
        changed = true;
        return hit;
      }
      return part;
    });
    if (changed) return translated.join(" · ");
  }
  return raw;
}

/** Effort levels the picker should offer for a model (none when the provider has no effort). */
export function effortLevels(
  provider: ProviderInfo | undefined,
  model: ModelInfo | undefined,
): ReasoningEffort[] {
  if (!provider?.capabilities.reasoningEffort || !model) return [];
  return sortEfforts(model.efforts);
}

/**
 * Effort levels for a resolved choice, and the default among them. A stored id the provider
 * doesn't list (and no alias covers) gets the provider default model's levels: the provider
 * still runs it, and its effort can still be set.
 */
export function resolvedEfforts(
  provider: ProviderInfo | undefined,
  resolved: ResolvedModel,
): { levels: ReasoningEffort[]; defaultEffort: ReasoningEffort | undefined } {
  const model = resolved.missing ? resolveModel(provider, null).model : resolved.model;
  return { levels: effortLevels(provider, model), defaultEffort: model?.defaultEffort };
}

/**
 * Keep an effort valid for a model. A supported value is kept; otherwise the model's default,
 * otherwise the nearest supported level. Models without levels get `null`, and `null` (use the
 * default) stays `null`.
 */
export function clampEffort(
  levels: readonly ReasoningEffort[],
  effort: ReasoningEffort | null,
  defaultEffort?: ReasoningEffort,
): ReasoningEffort | null {
  if (levels.length === 0 || effort === null) return null;
  if (levels.includes(effort)) return effort;
  if (defaultEffort && levels.includes(defaultEffort)) return defaultEffort;
  const want = EFFORT_ORDER.indexOf(effort);
  let best = levels[0] ?? null;
  for (const level of levels) {
    const distance = Math.abs(EFFORT_ORDER.indexOf(level) - want);
    if (best === null || distance < Math.abs(EFFORT_ORDER.indexOf(best) - want)) best = level;
  }
  return best;
}

/** The effort that will actually run: the chosen one if valid, else the model's default. */
export function effectiveEffort(
  levels: readonly ReasoningEffort[],
  effort: ReasoningEffort | null,
  defaultEffort?: ReasoningEffort,
): ReasoningEffort | null {
  if (levels.length === 0) return null;
  const chosen = clampEffort(levels, effort, defaultEffort);
  if (chosen) return chosen;
  if (defaultEffort && levels.includes(defaultEffort)) return defaultEffort;
  return levels[Math.floor((levels.length - 1) / 2)] ?? null;
}

/** The choice after picking a model: the effort is clamped to what that model supports. */
export function chooseModel(
  current: ModelChoice,
  provider: ProviderInfo,
  model: ModelInfo,
  normalizeProvider: (id: string) => string = (id) => id.trim().toLowerCase(),
): ModelChoice {
  const levels = effortLevels(provider, model);
  const sameProvider = normalizeProvider(current.provider) === normalizeProvider(provider.id);
  return {
    provider: provider.id,
    ...(sameProvider && current.accountId !== undefined ? { accountId: current.accountId } : {}),
    model: model.id,
    effort: clampEffort(levels, current.effort, model.defaultEffort),
    serviceTier: clampServiceTier(speedTiers(model), current.serviceTier),
  };
}

// Availability

/** Whether a provider can start sessions on this machine, and why not. */
export interface Availability {
  ready: boolean;
  /** Short reason, e.g. "Not signed in". Null when ready. */
  reason: string | null;
  /** The detection message, e.g. "Installed (0.58.0) but not signed in". */
  detail: string | null;
  /** The command that fixes it, when detection knows one. */
  command: string | null;
}

const READY: Availability = { ready: true, reason: null, detail: null, command: null };

/** The reason for an installed CLI that can't run until it is updated (its check's fix). */
export const TOO_OLD = "Too old";

/**
 * Availability from the setup checks, matched by provider id. A provider without a check (or
 * before the first check finishes) counts as ready: the runner loaded it.
 */
export function providerAvailability(
  providerId: string,
  checks: readonly SetupCheck[] | undefined,
): Availability {
  const check = checks?.find((c) => c.id === providerId);
  if (
    !check ||
    check.state === "ok" ||
    check.state === "warning" ||
    (check.state === "unknown" && check.installed)
  ) {
    return READY;
  }
  const isKo = isKoLocale();
  const reason = !check.installed
    ? check.broken?.length
      ? isKo
        ? "설치되었으나 손상됨"
        : "Installed but broken"
      : isKo
        ? "설치되지 않음"
        : "Not installed"
    : check.loggedIn === false
      ? isKo
        ? "로그인 필요"
        : "Not signed in"
      : check.fix?.kind === "upgrade"
        ? isKo
          ? "버전이 오래됨"
          : TOO_OLD
        : isKo
          ? "준비되지 않음"
          : "Not ready";
  return { ready: false, reason, detail: check.message, command: check.fix?.command ?? null };
}

export type ProviderConnectionTarget = "setup" | "providers";

export interface ProviderConnectionNotice {
  reason: string;
  detail: string | null;
  command: string | null;
  failureKind?: string;
  omittedCount?: number;
  primaryAction: { label: string; target: ProviderConnectionTarget };
  secondaryAction?: { label: string; target: ProviderConnectionTarget };
}

function accountAuthIssueReason(
  authState: ProviderAccountWithStatus["status"]["authState"],
): string {
  const isKo = isKoLocale();
  switch (authState) {
    case "needs_login":
      return isKo ? "로그인 필요" : "Not signed in";
    case "missing_key":
      return isKo ? "API 키 없음" : "API key missing";
    case "expiring":
      return isKo ? "세션 만료 예정" : "Session expiring";
    case "error":
      return isKo ? "연결 오류" : "Connection error";
    case "not_connected":
      return isKo ? "연결되지 않음" : "Not connected";
    default:
      return isKo ? "인증 필요" : "Authentication required";
  }
}

export function providerConnectionNotice(
  provider: ProviderInfo,
  availability: Availability,
  accounts?: readonly ProviderAccountWithStatus[],
  opts?: { allModelsDropped?: boolean },
): ProviderConnectionNotice | null {
  const isKo = isKoLocale();
  const matchingAccounts = (accounts ?? []).filter(
    (entry) =>
      entry.account.enabled &&
      entry.account.archivedAt === null &&
      entry.account.providerKind === provider.id,
  );
  const firstUnreadyAccount =
    matchingAccounts.length > 0 &&
    matchingAccounts.every((entry) => entry.status.authState !== "ready")
      ? matchingAccounts[0]
      : undefined;

  const discoverySummary = resolveProviderDiscoverySummary(
    provider.capabilities,
    isKo ? "ko" : "en",
  );
  const discoveryFailureKind =
    "failureKind" in discoverySummary ? discoverySummary.failureKind : undefined;

  if (!availability.ready) {
    const needsAuth =
      availability.reason === "Not signed in" ||
      availability.reason === "로그인 필요" ||
      discoverySummary.kind === "auth_required" ||
      Boolean(firstUnreadyAccount);
    return {
      reason: availability.reason ?? (isKo ? "준비되지 않음" : "Not ready"),
      detail: availability.detail,
      command: availability.command,
      failureKind: discoveryFailureKind,
      primaryAction: { label: isKo ? "설정 열기" : "Open setup", target: "setup" },
      ...(needsAuth
        ? {
            secondaryAction: {
              label: isKo ? "계정 연결" : "Connect account",
              target: "providers",
            },
          }
        : {}),
    };
  }

  if (firstUnreadyAccount) {
    const needsConnect =
      firstUnreadyAccount.status.authState === "not_connected" ||
      firstUnreadyAccount.status.authState === "missing_key";
    return {
      reason: accountAuthIssueReason(firstUnreadyAccount.status.authState),
      detail:
        firstUnreadyAccount.status.errorMessage?.trim() ||
        (isKo
          ? "이 프로바이더를 사용하려면 계정을 연결하거나 다시 인증하세요."
          : "Connect or re-authenticate an account to use this provider."),
      command: null,
      failureKind: discoveryFailureKind,
      primaryAction: {
        label: needsConnect
          ? isKo
            ? "계정 연결"
            : "Connect account"
          : isKo
            ? "계정 다시 연결"
            : "Reconnect account",
        target: "providers",
      },
      secondaryAction: { label: isKo ? "설정 열기" : "Open setup", target: "setup" },
    };
  }

  if (discoverySummary.kind === "auth_required") {
    return {
      reason: discoverySummary.title,
      detail: discoverySummary.detail,
      command: null,
      failureKind: discoverySummary.failureKind,
      primaryAction: {
        label: isKo ? "계정 연결" : "Connect account",
        target: "providers",
      },
      secondaryAction: { label: isKo ? "설정 열기" : "Open setup", target: "setup" },
    };
  }
  if (discoverySummary.kind === "all_omitted") {
    return {
      reason: discoverySummary.title,
      detail: discoverySummary.detail,
      command: null,
      failureKind: discoverySummary.failureKind,
      omittedCount: discoverySummary.omittedCount,
      primaryAction: {
        label: isKo ? "모델 설정 열기" : "Open provider settings",
        target: "providers",
      },
      secondaryAction: { label: isKo ? "설정 열기" : "Open setup", target: "setup" },
    };
  }
  if (discoverySummary.kind === "unavailable") {
    return {
      reason: discoverySummary.title,
      detail: discoverySummary.detail,
      command: null,
      failureKind: discoverySummary.failureKind,
      primaryAction: { label: isKo ? "설정 열기" : "Open setup", target: "setup" },
      secondaryAction: {
        label: isKo ? "계정 연결" : "Connect account",
        target: "providers",
      },
    };
  }

  if (provider.models.length === 0) {
    if (opts?.allModelsDropped) {
      return null;
    }
    return {
      reason: isKo ? "연결된 모델 없음" : "No connected models",
      detail: isKo
        ? "계정을 연결하거나 초기 설정을 실행해 모델을 불러오세요."
        : "Connect an account or run setup to load available models.",
      command: null,
      primaryAction: {
        label: isKo ? `${provider.displayName} 연결` : `Connect ${provider.displayName}`,
        target: "providers",
      },
      secondaryAction: { label: isKo ? "설정 열기" : "Open setup", target: "setup" },
    };
  }

  return null;
}

/** "Not signed in" → "not signed in", to follow a colon or sit in brackets. */
export const lowerFirst = (text: string) => text.charAt(0).toLowerCase() + text.slice(1);

/**
 * A provider's name for a plain list such as a `<select>`, with why it can't run when it can't:
 * "Codex (not signed in)", "Gemini CLI (not installed)".
 */
export function providerOptionLabel(name: string, availability: Availability): string {
  return availability.ready ? name : `${name} (${lowerFirst(availability.reason ?? "Not ready")})`;
}

/** Where the provider of the orchestrator and of PMs is chosen. */
export const ROLE_PROVIDER_SETTING = "Settings → Providers → Defaults per role";

/**
 * How a role session (orchestrator, PM) moves to another provider: its provider is the role's
 * default in settings, and changing that starts a fresh session (§8.1).
 */
export function roleSwitchHint(role: "orchestrator" | "pm"): string {
  if (isKoLocale()) {
    const who = role === "orchestrator" ? "총괄" : "프로젝트 매니저";
    return `${who} 역할의 프로바이더는 설정 → 모델 · 계정 → 역할별 기본 모델에서 바꿀 수 있어요. 바꾸면 다음 메시지부터 새 대화가 시작돼요.`;
  }
  const who = role === "orchestrator" ? "The orchestrator" : "A project manager";
  return `${who} runs on its role's provider: change it in ${ROLE_PROVIDER_SETTING}, and the next message starts a fresh conversation there.`;
}

// Tabs and search

/** Id of the Favourites tab; provider ids can't clash with it (they never contain a colon). */
export const FAVORITES_TAB = ":favorites";

/** One tab in the rail: the starred models across providers, or one provider's models. */
export type PickerTab =
  | { kind: "favorites"; id: typeof FAVORITES_TAB; lockedReason: null }
  | {
      kind: "provider";
      id: string;
      provider: ProviderInfo;
      availability: Availability;
      /** Set when the tab cannot be opened, e.g. a session's provider is fixed. */
      lockedReason: string | null;
      /**
       * A locked provider the session can be handed off to (§9): `ready` opens the handoff
       * dialog on click, `blocked` says why it can't. Absent when no handoff is offered.
       */
      handoff?: "ready" | "blocked";
    };
export type ProviderTab = Extract<PickerTab, { kind: "provider" }>;

/** Whether the session on screen can be handed off to another provider (§9). */
export interface HandoffState {
  /** Why a handoff can't run, or null when it can. */
  blocked: string | null;
  /**
   * `blocked` won't lift on its own, such as a project folder that isn't a git repository: the
   * tiles say the handoff can't be done, not that it is unavailable for now.
   */
  lasting?: boolean;
  inThread?: boolean;
}

/** Why a provider is locked in this session, and whether a handoff to it is offered. */
function lockedTab(
  provider: ProviderInfo,
  lockedProvider: string | undefined,
  handoff: HandoffState | undefined,
  switchHint: string | undefined,
): Pick<ProviderTab, "lockedReason" | "handoff"> {
  if (!lockedProvider || provider.id === lockedProvider) return { lockedReason: null };
  const isKo = isKoLocale();
  const name = provider.displayName;
  const newSession = isKo
    ? "프로바이더를 바꾸려면 새 대화를 시작하세요."
    : "Start a new session to switch providers.";
  if (!handoff) {
    return {
      lockedReason: isKo
        ? `${name}은(는) 이 대화에서 쓸 수 없어요. ${switchHint ?? newSession}`
        : `${name} can't be used in this session. ${switchHint ?? newSession}`,
    };
  }
  if (!handoff.blocked) {
    return {
      lockedReason: handoff.inThread
        ? isKo
          ? `${name}로 컨텍스트 인계`
          : `Hand off context to ${name}`
        : isKo
          ? `새 ${name} 대화에서 이어하기`
          : `Continue in a new ${name} session`,
      handoff: "ready",
    };
  }
  const reason = isKo ? handoff.blocked : lowerFirst(handoff.blocked);
  return {
    lockedReason: handoff.lasting
      ? isKo
        ? `${name} 프로바이더로 넘길 수 없어요: ${reason}. ${newSession}`
        : `Can't hand off to ${name}: ${reason}. ${newSession}`
      : handoff.inThread
        ? isKo
          ? `${name}로 컨텍스트 인계. 지금은 사용할 수 없어요: ${reason}.`
          : `Hand off context to ${name}. Not available now: ${reason}.`
        : isKo
          ? `새 ${name} 대화에서 이어하기. 지금은 사용할 수 없어요: ${reason}.`
          : `Continue in a new ${name} session. Not available now: ${reason}.`,
    handoff: "blocked",
  };
}

/**
 * The rail's tabs: Favourites first (when offered), then one per provider. In a session
 * (`lockedProvider`) the other providers are locked; with `handoff` they offer to continue the
 * session in a new one on that provider instead. `switchHint` says how the provider is changed
 * where "start a new session" isn't it, as for the orchestrator and PMs.
 */
export function providerTabs(
  providers: readonly ProviderInfo[],
  checks: readonly SetupCheck[] | undefined,
  lockedProvider: string | undefined,
  opts: {
    favorites?: boolean;
    handoff?: HandoffState;
    switchHint?: string;
    blocked?: (provider: ProviderInfo) => string | null;
  } = {},
): PickerTab[] {
  const tabs: PickerTab[] = providers.map((provider) => {
    const blocked = opts.blocked?.(provider);
    return {
      kind: "provider" as const,
      id: provider.id,
      provider,
      availability: providerAvailability(provider.id, checks),
      ...(blocked
        ? { lockedReason: blocked }
        : lockedTab(provider, lockedProvider, opts.handoff, opts.switchHint)),
    };
  });
  return opts.favorites
    ? [{ kind: "favorites", id: FAVORITES_TAB, lockedReason: null }, ...tabs]
    : tabs;
}

/** Provider tabs that can be opened. */
export function openProviderTabs(tabs: readonly PickerTab[]): ProviderTab[] {
  return tabs.filter((t): t is ProviderTab => t.kind === "provider" && !t.lockedReason);
}

/** The next tab that can be opened (Favourites included), wrapping around. */
export function adjacentTab(
  tabs: readonly PickerTab[],
  currentId: string,
  direction: 1 | -1,
): PickerTab | undefined {
  const open = tabs.filter((t) => !t.lockedReason);
  if (open.length === 0) return undefined;
  const index = open.findIndex((t) => t.id === currentId);
  if (index < 0) return direction === 1 ? open[0] : open.at(-1);
  return open[(index + direction + open.length) % open.length];
}

/** A row in the model list. */
export interface ModelRow {
  key: string;
  provider: ProviderInfo;
  model: ModelInfo;
}

export function rowKey(providerId: string, modelId: string): string {
  return `${providerId}::${modelId}`;
}

function rows(provider: ProviderInfo): ModelRow[] {
  return provider.models.map((model) => ({ key: rowKey(provider.id, model.id), provider, model }));
}

/**
 * Starred models as rows, in the order they were starred. Favourites of providers that can't be
 * used here, or whose model the provider no longer lists, are left out (but stay saved).
 */
export function favoriteRows(
  favorites: readonly ModelRef[],
  providers: readonly ProviderInfo[],
): ModelRow[] {
  const seen = new Set<string>();
  const out: ModelRow[] = [];
  for (const ref of favorites) {
    const provider = providers.find((p) => p.id === ref.provider);
    const model = provider?.models.find((m) => m.id === ref.model);
    const key = rowKey(ref.provider, ref.model);
    if (!provider || !model || seen.has(key)) continue;
    seen.add(key);
    out.push({ key, provider, model });
  }
  return out;
}

/** The rows of one tab; `providers` are the ones that can be used here. */
export function tabRows(
  tab: PickerTab | undefined,
  providers: readonly ProviderInfo[],
  favorites: readonly ModelRef[],
): ModelRow[] {
  if (!tab) return [];
  return tab.kind === "favorites" ? favoriteRows(favorites, providers) : rows(tab.provider);
}

/** Add or remove a favourite, keeping the order of the rest. */
export function toggleFavorite(favorites: readonly ModelRef[], ref: ModelRef): ModelRef[] {
  const has = favorites.some((f) => f.provider === ref.provider && f.model === ref.model);
  return has
    ? favorites.filter((f) => f.provider !== ref.provider || f.model !== ref.model)
    : [...favorites, ref];
}

const normalize = (s: string) =>
  s
    .toLowerCase()
    .replace(/[\s_\-.]+/g, " ")
    .trim();

/** Lower is better; null when a search token matches nothing. */
function scoreRow(row: ModelRow, tokens: string[], phrase: string): number | null {
  const lang = isKoLocale() ? "ko" : "en";
  const label = normalize(row.model.label);
  const localizedLabel =
    lang === "ko"
      ? normalize(
          localizeModelLabel(row.model.label, lang, (key, vars) => translate(lang, key, vars)),
        )
      : label;
  const rawDescription = normalize(row.model.description ?? "");
  const localizedDescription =
    row.model.description && lang === "ko"
      ? normalize(localizeModelDescription(row.model.description, lang))
      : rawDescription;
  if (phrase === label || phrase === localizedLabel || phrase === normalize(row.model.id)) {
    return -100;
  }
  const fields = [
    label,
    normalize(row.model.id),
    normalize(row.provider.displayName),
    rawDescription,
    ...(localizedLabel !== label ? [localizedLabel] : []),
    ...(localizedDescription && localizedDescription !== rawDescription
      ? [localizedDescription]
      : []),
  ];
  let score = 0;
  for (const token of tokens) {
    let best: number | null = null;
    fields.forEach((field, i) => {
      const at = field.indexOf(token);
      if (at < 0) return;
      const where = at === 0 ? 0 : field[at - 1] === " " ? 1 : 2;
      const s = i * 10 + where;
      if (best === null || s < best) best = s;
    });
    if (best === null) return null;
    score += best;
  }
  return score;
}

/**
 * Rank models across providers for a search. Equal matches put favourites first, then keep
 * provider and model order.
 */
export function searchRows(
  providers: readonly ProviderInfo[],
  query: string,
  favorites: readonly ModelRef[] = [],
): ModelRow[] {
  const phrase = normalize(query);
  const tokens = phrase.split(" ").filter(Boolean);
  const all = providers.flatMap(rows);
  if (tokens.length === 0) return all;
  const starred = new Set(favorites.map((f) => rowKey(f.provider, f.model)));
  return all
    .map((row, order) => ({
      row,
      order,
      score: scoreRow(row, tokens, phrase),
      star: starred.has(row.key) ? 0 : 1,
    }))
    .filter((r): r is typeof r & { score: number } => r.score !== null)
    .sort((a, b) => a.score - b.score || a.star - b.star || a.order - b.order)
    .map((r) => r.row);
}

/**
 * What the trigger names: the model ("Default (x)" when it follows the default), or
 * "Provider · Model" when the provider lists a single model, such as its fallback "Default".
 */
export function triggerText(provider: ProviderInfo | undefined, resolved: ResolvedModel) {
  const name = modelName(resolved);
  if (!provider) return name ?? (isKoLocale() ? "모델 선택" : "Choose a model");
  if (!name) return provider.displayName;
  return provider.models.length <= 1 && !resolved.missing
    ? `${provider.displayName} · ${name}`
    : name;
}
