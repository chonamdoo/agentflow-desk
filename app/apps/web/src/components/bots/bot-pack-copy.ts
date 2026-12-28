import type { UiLanguage } from "@codeden/contracts";
import { type MessageKey, translate } from "@/lib/i18n";

export const BUILTIN_BOT_PACK_IDS = [
  "research_watch",
  "content_studio",
  "inbox_triage",
  "ops_incident",
  "data_analyst",
  "coding_coordinator",
  "codebase_gardener",
  "tinkerbot",
  "eggbot",
] as const;

export type BuiltinBotPackId = (typeof BUILTIN_BOT_PACK_IDS)[number];

export interface LocalizedPackCopy {
  readonly packId: BuiltinBotPackId | null;
  readonly title: string;
  readonly summary: string;
  readonly starters: readonly string[];
}

export interface PackCopyLookupInput {
  readonly packId?: string | null;
  readonly originTemplateId?: string | null;
  readonly title?: string | null;
  readonly name?: string | null;
  readonly role?: string | null;
  readonly summary?: string | null;
  readonly allowTitleAliasFallback?: boolean;
}

interface PackMessageKeys {
  readonly title: MessageKey;
  readonly summary: MessageKey;
  readonly starter1: MessageKey;
  readonly starter2: MessageKey;
}

const PACK_KEYS = new Map<BuiltinBotPackId, PackMessageKeys>([
  [
    "research_watch",
    {
      title: "bots.pack.research_watch.title",
      summary: "bots.pack.research_watch.summary",
      starter1: "bots.pack.research_watch.starter1",
      starter2: "bots.pack.research_watch.starter2",
    },
  ],
  [
    "content_studio",
    {
      title: "bots.pack.content_studio.title",
      summary: "bots.pack.content_studio.summary",
      starter1: "bots.pack.content_studio.starter1",
      starter2: "bots.pack.content_studio.starter2",
    },
  ],
  [
    "inbox_triage",
    {
      title: "bots.pack.inbox_triage.title",
      summary: "bots.pack.inbox_triage.summary",
      starter1: "bots.pack.inbox_triage.starter1",
      starter2: "bots.pack.inbox_triage.starter2",
    },
  ],
  [
    "ops_incident",
    {
      title: "bots.pack.ops_incident.title",
      summary: "bots.pack.ops_incident.summary",
      starter1: "bots.pack.ops_incident.starter1",
      starter2: "bots.pack.ops_incident.starter2",
    },
  ],
  [
    "data_analyst",
    {
      title: "bots.pack.data_analyst.title",
      summary: "bots.pack.data_analyst.summary",
      starter1: "bots.pack.data_analyst.starter1",
      starter2: "bots.pack.data_analyst.starter2",
    },
  ],
  [
    "coding_coordinator",
    {
      title: "bots.pack.coding_coordinator.title",
      summary: "bots.pack.coding_coordinator.summary",
      starter1: "bots.pack.coding_coordinator.starter1",
      starter2: "bots.pack.coding_coordinator.starter2",
    },
  ],
  [
    "codebase_gardener",
    {
      title: "bots.pack.codebase_gardener.title",
      summary: "bots.pack.codebase_gardener.summary",
      starter1: "bots.pack.codebase_gardener.starter1",
      starter2: "bots.pack.codebase_gardener.starter2",
    },
  ],
  [
    "tinkerbot",
    {
      title: "bots.pack.tinkerbot.title",
      summary: "bots.pack.tinkerbot.summary",
      starter1: "bots.pack.tinkerbot.starter1",
      starter2: "bots.pack.tinkerbot.starter2",
    },
  ],
  [
    "eggbot",
    {
      title: "bots.pack.eggbot.title",
      summary: "bots.pack.eggbot.summary",
      starter1: "bots.pack.eggbot.starter1",
      starter2: "bots.pack.eggbot.starter2",
    },
  ],
]);

const BUILTIN_ID_SET: ReadonlySet<string> = new Set(BUILTIN_BOT_PACK_IDS);

const PACK_CANONICAL_ROLE = new Map<BuiltinBotPackId, string>([
  ["research_watch", "research_watch"],
  ["content_studio", "content"],
  ["inbox_triage", "inbox_calendar_draft"],
  ["ops_incident", "ops_incident"],
  ["data_analyst", "data_analysis"],
  ["coding_coordinator", "coding"],
  ["codebase_gardener", "codebase_gardener"],
  ["tinkerbot", "tool_builder"],
  ["eggbot", "ops_doctor"],
]);

