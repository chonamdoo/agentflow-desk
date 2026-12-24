import type { UiLanguage } from "@codeden/contracts";
import type { HarnessId } from "@codeden/contracts/bots";
import type { BotRouteStepSlot } from "@/lib/api";

export type RouteRolePresetId = "single_turn" | "draft_polish" | "draft_polish_media";

export interface RouteRolePreset {
  readonly id: RouteRolePresetId;
  readonly testId: string;
  readonly steps: readonly {
    readonly stepKey: string;
    readonly slot: BotRouteStepSlot;
  }[];
}

export const ROUTE_ROLE_PRESETS: readonly RouteRolePreset[] = [
  {
    id: "single_turn",
    testId: "route-preset-single-turn",
    steps: [{ stepKey: "turn", slot: "bot_turn" }],
  },
  {
    id: "draft_polish",
    testId: "route-preset-draft-polish",
    steps: [
      { stepKey: "draft", slot: "bot_draft" },
      { stepKey: "polish", slot: "bot_polish" },
    ],
  },
  {
    id: "draft_polish_media",
    testId: "route-preset-draft-polish-media",
    steps: [
      { stepKey: "draft", slot: "bot_draft" },
      { stepKey: "polish", slot: "bot_polish" },
      { stepKey: "media", slot: "bot_media" },
    ],
  },
];

interface BotRoutingCopyCatalog {
  readonly slotLabels: Readonly<Record<BotRouteStepSlot, string>>;
  readonly presetLabels: Readonly<Record<RouteRolePresetId, string>>;
  readonly presetsHeading: string;
  readonly saveBotCopyButton: string;
  readonly sharedBindingWarning: (bindingId: string) => string;
  readonly botCopySavedNotice: (bindingId: string) => string;
}

const ROUTING_COPY: Readonly<Record<UiLanguage, BotRoutingCopyCatalog>> = {
  ko: {
    slotLabels: {
      bot_turn: "기본 실행 (bot_turn)",
      bot_draft: "초안 작성 (bot_draft)",
      bot_polish: "검토·다듬기 (bot_polish)",
      bot_media: "미디어 생성 (bot_media)",
    },
    presetLabels: {
      single_turn: "단일 모델 (bot_turn)",
      draft_polish: "작성 + 검토 2단계 (bot_draft → bot_polish)",
      draft_polish_media: "작성 + 검토 + 미디어 3단계 (bot_draft → bot_polish → bot_media)",
    },
    presetsHeading: "빠른 역할 프리셋",
    saveBotCopyButton: "이 봇 전용 복사본 만들기",
    sharedBindingWarning: (bindingId) =>
      `기존 바인딩(${bindingId})을 같은 ID로 저장하면 이 바인딩을 쓰는 모든 봇에 바로 반영되고, 대기 중인 승인 요청이 무효가 됩니다. 이 봇만 바꾸려면 전용 복사본으로 저장하세요.`,
    botCopySavedNotice: (bindingId) =>
      `이 봇 전용 바인딩(${bindingId})을 저장했습니다. 이 봇에 쓰려면 목록에서 '이 바인딩으로 답하기'를 누르세요.`,
  },
  en: {
    slotLabels: {
      bot_turn: "Default turn (bot_turn)",
      bot_draft: "Drafting (bot_draft)",
      bot_polish: "Review & polish (bot_polish)",
      bot_media: "Media generation (bot_media)",
    },
    presetLabels: {
      single_turn: "Single model (bot_turn)",
      draft_polish: "Draft + polish 2-step (bot_draft → bot_polish)",
      draft_polish_media: "Draft + polish + media 3-step (bot_draft → bot_polish → bot_media)",
    },
    presetsHeading: "Quick role presets",
    saveBotCopyButton: "Save as bot-only copy",
    sharedBindingWarning: (bindingId) =>
      `Saving existing binding (${bindingId}) in place updates every bot using it and resets their pending approvals. Save a bot-only copy to change only this bot.`,
    botCopySavedNotice: (bindingId) =>
      `Saved bot-only binding (${bindingId}). To use it for this bot, press "Answer with this binding" in the list.`,
  },
};

export function getBotRoutingCopy(lang: UiLanguage): BotRoutingCopyCatalog {
  return ROUTING_COPY[lang] ?? ROUTING_COPY.en;
}

function sanitizeSegment(raw: string, maxLen: number, fromEnd: boolean): string {
  const normalized = raw
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  if (!normalized) return "bot";
  if (normalized.length <= maxLen) return normalized;
  const sliced = fromEnd ? normalized.slice(-maxLen) : normalized.slice(0, maxLen);
  return sliced.replace(/^-+|-+$/g, "") || "bot";
}

export function buildBotScopedBindingId(
  botId: string,
  harness: HarnessId,
  model: string,
  existingBindingIds: ReadonlySet<string>,
): string {
  const botSuffix = sanitizeSegment(botId, 16, true);
  const harnessSlug = sanitizeSegment(harness, 24, false);
  const modelTag = model
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "")
    .slice(0, 6);
  const shortTag = modelTag || "copy";
  const base = `${botSuffix}-${harnessSlug}-${shortTag}`.slice(0, 120);
  if (!existingBindingIds.has(base)) {
    return base;
  }
  for (let suffix = 2; suffix < 10_000; suffix += 1) {
    const candidate = `${base}-${suffix}`.slice(0, 128);
    if (!existingBindingIds.has(candidate)) {
      return candidate;
    }
  }
  return `${base}-${existingBindingIds.size + 1}`.slice(0, 128);
}
