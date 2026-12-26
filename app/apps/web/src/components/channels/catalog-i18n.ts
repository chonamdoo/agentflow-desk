import type { UiLanguage } from "@codeden/contracts";

export interface CatalogCopy {
  readonly slackChannelTitle: string;
  readonly channelManagementHint: string;
  readonly openChannelManagement: string;
  readonly tabLabel: string;
  readonly ingressLoadError: string;
  readonly webhookTitle: string;
  readonly webhookSubtitle: string;
  readonly webhookConfigured: string;
  readonly webhookUnconfigured: string;
  readonly webhookEndpointLabel: string;
  readonly webhookSignatureLabel: string;
  readonly webhookLimitsLabel: string;
  readonly webhookProvidersLabel: string;
  readonly webhookAllowedActionsLabel: string;
  readonly copyLabel: string;
  readonly copiedLabel: string;
  readonly emailTitle: string;
  readonly emailSubtitle: string;
  readonly emailReadOnlyBadge: string;
  readonly emailTaintLabel: string;
  readonly emailAuthorityLabel: string;
  readonly emailApprovalPolicyLabel: string;
  readonly emailApprovalForbidden: string;
  readonly emailOutboundPolicyLabel: string;
  readonly emailOutboundDisabled: string;
  readonly emailRejectedCommandsLabel: string;
  readonly emailTestToggleOpen: string;
  readonly emailTestToggleClose: string;
  readonly emailFromLabel: string;
  readonly emailToLabel: string;
  readonly emailSubjectLabel: string;
  readonly emailBodyLabel: string;
  readonly emailPreviewButton: string;
  readonly emailPreviewOk: string;
  readonly mcpTitle: string;
  readonly mcpSubtitle: string;
  readonly mcpConfiguredHeading: string;
  readonly mcpEmptyTitle: string;
  readonly mcpEmptyBody: string;
  readonly mcpTestButton: string;
  readonly mcpTestingButton: string;
  readonly mcpTestOk: string;
  readonly mcpTestFail: string;
  readonly mcpPresetsHeading: string;
  readonly mcpPresetsSubtitle: string;
  readonly mcpPresetAddButton: string;
  readonly mcpFormTitle: string;
  readonly mcpFormNameLabel: string;
  readonly mcpFormProviderLabel: string;
  readonly mcpFormUrlLabel: string;
  readonly mcpFormCommandLabel: string;
  readonly mcpFormArgsLabel: string;
  readonly mcpFormSaveButton: string;
  readonly mcpFormCancelButton: string;
  readonly mcpFormSavedMessage: string;
  readonly mcpFormInvalidUrl: string;
  readonly mcpFormInvalidName: string;
  readonly mcpFormInvalidCommand: string;
  readonly mcpFormNoSseProvider: string;
  readonly presetHttpsTitle: string;
  readonly presetHttpsDesc: string;
  readonly presetSseTitle: string;
  readonly presetSseDesc: string;
  readonly presetStdioTitle: string;
  readonly presetStdioDesc: string;
  readonly presetDocsTitle: string;
  readonly presetDocsDesc: string;
}

