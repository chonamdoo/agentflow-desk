import type {
  MaterialRef,
  MaterialRefErrorCode,
  ProjectMaterialItem,
  ProjectMaterialKind,
  UiLanguage,
} from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";

export interface MaterialDraftRef {
  readonly id: string;
  readonly projectId: string;
  readonly sha256: string;
  readonly kind: ProjectMaterialKind;
  readonly relPath: string;
  readonly title: string;
}

export type MaterialSendErrorKind =
  | MaterialRefErrorCode
  | "offline"
  | "unsupported"
  | "route_unsupported"
  | "request_failed";

export interface BlockedMaterialSend {
  readonly projectId: string;
  readonly reason: MaterialSendErrorKind;
  readonly material: MaterialDraftRef;
  readonly serverMessage?: string;
}

const KNOWN_MATERIAL_ERROR_CODES = new Set<string>([
  "material_permission_denied",
  "project_forbidden",
  "readonly_forbidden",
  "material_unavailable",
  "material_version_mismatch",
  "material_recipient_mismatch",
  "material_request_mismatch",
]);

export function toMaterialDraftRef(item: ProjectMaterialItem): MaterialDraftRef {
  return {
    id: item.materialId,
    projectId: item.projectId,
    sha256: item.sha256,
    kind: item.kind,
    relPath: item.relPath,
    title: item.title,
  };
}

export function toWireMaterialRef(ref: MaterialDraftRef): MaterialRef {
  return {
    id: ref.id,
    projectId: ref.projectId,
    sha256: ref.sha256,
    kind: ref.kind,
  };
}

export function isSameMaterialDraftRef(
  a: MaterialDraftRef | null | undefined,
  b: MaterialDraftRef | null | undefined,
): boolean {
  if (!a && !b) return true;
  if (!a || !b) return false;
  return a.id === b.id && a.projectId === b.projectId && a.sha256 === b.sha256 && a.kind === b.kind;
}

export function classifyMaterialApiError(error: unknown): MaterialSendErrorKind | null {
  if (error instanceof ApiRequestError) {
    const code = error.code.trim().toLowerCase();
    if (KNOWN_MATERIAL_ERROR_CODES.has(code)) {
      return code as MaterialRefErrorCode;
    }
    if (code === "route_unsupported") {
      return "route_unsupported";
    }
    if (error.status === 410) {
      return "material_unavailable";
    }
    if (error.status === 403) {
      return "material_permission_denied";
    }
    if (error.status === 404 || error.status === 501 || code === "capability_unavailable") {
      return "unsupported";
    }
    if (error.status === 0 || code === "offline" || code === "network") {
      return "offline";
    }
    return null;
  }
  if (error && typeof error === "object") {
    const rec = error as { code?: unknown; statusCode?: unknown; status?: unknown };
    const code = typeof rec.code === "string" ? rec.code.trim().toLowerCase() : "";
    const status =
      typeof rec.statusCode === "number"
        ? rec.statusCode
        : typeof rec.status === "number"
          ? rec.status
          : null;
    if (KNOWN_MATERIAL_ERROR_CODES.has(code)) {
      return code as MaterialRefErrorCode;
    }
    if (code === "route_unsupported") {
      return "route_unsupported";
    }
    if (status === 410) return "material_unavailable";
    if (status === 403) return "material_permission_denied";
    if (status === 501 || code === "capability_unavailable") return "unsupported";
    if (status === 0 || code === "offline" || code === "network") return "offline";
  }
  return null;
}

export function formatMaterialLabel(title: string, relPath: string): string {
  const cleanTitle = title.trim();
  const cleanPath = relPath.trim();
  if (!cleanTitle || cleanTitle === cleanPath) return cleanPath;
  return `${cleanTitle} (${cleanPath})`;
}

export function buildMaterialDraftPrompt(
  lang: UiLanguage,
  item: Pick<ProjectMaterialItem, "title" | "relPath">,
): string {
  const cleanTitle = item.title.trim();
  const cleanPath = item.relPath.trim();
  const label =
    !cleanTitle || cleanTitle === cleanPath ? `"${cleanPath}"` : `"${cleanTitle}" (${cleanPath})`;
  return lang === "en"
    ? `Review ${label} and help me with the next step.`
    : `${label} 자료를 바탕으로 다음 작업을 정리해 주세요.`;
}

