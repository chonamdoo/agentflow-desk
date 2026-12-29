import type {
  ChannelCapabilities,
  ConnectionCapabilityChannelId,
  ConnectionsCapabilitiesResponse,
  ExternalPairedBot,
} from "@codeden/contracts";
import type { ExternalConnectorKind, ExternalConnectorState } from "@/components/channels/channels-api";
import { ConnectionsApiError } from "./connections-api";

export type ConnectionsTab = "mcp" | "channels" | "external-bots";

export type ExternalBotStatus =
  | "connected"
  | "limit_reached"
  | "subscription_paused"
  | "auth_expired"
  | "disconnected";

export interface ExternalBotRoom {
  readonly roomId: string;
  readonly name: string;
  readonly kind: "direct" | "group";
  readonly active: boolean;
}

export interface ExternalBotEntry {
  readonly botId: string;
  readonly displayName: string;
  readonly providerId?: string;
  readonly providerLabel: string;
  readonly endpointUrl?: string | null;
  readonly summary: string;
  readonly status: ExternalBotStatus;
  readonly retryAfterMs?: number | null;
  readonly lastActiveLabel: string | null;
  readonly rooms: readonly ExternalBotRoom[];
}

export interface ExternalBotCatalogItem {
  readonly id: string;
  readonly displayName: string;
  readonly providerLabel: string;
  readonly summary: string;
  readonly readiness: "bridge_ready" | "coming_soon";
  readonly statusLabel: string;
}

export const EXTERNAL_BOT_CATALOG: readonly ExternalBotCatalogItem[] = [
  {
    id: "muse",
    displayName: "뮤즈봇 (muse.ai)",
    providerLabel: "뮤즈 스튜디오",
    summary: "글쓰기와 자료 정리를 돕는 외부 봇이에요. 연결 준비가 끝나는 대로 바로 열 수 있어요.",
    readiness: "bridge_ready",
    statusLabel: "연결 준비 중",
  },
  {
    id: "pickle",
    displayName: "피클 (Pickle)",
    providerLabel: "피클",
    summary: "대화 참여용 외부 봇이에요. 지금은 연결 기능을 준비하고 있어요.",
    readiness: "coming_soon",
    statusLabel: "준비 중",
  },
];

export const EXTERNAL_BOT_SECURITY_TITLE = "읽기 전용 · 도구 실행 꺼짐";
export const EXTERNAL_BOT_SECURITY_BODY =
  "외부 봇은 허락한 대화에만 참여해요. 파일 수정이나 도구 실행 권한은 열지 않아요.";
export const EXTERNAL_BOT_ROOM_BEHAVIOR_COPY =
  "1:1 대화에서는 바로 알려 드리고, 그룹방에서는 이 봇만 건너뛰고 다른 봇이 계속 답해요.";

function externalBotProviderLabel(providerId: string): string {
  if (providerId === "muse_ai" || providerId === "muse") return "뮤즈 스튜디오";
  if (providerId === "pickle") return "피클";
  if (providerId === "external_paired") return "외부 연결";
  return providerId;
}

export function buildExternalBotCatalog(
  capabilities: ConnectionsCapabilitiesResponse | null | undefined,
): readonly ExternalBotCatalogItem[] {
  const entries = capabilities?.externalBots.catalog;
  if (!entries || entries.length === 0) return EXTERNAL_BOT_CATALOG;
  return entries.map((entry) => {
    const normalizedId = entry.id === "muse_ai" ? "muse" : entry.id;
    const base = EXTERNAL_BOT_CATALOG.find((item) => item.id === normalizedId);
    const statusLabel =
      entry.status === "available"
        ? "연결 가능"
        : normalizedId === "muse"
          ? "연결 준비 중"
          : "준비 중";
    if (base) {
      return {
        ...base,
        readiness: entry.status === "available" ? "bridge_ready" : base.readiness,
        statusLabel,
      };
    }
    return {
      id: entry.id,
      displayName: entry.id,
      providerLabel: externalBotProviderLabel(entry.id),
      summary: "외부 봇 연결을 준비하고 있어요.",
      readiness: entry.status === "available" ? "bridge_ready" : "coming_soon",
      statusLabel,
    };
  });
}