const KO_CATALOG_COPY: CatalogCopy = {
  slackChannelTitle: "Slack 채널",
  channelManagementHint: "연결·채널에서 연결 상태와 설정을 확인하세요.",
  openChannelManagement: "연결 관리 열기",
  tabLabel: "커넥터·MCP",
  ingressLoadError: "수신 채널 상태를 불러오지 못했습니다.",
  webhookTitle: "서명된 Webhook 수신",
  webhookSubtitle:
    "외부 이벤트를 HMAC-SHA256 서명과 재전송 창으로 검증한 뒤 신뢰되지 않은 데이터로만 받습니다.",
  webhookConfigured: "활성",
  webhookUnconfigured: "미설정",
  webhookEndpointLabel: "수신 엔드포인트",
  webhookSignatureLabel: "서명 검증",
  webhookLimitsLabel: "크기·재전송 제한",
  webhookProvidersLabel: "지원 프로바이더",
  webhookAllowedActionsLabel: "허용 동작",
  copyLabel: "복사",
  copiedLabel: "복사됨",
  emailTitle: "수신 이메일 트리거 (읽기 전용)",
  emailSubtitle:
    "이메일은 발신자 암호 서명이 없으므로 읽기·초안 범위로만 동작하며 승인이나 외부 전송 권한을 주지 않습니다.",
  emailReadOnlyBadge: "읽기 전용",
  emailTaintLabel: "taint 상태",
  emailAuthorityLabel: "권한 상한",
  emailApprovalPolicyLabel: "승인 채널 여부",
  emailApprovalForbidden: "차단됨 (승인, 티켓, 재개, 서명 명령 거부)",
  emailOutboundPolicyLabel: "외부 전송 권한",
  emailOutboundDisabled: "없음 (발신 불가)",
  emailRejectedCommandsLabel: "거부되는 명령 유형",
  emailTestToggleOpen: "안전 규칙 시뮬레이션 열기",
  emailTestToggleClose: "안전 규칙 시뮬레이션 닫기",
  emailFromLabel: "보낸 사람",
  emailToLabel: "받는 주소",
  emailSubjectLabel: "제목",
  emailBodyLabel: "본문",
  emailPreviewButton: "안전 규칙 검증 실행",
  emailPreviewOk: "읽기 전용 트리거로 정규화됨",
  mcpTitle: "직접 구성한 앱·MCP 커넥터 카탈로그",
  mcpSubtitle:
    "직접 등록한 MCP 서버를 조회하고, 기존 MCP 권한과 보안 검사를 거쳐 새 HTTPS, SSE, stdio 슬롯을 추가합니다.",
  mcpConfiguredHeading: "등록된 MCP 서버",
  mcpEmptyTitle: "등록된 MCP 서버가 없습니다",
  mcpEmptyBody:
    "아래 빠른 추가 슬롯에서 직접 운영하는 HTTPS 또는 로컬 stdio MCP 서버를 연결하세요.",
  mcpTestButton: "연결 확인",
  mcpTestingButton: "확인 중…",
  mcpTestOk: "연결됨",
  mcpTestFail: "연결 실패",
  mcpPresetsHeading: "MCP 슬롯 빠른 추가",
  mcpPresetsSubtitle: "기존 프로바이더 MCP 설정 파일에 HTTPS, SSE, stdio 서버를 저장합니다.",
  mcpPresetAddButton: "슬롯 구성",
  mcpFormTitle: "MCP 서버 등록",
  mcpFormNameLabel: "서버 이름",
  mcpFormProviderLabel: "대상 프로바이더",
  mcpFormUrlLabel: "HTTPS 엔드포인트 URL",
  mcpFormCommandLabel: "실행 명령",
  mcpFormArgsLabel: "인자 (공백 구분)",
  mcpFormSaveButton: "MCP 서버 저장",
  mcpFormCancelButton: "취소",
  mcpFormSavedMessage: "MCP 서버를 저장했습니다.",
  mcpFormInvalidUrl: "https://로 시작하는 올바른 URL을 입력하세요.",
  mcpFormInvalidName: "서버 이름은 영문, 숫자, ., _, -만 사용할 수 있습니다.",
  mcpFormInvalidCommand: "실행할 명령을 입력하세요.",
  mcpFormNoSseProvider: "SSE 전송을 지원하는 프로바이더가 없습니다.",
  presetHttpsTitle: "원격 HTTPS MCP 서버",
  presetHttpsDesc: "직접 운영하는 Streamable HTTP MCP 엔드포인트를 연결합니다.",
  presetSseTitle: "원격 SSE MCP 서버",
  presetSseDesc:
    "직접 운영하는 Server-Sent Events 기반 HTTPS MCP 서버를 SSE 지원 프로바이더에 연결합니다.",
  presetStdioTitle: "로컬 stdio MCP 서버",
  presetStdioDesc: "호스트에 설치된 로컬 CLI MCP 도구를 표준 입출력으로 연결합니다.",
  presetDocsTitle: "문서·지식 HTTPS MCP 서버",
  presetDocsDesc:
    "사내 문서나 지식 검색용 HTTPS MCP 엔드포인트를 프로바이더 MCP 설정에 추가합니다.",
};