export interface ProjectMaterialsCopy {
  readonly sectionTitle: string;
  readonly searchPlaceholder: string;
  readonly emptyNotice: string;
  readonly loadingNotice: string;
  readonly errorNotice: string;
  readonly offlineNotice: string;
  readonly previewAction: string;
  readonly previewClose: string;
  readonly previewTitle: string;
  readonly previewReadOnlyBadge: string;
  readonly previewBinaryUnavailable: string;
  readonly previewTruncatedNotice: string;
  readonly useInDraftAction: string;
  readonly linkedBadge: string;
  readonly draftBanner: (title: string, relPath: string) => string;
  readonly draftUnlink: string;
  readonly draftRefresh: string;
  readonly sendBlockedTitle: string;
  readonly kindLabels: Record<ProjectMaterialKind, string>;
  readonly errorNotices: Record<MaterialSendErrorKind, string>;
  readonly checklistNonTruthNote: string;
  readonly checklistReadOnlyNotice: string;
  readonly checklistErrorNotices: {
    readonly readonly_forbidden: string;
    readonly project_forbidden: string;
    readonly forbidden: string;
    readonly checklist_conversation_mismatch: string;
    readonly checklist_approval_block_conflict: string;
    readonly invalid_checklist_input: string;
    readonly default: string;
  };
}

const KO_COPY: ProjectMaterialsCopy = {
  sectionTitle: "최근 자료",
  searchPlaceholder: "자료 이름 또는 경로 검색",
  emptyNotice: "표시할 최근 자료가 아직 없습니다.",
  loadingNotice: "최근 자료를 불러오는 중입니다…",
  errorNotice: "최근 자료 목록을 불러오지 못했습니다.",
  offlineNotice: "오프라인 상태라 최근 자료를 확인할 수 없습니다.",
  previewAction: "미리보기",
  previewClose: "닫기",
  previewTitle: "자료 미리보기",
  previewReadOnlyBadge: "읽기 전용",
  previewBinaryUnavailable: "텍스트 미리보기를 지원하지 않는 바이너리 파일입니다.",
  previewTruncatedNotice: "파일이 커서 앞부분만 표시했습니다.",
  useInDraftAction: "초안에 연결",
  linkedBadge: "연결됨",
  draftBanner: (title, relPath) => `연결된 자료: ${formatMaterialLabel(title, relPath)}`,
  draftUnlink: "자료 연결 해제",
  draftRefresh: "자료 다시 불러오기",
  sendBlockedTitle: "연결된 자료를 확인할 수 없어 전송을 멈췄습니다",
  kindLabels: {
    document: "문서",
    notes: "메모",
    code: "코드",
    data: "데이터",
    other: "기타",
  },
  errorNotices: {
    material_permission_denied:
      "이 자료는 보안·권한 정책으로 열거나 전송에 연결할 수 없습니다. 초안과 첨부는 그대로 유지됩니다.",
    project_forbidden:
      "현재 권한으로는 이 프로젝트의 자료에 접근할 수 없습니다. 초안과 첨부는 그대로 유지됩니다.",
    readonly_forbidden:
      "읽기 전용 권한에서는 자료를 전송에 연결할 수 없습니다. 초안과 첨부는 그대로 유지됩니다.",
    material_unavailable:
      "연결된 자료가 삭제되었거나 이동되어 찾을 수 없습니다. 자료 연결을 해제한 뒤 다시 보내 주세요.",
    material_version_mismatch:
      "자료가 방금 바뀌어 연결된 버전과 다릅니다. 자료를 다시 불러온 뒤 전송해 주세요.",
    material_recipient_mismatch:
      "연결된 자료의 프로젝트가 현재 보내려는 대상과 다릅니다. 대상을 맞추거나 자료 연결을 해제해 주세요.",
    material_request_mismatch:
      "연결된 자료 유형과 요청 작업이 맞지 않습니다. 요청 내용을 수정하거나 자료 연결을 해제해 주세요.",
    offline: "오프라인 상태라 연결된 자료를 확인할 수 없습니다. 연결 후 다시 시도해 주세요.",
    unsupported:
      "현재 서버에서는 연결된 자료 검증 기능을 사용할 수 없습니다. 자료 연결을 해제한 뒤 보내 주세요.",
    route_unsupported:
      "이 전송 경로에서는 연결된 자료 검증을 지원하지 않습니다. 초안과 첨부는 그대로 유지됩니다. 자료 연결을 해제하거나 새 세션·홈 프로젝트 요청·봇/룸 경로를 사용해 주세요.",
    request_failed:
      "연결된 자료를 확인하지 못했습니다. 초안과 첨부는 그대로 유지되니 잠시 후 다시 시도해 주세요.",
  },
  checklistNonTruthNote:
    "체크 상태는 결과 카드에만 저장되며 승인이나 완료(run.done)를 만들지 않습니다.",
  checklistReadOnlyNotice: "읽기 전용 권한에서는 체크 상태를 바꿀 수 없습니다.",
  checklistErrorNotices: {
    readonly_forbidden: "읽기 전용 권한에서는 체크 상태를 변경할 수 없습니다.",
    project_forbidden: "이 프로젝트의 체크리스트를 수정할 권한이 없습니다.",
    forbidden: "이 체크리스트를 수정할 권한이 없습니다.",
    checklist_conversation_mismatch:
      "이 결과 카드가 다른 대화에 연결되어 있어 체크 상태를 저장하지 못했습니다.",
    checklist_approval_block_conflict: "승인 요청 카드에는 체크리스트 저장을 사용할 수 없습니다.",
    invalid_checklist_input: "유효하지 않은 체크리스트 항목이거나 항목 수 상한을 넘었습니다.",
    default: "체크 상태를 저장하지 못해 이전 상태로 되돌렸습니다.",
  },
};