export function mapExternalPairedBotToEntry(
  bot: ExternalPairedBot,
  roomNamesById?: ReadonlyMap<string, string>,
): ExternalBotEntry {
  const status: ExternalBotStatus = bot.removed
    ? "disconnected"
    : bot.statusCode === "ready"
      ? "connected"
      : bot.statusCode === "quota_cooldown"
        ? "limit_reached"
        : bot.statusCode === "subscription_suspended"
          ? "subscription_paused"
          : bot.statusCode === "auth_expired"
            ? "auth_expired"
            : "disconnected";
  const seenRoomIds = new Set<string>();
  const rooms: ExternalBotRoom[] = [];
  for (const rawRoomId of bot.allowedRoomIds) {
    const roomId = rawRoomId.trim();
    if (!roomId || seenRoomIds.has(roomId)) continue;
    seenRoomIds.add(roomId);
    const resolvedName = roomNamesById?.get(roomId)?.trim();
    rooms.push({
      roomId,
      name: resolvedName || roomId,
      kind: "group",
      active: !bot.removed,
    });
  }
  return {
    botId: bot.botId,
    displayName: bot.displayName,
    providerId: bot.providerId,
    providerLabel: externalBotProviderLabel(bot.providerId),
    endpointUrl: bot.endpointUrl,
    summary: bot.role,
    status,
    retryAfterMs: bot.retryAfterMs,
    lastActiveLabel: null,
    rooms,
  };
}

function formatRetryAfterMinutes(retryAfterMs: number): number {
  return Math.max(1, Math.ceil(retryAfterMs / 60_000));
}

export function externalBotStatusMeta(
  status: ExternalBotStatus,
  retryAfterMs?: number | null,
): {
  readonly label: string;
  readonly shortLabel: string;
  readonly tone: "neutral" | "muted" | "error" | "amber";
  readonly guidance: string | null;
} {
  if (status === "connected") {
    return {
      label: "연결됨",
      shortLabel: "연결됨",
      tone: "neutral",
      guidance: null,
    };
  }
  if (status === "limit_reached") {
    if (typeof retryAfterMs === "number" && retryAfterMs > 0) {
      const minutes = formatRetryAfterMinutes(retryAfterMs);
      const label = `${minutes}분 뒤 다시 시도`;
      return {
        label,
        shortLabel: label,
        tone: "amber",
        guidance: `사용 한도에 닿아 잠시 멈췄어요. 약 ${minutes}분 뒤 다시 시도할 수 있어요.`,
      };
    }
    return {
      label: "사용 한도에 닿아 잠시 멈췄어요",
      shortLabel: "사용 한도에 닿아 잠시 멈췄어요",
      tone: "amber",
      guidance: "잠시 뒤 자동으로 다시 쓸 수 있어요. 한도 여유가 생기면 대화에 다시 참여해요.",
    };
  }
  if (status === "subscription_paused") {
    return {
      label: "구독 중지",
      shortLabel: "구독 중지",
      tone: "error",
      guidance: "다른 봇으로 임의로 바꾸지 않아요. 구독을 다시 시작하면 대화를 이어가요.",
    };
  }
  if (status === "auth_expired") {
    return {
      label: "다시 로그인 필요",
      shortLabel: "다시 로그인 필요",
      tone: "error",
      guidance:
        "허락한 방 목록은 그대로 지켜요. 다시 연결하려면 연결을 끊은 뒤 새 코드를 발급하거나, 외부 서비스에서 다시 로그인해 주세요.",
    };
  }
  return {
    label: "연결 끊김",
    shortLabel: "연결 끊김",
    tone: "muted",
    guidance: "필요할 때 다시 연결할 수 있어요.",
  };
}