const FALLBACK_ALIASES = new Map<string, BuiltinBotPackId>([
  ["research & watch bot", "research_watch"],
  ["자료 조사·모니터링 봇", "research_watch"],
  ["content studio bot", "content_studio"],
  ["콘텐츠 스튜디오 봇", "content_studio"],
  ["inbox & calendar read-and-draft bot", "inbox_triage"],
  ["받은편지함·일정 초안 봇", "inbox_triage"],
  ["받은함·일정 초안 봇", "inbox_triage"],
  ["ops & incident triage bot", "ops_incident"],
  ["운영·장애 분류 봇", "ops_incident"],
  ["data analyst bot", "data_analyst"],
  ["데이터 분석 봇", "data_analyst"],
  ["coding coordinator bot", "coding_coordinator"],
  ["코딩", "coding_coordinator"],
  ["코딩 봇", "coding_coordinator"],
  ["코딩 조정 봇", "coding_coordinator"],
  ["codebase gardener", "codebase_gardener"],
  ["codebase gardener bot", "codebase_gardener"],
  ["codebase-gardener", "codebase_gardener"],
  ["코드 정원사", "codebase_gardener"],
  ["코드 정원사 봇", "codebase_gardener"],
  ["프로젝트 개선", "codebase_gardener"],
  ["프로젝트 개선 봇", "codebase_gardener"],
  ["project improvement", "codebase_gardener"],
  ["project improvement bot", "codebase_gardener"],
  ["tinkerbot (inert tool spec builder)", "tinkerbot"],
  ["tinkerbot (http 도구 명세 작성)", "tinkerbot"],
  ["dr. eggbot (0-llm routine doctor)", "eggbot"],
  ["dr. eggbot (0-llm 루틴 진단)", "eggbot"],
  ["dr. eggbot (자동 점검 봇)", "eggbot"],
]);

function normalizeIdCandidate(raw: string | null | undefined): BuiltinBotPackId | null {
  if (!raw) return null;
  const normalized = raw.trim().toLowerCase().replace(/-/g, "_");
  if (!normalized) return null;
  return BUILTIN_ID_SET.has(normalized) ? (normalized as BuiltinBotPackId) : null;
}

function matchAlias(raw: string | null | undefined): BuiltinBotPackId | null {
  if (!raw) return null;
  const normalized = raw.trim().toLowerCase();
  if (!normalized) return null;
  const direct = normalizeIdCandidate(normalized);
  if (direct) return direct;
  return FALLBACK_ALIASES.get(normalized) ?? null;
}

export function resolveBuiltinPackId(input: PackCopyLookupInput): BuiltinBotPackId | null {
  if (typeof input.packId === "string" && input.packId.trim().length > 0) {
    return normalizeIdCandidate(input.packId);
  }
  const fromOrigin = normalizeIdCandidate(input.originTemplateId);
  if (fromOrigin) return fromOrigin;
  if (input.allowTitleAliasFallback === true) {
    return matchAlias(input.title) ?? matchAlias(input.name);
  }
  const aliasMatch = matchAlias(input.title) ?? matchAlias(input.name);
  if (aliasMatch && typeof input.role === "string" && input.role.trim().length > 0) {
    const normalizedRole = input.role.trim().toLowerCase().replace(/-/g, "_");
    if (normalizedRole === PACK_CANONICAL_ROLE.get(aliasMatch)) {
      return aliasMatch;
    }
  }
  return null;
}

const SEARCH_ALIASES = new Map<BuiltinBotPackId, readonly string[]>([
  [
    "codebase_gardener",
    [
      "프로젝트 개선",
      "프로젝트 개선 봇",
      "project improvement",
      "project improvement bot",
      "코드 정원사",
      "코드 정원사 봇",
      "정원사",
      "codebase gardener",
      "codebase-gardener",
      "codebase_gardener",
    ],
  ],
]);

export function matchesPackSearchAlias(packId: string, query: string): boolean {
  const normalizedQuery = query.trim().toLowerCase();
  if (!normalizedQuery) return false;
  const canonical = normalizeIdCandidate(packId);
  if (!canonical) return false;
  const aliases = SEARCH_ALIASES.get(canonical);
  if (!aliases) return false;
  return aliases.some((alias) => alias.toLowerCase().includes(normalizedQuery));
}

const LEGACY_CODEBASE_GARDENER_NAMES: ReadonlySet<string> = new Set([
  "코드 정원사",
  "codebase gardener",
  "codebase_gardener",
  "codebase-gardener",
]);

export function resolveBotDisplayName(
  bot: { readonly name: string; readonly originTemplateId?: string | null },
  lang: UiLanguage,
): string {
  const origin = normalizeIdCandidate(bot.originTemplateId);
  if (
    origin === "codebase_gardener" &&
    LEGACY_CODEBASE_GARDENER_NAMES.has(bot.name.trim().toLowerCase())
  ) {
    return translate(lang, "bots.pack.codebase_gardener.title");
  }
  return bot.name;
}

export function resolveLocalizedPackCopy(
  input: PackCopyLookupInput,
  lang: UiLanguage,
): LocalizedPackCopy {
  const packId = resolveBuiltinPackId(input);
  const keys = packId ? PACK_KEYS.get(packId) : undefined;
  if (packId && keys) {
    return {
      packId,
      title: translate(lang, keys.title),
      summary: translate(lang, keys.summary),
      starters: [translate(lang, keys.starter1), translate(lang, keys.starter2)],
    };
  }
  return {
    packId: null,
    title: input.title ?? input.name ?? "",
    summary: input.summary ?? "",
    starters: [],
  };
}