const EN_COPY: ProjectMaterialsCopy = {
  sectionTitle: "Recent materials",
  searchPlaceholder: "Search material title or path",
  emptyNotice: "No recent materials available yet.",
  loadingNotice: "Loading recent materials…",
  errorNotice: "Could not load recent materials.",
  offlineNotice: "You are offline. Reconnect to browse recent materials.",
  previewAction: "Preview",
  previewClose: "Close",
  previewTitle: "Material preview",
  previewReadOnlyBadge: "Read-only",
  previewBinaryUnavailable: "Binary file: text preview is not available.",
  previewTruncatedNotice: "Preview truncated because the file is large.",
  useInDraftAction: "Use in draft",
  linkedBadge: "Linked",
  draftBanner: (title, relPath) => `Linked material: ${formatMaterialLabel(title, relPath)}`,
  draftUnlink: "Unlink material",
  draftRefresh: "Refresh material",
  sendBlockedTitle: "Send paused until linked material is resolved",
  kindLabels: {
    document: "Document",
    notes: "Notes",
    code: "Code",
    data: "Data",
    other: "Other",
  },
  errorNotices: {
    material_permission_denied:
      "Permission denied for this material. Your draft and attachments were kept intact.",
    project_forbidden:
      "You do not have access to materials in this project. Your draft and attachments were kept intact.",
    readonly_forbidden:
      "Read-only access cannot attach materials for sending. Your draft and attachments were kept intact.",
    material_unavailable:
      "The linked material was deleted or moved. Unlink it or pick another material before sending.",
    material_version_mismatch:
      "The linked material changed on disk. Refresh the material before sending again.",
    material_recipient_mismatch:
      "The linked material belongs to a different project than the send target. Switch target or unlink it.",
    material_request_mismatch:
      "The linked material kind does not match this request. Revise the request or unlink the material.",
    offline: "You are offline and the linked material could not be verified. Reconnect and retry.",
    unsupported:
      "This server does not support material verification. Unlink the material to send normally.",
    route_unsupported:
      "This send route does not support verified material references yet. Your draft and attachments were kept intact. Unlink the material or send via New Session, Home Project Request, or Bot/Room.",
    request_failed:
      "Could not verify the linked material. Your draft and attachments were kept intact.",
  },
  checklistNonTruthNote:
    "Saved on this result card only — does not create approvals or mark runs done.",
  checklistReadOnlyNotice: "Read-only access cannot modify checklist items.",
  checklistErrorNotices: {
    readonly_forbidden: "Read-only access cannot change checklist items.",
    project_forbidden: "You do not have permission to update this project's checklist.",
    forbidden: "You do not have permission to update this checklist.",
    checklist_conversation_mismatch:
      "This checklist is bound to a different conversation and was not changed.",
    checklist_approval_block_conflict:
      "Approval cards cannot be updated through the non-approval checklist endpoint.",
    invalid_checklist_input: "Invalid checklist item or maximum item limit reached.",
    default: "Could not save checklist change. Reverted to the previous state.",
  },
};

export function getProjectMaterialsCopy(lang: UiLanguage): ProjectMaterialsCopy {
  return lang === "en" ? EN_COPY : KO_COPY;
}

export function formatChecklistErrorMessage(
  lang: UiLanguage,
  code?: string,
  statusCode?: number,
): { readonly message: string; readonly readOnly: boolean } {
  const copy = getProjectMaterialsCopy(lang);
  const notices = copy.checklistErrorNotices;
  const normalized = code?.trim().toLowerCase() ?? "";
  switch (normalized) {
    case "readonly_forbidden":
      return { message: notices.readonly_forbidden, readOnly: true };
    case "project_forbidden":
      return { message: notices.project_forbidden, readOnly: false };
    case "forbidden":
      return { message: notices.forbidden, readOnly: false };
    case "checklist_conversation_mismatch":
      return { message: notices.checklist_conversation_mismatch, readOnly: false };
    case "checklist_approval_block_conflict":
      return { message: notices.checklist_approval_block_conflict, readOnly: false };
    case "invalid_checklist_input":
      return { message: notices.invalid_checklist_input, readOnly: false };
    default:
      if (statusCode === 403) {
        return { message: notices.forbidden, readOnly: false };
      }
      return { message: notices.default, readOnly: false };
  }
}