export function formatExternalBotErrorKo(err: unknown): string {
  if (err instanceof ConnectionsApiError) {
    switch (err.code) {
      case "feature_disabled":
        return "외부 봇 연결 기능이 아직 꺼져 있어요.";
      case "local_confirmation_required":
        return "이 기기에서 직접 연 관리자 화면에서만 실행할 수 있어요.";
      case "pairing_code_invalid":
        return "연결 코드가 올바르지 않아요. 다시 확인해 주세요.";
      case "pairing_code_expired":
        return "연결 코드가 만료됐어요. 새 코드를 발급해 주세요.";
      case "pairing_code_consumed":
        return "이미 사용한 연결 코드예요. 새 코드를 발급해 주세요.";
      case "too_many_attempts":
        return "시도 횟수가 너무 많아요. 잠시 뒤 새 코드로 다시 시도해 주세요.";
      case "pkce_invalid":
        return "연결 보안 확인 값이 올바르지 않아요. 다시 시도해 주세요.";
      case "bot_id_taken":
        return "이미 같은 ID로 연결된 외부 봇이 있어요.";
      case "bot_not_found":
        return "연결된 외부 봇을 찾을 수 없어요.";
      case "bot_revoked":
        return "이미 연결이 해제된 외부 봇이에요. 다시 연결하려면 새 코드를 발급해 주세요.";
      case "bot_id_mismatch":
        return "연결 코드에 지정된 봇 ID와 입력한 봇 ID가 달라요.";
      case "cache_full":
        return "대기 중인 연결 요청이 너무 많아요. 잠시 뒤 다시 시도해 주세요.";
      case "secret_leak_detected":
        return "허용되지 않는 주소나 민감한 정보가 들어 있어 요청을 막았어요.";
      case "validation_failed":
        return "입력한 봇 정보를 다시 확인해 주세요. 봇 ID는 영문 소문자로 시작하는 2~32자여야 해요.";
      case "invalid_config":
        return "제공 서비스나 주소 형식이 올바르지 않아요.";
      case "invalid_response":
        return "서버 응답 형식을 확인하지 못했어요. 잠시 뒤 다시 시도해 주세요.";
      default:
        break;
    }
  }
  if (err instanceof Error && err.message) {
    return "요청을 처리하지 못했어요. 잠시 뒤 다시 시도해 주세요.";
  }
  return "요청을 처리하지 못했어요.";
}

export type ChannelCatalogId = ExternalConnectorKind | "signed_webhook";

export interface ChannelDefinition {
  readonly id: ChannelCatalogId;
  readonly title: string;
  readonly shortSummary: string;
  readonly detailScope: string;
  readonly category: "messenger" | "email" | "social" | "webhook";
  readonly sendMode: "approval_send" | "read_only" | "draft_only" | "inbound_only";
  readonly supportsSendTest: boolean;
  readonly supportsSync: boolean;
  readonly transportLabel: string;
  readonly keywords: readonly string[];
}

export interface EffectiveChannelDefinition extends ChannelDefinition {
  readonly canReceive: boolean;
  readonly canDraft: boolean;
  readonly canSendAfterApproval: boolean;
  readonly supportsSmtp: boolean;
  readonly readOnlyMode: boolean;
  readonly supportsAutoIngest: boolean;
  readonly accountSendDenied: boolean;
}

const SEND_SCOPE_BY_CHANNEL: Partial<Record<ChannelCatalogId, string>> = {
  gmail: "https://www.googleapis.com/auth/gmail.send",
  threads: "threads_content_publish",
  x: "tweet.write",
  linkedin: "w_member_social",
};

export function capabilityChannelIdForCatalogId(
  id: ChannelCatalogId,
): ConnectionCapabilityChannelId {
  if (id === "imap_smtp") return "imap";
  if (id === "signed_webhook") return "webhook";
  return id;
}

export function channelCapabilitiesByCatalogId(
  response: ConnectionsCapabilitiesResponse | null | undefined,
): Map<ConnectionCapabilityChannelId, ChannelCapabilities> {
  const map = new Map<ConnectionCapabilityChannelId, ChannelCapabilities>();
  if (!response) return map;
  for (const item of response.channels) {
    map.set(item.id, item);
  }
  return map;
}