const EN_CATALOG_COPY: CatalogCopy = {
  slackChannelTitle: "Slack channel",
  channelManagementHint: "Check connection status and settings in Channels.",
  openChannelManagement: "Manage channels",
  tabLabel: "Connectors & MCP",
  ingressLoadError: "Failed to load channel ingress status.",
  webhookTitle: "Signed Webhook Ingress",
  webhookSubtitle:
    "Verifies external events with HMAC-SHA256 signatures and replay windows as untrusted input.",
  webhookConfigured: "Active",
  webhookUnconfigured: "Unconfigured",
  webhookEndpointLabel: "Ingress Endpoint",
  webhookSignatureLabel: "Signature Verification",
  webhookLimitsLabel: "Size & Replay Limits",
  webhookProvidersLabel: "Supported Providers",
  webhookAllowedActionsLabel: "Allowed Actions",
  copyLabel: "Copy",
  copiedLabel: "Copied",
  emailTitle: "Inbound Email Trigger (Read-Only)",
  emailSubtitle:
    "Email lacks cryptographic sender signatures, stays capped at read_and_draft, and never grants approval or outbound send access.",
  emailReadOnlyBadge: "Read-Only",
  emailTaintLabel: "Taint",
  emailAuthorityLabel: "Authority Ceiling",
  emailApprovalPolicyLabel: "Approval Channel",
  emailApprovalForbidden: "Blocked (rejects approve, ticket, resume, signoff)",
  emailOutboundPolicyLabel: "Outbound Send",
  emailOutboundDisabled: "Disabled (no send capability)",
  emailRejectedCommandsLabel: "Rejected Command Classes",
  emailTestToggleOpen: "Open Guard Simulator",
  emailTestToggleClose: "Hide Guard Simulator",
  emailFromLabel: "From",
  emailToLabel: "To",
  emailSubjectLabel: "Subject",
  emailBodyLabel: "Body",
  emailPreviewButton: "Run Guard Check",
  emailPreviewOk: "Normalized as read-only trigger",
  mcpTitle: "Owner-Configured App & MCP Connector Catalog",
  mcpSubtitle:
    "Lists configured MCP servers and adds owner-managed HTTPS, SSE, or stdio MCP slots through existing MCP capability and egress gates.",
  mcpConfiguredHeading: "Configured MCP Servers",
  mcpEmptyTitle: "No MCP servers configured",
  mcpEmptyBody:
    "Use a quick-add slot below to register an owner-operated HTTPS or stdio MCP server.",
  mcpTestButton: "Test",
  mcpTestingButton: "Testing…",
  mcpTestOk: "Reachable",
  mcpTestFail: "Failed",
  mcpPresetsHeading: "Quick-Add Owner MCP Slots",
  mcpPresetsSubtitle:
    "Saves owner-managed HTTPS, SSE, or stdio entries into the provider MCP config file.",
  mcpPresetAddButton: "Configure Slot",
  mcpFormTitle: "Register MCP Server",
  mcpFormNameLabel: "Server Name",
  mcpFormProviderLabel: "Target Provider",
  mcpFormUrlLabel: "HTTPS Endpoint URL",
  mcpFormCommandLabel: "Command",
  mcpFormArgsLabel: "Arguments (space-separated)",
  mcpFormSaveButton: "Save MCP Server",
  mcpFormCancelButton: "Cancel",
  mcpFormSavedMessage: "Saved MCP server configuration.",
  mcpFormInvalidUrl: "Enter a valid https:// endpoint URL.",
  mcpFormInvalidName: "Server name may only contain letters, digits, ., _, and -.",
  mcpFormInvalidCommand: "Enter a command to launch the stdio MCP server.",
  mcpFormNoSseProvider: "No registered provider supports SSE transport.",
  presetHttpsTitle: "Remote HTTPS MCP Server",
  presetHttpsDesc: "Connect an owner-operated Streamable HTTP MCP endpoint.",
  presetSseTitle: "Remote SSE MCP Server",
  presetSseDesc:
    "Connect an owner-operated Server-Sent Events HTTPS MCP endpoint to an SSE-capable provider.",
  presetStdioTitle: "Local stdio MCP Server",
  presetStdioDesc: "Attach a local CLI MCP tool installed on this host over stdio.",
  presetDocsTitle: "Docs & Knowledge HTTPS MCP Server",
  presetDocsDesc:
    "Register an owner-operated HTTPS MCP endpoint for document lookup in provider MCP settings.",
};

export function getCatalogCopy(lang: UiLanguage): CatalogCopy {
  return lang === "ko" ? KO_CATALOG_COPY : EN_CATALOG_COPY;
}
