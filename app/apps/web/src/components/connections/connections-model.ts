import type { ExternalConnectorKind, ExternalConnectorState } from "@/components/channels/channels-api";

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
  readonly providerLabel: string;
  readonly summary: string;
  readonly status: ExternalBotStatus;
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

export function externalBotStatusMeta(status: ExternalBotStatus): {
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
      guidance: "허락한 방 목록은 그대로 지켜요. 다시 로그인하면 바로 이어서 참여해요.",
    };
  }
  return {
    label: "연결 끊김",
    shortLabel: "연결 끊김",
    tone: "muted",
    guidance: "필요할 때 다시 연결할 수 있어요.",
  };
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
    transportLabel: "롱폴링",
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
    transportLabel: "Socket Mode",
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
    transportLabel: "Gateway WSS",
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
    shortSummary: "초안 작성 · 승인 후 게시",
    detailScope: "초안 작성 · 승인 후 게시",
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
    shortSummary: "초안 작성 · 승인 후 게시",
    detailScope: "초안 작성 · 승인 후 게시",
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
    shortSummary: "초안 작성 · 승인 후 게시",
    detailScope: "초안 작성 · 승인 후 게시",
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
    transportLabel: "HMAC-SHA256",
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