export function resolveEffectiveChannelDef(
  def: ChannelDefinition,
  capability: ChannelCapabilities | undefined,
  scopes: readonly string[] | undefined,
  hasServerCapabilities = capability !== undefined,
): EffectiveChannelDefinition {
  if (hasServerCapabilities && !capability) {
    return {
      ...def,
      sendMode: def.id === "signed_webhook" ? "inbound_only" : "read_only",
      shortSummary: "서버 지원 정보 없음 · 읽기 전용",
      detailScope: "서버 지원 정보를 확인하지 못해 전송을 막았어요",
      supportsSendTest: false,
      supportsSync: false,
      canReceive: false,
      canDraft: false,
      canSendAfterApproval: false,
      supportsSmtp: false,
      readOnlyMode: true,
      supportsAutoIngest: false,
      accountSendDenied: false,
    };
  }

  const canReceive = capability ? capability.canReceive : def.id !== "x" && def.id !== "linkedin";
  const canDraft = capability ? capability.canDraft : def.id === "gmail" || def.id === "slack";
  const serverCanSendAfterApproval = capability
    ? capability.canSendAfterApproval && !capability.readOnlyMode
    : def.sendMode === "approval_send";
  const supportsSmtp = capability ? capability.supportsSmtp : false;
  const supportsAutoIngest = capability ? capability.supportsAutoIngest : false;

  const requiredSendScope = SEND_SCOPE_BY_CHANNEL[def.id];
  const isConnectedAccountScopeList = Array.isArray(scopes);
  const accountSendDenied = Boolean(
    serverCanSendAfterApproval &&
      requiredSendScope &&
      isConnectedAccountScopeList &&
      !scopes.includes(requiredSendScope),
  );

  const canSendAfterApproval = serverCanSendAfterApproval && !accountSendDenied;
  const readOnlyMode = capability
    ? capability.readOnlyMode || accountSendDenied
    : def.sendMode === "read_only" || def.sendMode === "inbound_only" || accountSendDenied;

  let sendMode = def.sendMode;
  let shortSummary = def.shortSummary;
  let detailScope = def.detailScope;
  let supportsSendTest = def.supportsSendTest && canSendAfterApproval;

  if (def.id === "gmail") {
    if (accountSendDenied || readOnlyMode) {
      sendMode = "read_only";
      shortSummary = canDraft
        ? "읽기 · 검색 · 초안 전용 (보내기 권한 없음)"
        : "읽기 · 검색 전용 (보내기 권한 없음)";
      detailScope = canDraft
        ? "읽기 · 검색 · 초안 전용 · 답장 발송 권한 없음"
        : "읽기 · 검색 전용 · 답장 발송 권한 없음";
      supportsSendTest = false;
    } else if (canSendAfterApproval) {
      sendMode = "approval_send";
      shortSummary = canDraft
        ? "읽기 · 검색 · 초안 · 승인 후 답장 발송"
        : "읽기 · 검색 · 승인 후 답장 발송";
      detailScope = canDraft
        ? "읽기 · 검색 · 초안 · 승인 후 답장 발송"
        : "읽기 · 검색 · 승인 후 답장 발송";
    }
  } else if (def.id === "imap_smtp") {
    if (!supportsSmtp || readOnlyMode) {
      sendMode = "read_only";
      shortSummary = "읽기·검색 전용 · SMTP 발송 미지원";
      detailScope = "읽기·검색 전용 · SMTP 발송 미지원";
      supportsSendTest = false;
    }
  } else if (def.id === "threads") {
    if (accountSendDenied || readOnlyMode) {
      sendMode = "read_only";
      shortSummary = "읽기 전용 · 게시 권한 없음";
      detailScope = "읽기 전용 · 게시 권한 없음";
      supportsSendTest = false;
    } else if (canSendAfterApproval) {
      sendMode = "approval_send";
      shortSummary = canDraft ? "초안 작성 · 승인 후 게시" : "승인 후 게시";
      detailScope = canDraft ? "초안 작성 · 승인 후 게시" : "승인 후 게시";
    }
  } else if (def.id === "x" || def.id === "linkedin") {
    if (accountSendDenied) {
      sendMode = "read_only";
      shortSummary = canReceive ? "읽기 전용 · 게시 권한 없음" : "게시 권한 없음 · 수신 미지원";
      detailScope = canReceive
        ? "읽기 전용 · 게시 권한 없음"
        : "게시 권한 없음 · 메시지 수신 미지원";
      supportsSendTest = false;
    } else if (!canReceive && canSendAfterApproval) {
      sendMode = "approval_send";
      shortSummary = canDraft
        ? "초안 작성 · 승인 후 게시 (수신 미지원)"
        : "승인 후 게시 (수신 미지원)";
      detailScope = canDraft
        ? "초안 작성 · 승인 후 게시 · 메시지 수신 미지원"
        : "승인 후 게시 · 메시지 수신 미지원";
    } else if (canReceive && canSendAfterApproval) {
      sendMode = "approval_send";
      shortSummary = canDraft ? "초안 작성 · 승인 후 게시" : "승인 후 게시";
      detailScope = canDraft ? "초안 작성 · 승인 후 게시" : "승인 후 게시";
    }
  } else if (def.id === "signed_webhook") {
    sendMode = "inbound_only";
    supportsSendTest = false;
  } else if (capability && !canSendAfterApproval && canReceive) {
    sendMode = canDraft ? "draft_only" : "read_only";
    supportsSendTest = false;
  }

  return {
    ...def,
    sendMode,
    shortSummary,
    detailScope,
    supportsSendTest,
    canReceive,
    canDraft,
    canSendAfterApproval,
    supportsSmtp,
    readOnlyMode,
    supportsAutoIngest,
    accountSendDenied,
  };
}

export const CHANNEL_DEFINITIONS: readonly ChannelDefinition[] = [
  {
    id: "gmail",
    title: "Gmail",
    shortSummary: "읽기 · 검색 · 초안 · 승인 후 답장 발송",
    detailScope: "읽기 · 검색 · 초안 · 승인 후 답장 발송",
    category: "email",
    sendMode: "approval_send",
    supportsSendTest: true,
    supportsSync: true,
    transportLabel: "OAuth",
    keywords: ["gmail", "지메일", "메일", "email", "google"],
  },
  {
    id: "imap_smtp",
    title: "IMAP 읽기 전용",
    shortSummary: "읽기·검색 전용 · SMTP 발송 미지원",
    detailScope: "읽기·검색 전용 · SMTP 발송 미지원",
    category: "email",
    sendMode: "read_only",
    supportsSendTest: false,
    supportsSync: true,
    transportLabel: "앱 비밀번호 · TLS",
    keywords: ["imap", "메일", "email", "naver", "daum", "icloud", "fastmail"],
  },
  {
    id: "telegram",
    title: "Telegram",
    shortSummary: "메시지 받기 · 승인 후 보내기",
    detailScope: "메시지 수신 · 승인 후 답장",
    category: "messenger",
    sendMode: "approval_send",
    supportsSendTest: true,
    supportsSync: false,
    transportLabel: "주기적 수신",
    keywords: ["telegram", "텔레그램", "메신저", "messenger"],
  },
  {
    id: "slack",
    title: "Slack",
    shortSummary: "워크스페이스 메시지 받기 · 승인 후 보내기",
    detailScope: "메시지 수신 · 승인 후 답장",
    category: "messenger",
    sendMode: "approval_send",
    supportsSendTest: true,
    supportsSync: false,
    transportLabel: "실시간 연결",
    keywords: ["slack", "슬랙", "메신저", "messenger"],
  },
  {
    id: "discord",
    title: "Discord",
    shortSummary: "서버·채널 메시지 받기 · 승인 후 보내기",
    detailScope: "메시지 수신 · 승인 후 답장",
    category: "messenger",
    sendMode: "approval_send",
    supportsSendTest: true,
    supportsSync: false,
    transportLabel: "실시간 연결",
    keywords: ["discord", "디스코드", "메신저", "messenger"],
  },
  {
    id: "whatsapp",
    title: "WhatsApp",
    shortSummary: "메시지 받기 · 승인 후 보내기",
    detailScope: "메시지 수신 · 승인 후 답장",
    category: "messenger",
    sendMode: "approval_send",
    supportsSendTest: true,
    supportsSync: false,
    transportLabel: "클라우드 웹훅",
    keywords: ["whatsapp", "왓츠앱", "메신저", "messenger"],
  },
  {
    id: "x",
    title: "X",
    shortSummary: "승인 후 게시 (수신 미지원)",
    detailScope: "승인 후 게시 · 메시지 수신 미지원",
    category: "social",
    sendMode: "approval_send",
    supportsSendTest: false,
    supportsSync: false,
    transportLabel: "OAuth",
    keywords: ["x", "twitter", "트위터", "소셜", "social"],
  },
  {
    id: "linkedin",
    title: "LinkedIn",
    shortSummary: "승인 후 게시 (수신 미지원)",
    detailScope: "승인 후 게시 · 메시지 수신 미지원",
    category: "social",
    sendMode: "approval_send",
    supportsSendTest: false,
    supportsSync: false,
    transportLabel: "OAuth",
    keywords: ["linkedin", "링크드인", "소셜", "social"],
  },
  {
    id: "threads",
    title: "Threads",
    shortSummary: "승인 후 게시",
    detailScope: "승인 후 게시",
    category: "social",
    sendMode: "approval_send",
    supportsSendTest: false,
    supportsSync: false,
    transportLabel: "OAuth",
    keywords: ["threads", "스레드", "meta", "소셜", "social"],
  },
  {
    id: "signed_webhook",
    title: "서명된 웹훅",
    shortSummary: "외부 알림을 서명 검증 후 받아요",
    detailScope: "서명된 요청만 읽기 전용으로 받아요",
    category: "webhook",
    sendMode: "inbound_only",
    supportsSendTest: false,
    supportsSync: false,
    transportLabel: "서명 검증",
    keywords: ["webhook", "웹훅", "서명", "ingress"],
  },
];

export function channelDefinitionById(id: ChannelCatalogId): ChannelDefinition {
  const found = CHANNEL_DEFINITIONS.find((item) => item.id === id);
  if (found) return found;
  return {
    id,
    title: id,
    shortSummary: "",
    detailScope: "",
    category: "webhook",
    sendMode: "inbound_only",
    supportsSendTest: false,
    supportsSync: false,
    transportLabel: "",
    keywords: [],
  };
}

export function channelStatusMeta(
  def: ChannelDefinition,
  state: ExternalConnectorState | "unconnected",
  hasError: boolean,
): {
  readonly label: string;
  readonly needsAction: boolean;
  readonly tone: "neutral" | "muted" | "error" | "amber";
} {
  if (state === "error" || hasError) {
    return { label: "다시 로그인 필요", needsAction: true, tone: "error" };
  }
  if (state === "reconnecting") {
    return { label: "다시 연결 중", needsAction: true, tone: "amber" };
  }
  if (state === "paused") {
    return { label: "일시 멈춤", needsAction: false, tone: "muted" };
  }
  if (state === "connected") {
    if (def.sendMode === "read_only") {
      return { label: "읽기 전용", needsAction: false, tone: "muted" };
    }
    if (def.sendMode === "draft_only") {
      return { label: "초안 전용", needsAction: false, tone: "muted" };
    }
    return { label: "연결됨", needsAction: false, tone: "neutral" };
  }
  return { label: "미연결", needsAction: false, tone: "muted" };
}

export function mcpScopeSummary(targetBotIds: readonly string[]): "all" | "selected" {
  return targetBotIds.length === 0 ? "all" : "selected";
}

export function mcpScopeLabel(targetBotIds: readonly string[]): string {
  return targetBotIds.length === 0
    ? "모든 허용된 봇"
    : `선택한 봇만 (${targetBotIds.length}개)`;
}

export function isConnectionsTab(value: unknown): value is ConnectionsTab {
  return value === "mcp" || value === "channels" || value === "external-bots";
}
