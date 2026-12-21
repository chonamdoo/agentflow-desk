import type {
  AfPr,
  MobileScope,
  QaArtifact,
  QaAttempt,
  QaJobState,
  QaNodeListResponse,
  QaPlatform,
  QaRequest,
  QaVerdict,
} from "@codeden/contracts";

export type QaSessionScope = MobileScope | "local_owner" | "unauthorized";
export type QaOverallVerdict = QaVerdict | "queued";

export interface QaManualCheckItem {
  readonly id: string;
  readonly label: string;
  readonly detail: string;
}

export interface QaBindingLink {
  readonly step: string;
  readonly detail: string;
}

export interface QaSuiteOption {
  readonly id: string;
  readonly label: string;
  readonly description: string;
}

export const QA_SUITE_OPTIONS: readonly QaSuiteOption[] = [
  {
    id: "p0-smoke",
    label: "p0-smoke",
    description: "앱 실행 및 첫 화면 고정 문구 확인 (탭·입력 없음)",
  },
];

export const REAL_DEVICE_MANUAL_CHECKS: readonly QaManualCheckItem[] = [
  { id: "biometric", label: "생체 인증", detail: "지문·얼굴" },
  { id: "device-pin", label: "화면 잠금 PIN", detail: "실제 잠금" },
  { id: "real-push", label: "실제 푸시 수신", detail: "APNs · FCM" },
];

export const QA_BINDING_LINKS: readonly QaBindingLink[] = [
  { step: "1 승인", detail: "사람이 본 것의 해시" },
  { step: "2 체크아웃", detail: "HEAD가 그 커밋" },
  { step: "3 빌드", detail: "산출물 해시" },
  { step: "4 설치", detail: "기기에서 읽은 해시" },
  { step: "5 실행", detail: "이 작업의 실행 id" },
  { step: "6 대조", detail: "넷이 모두 같을 때만 통과" },
];

export const QA_PLATFORM_LABELS: Readonly<Record<QaPlatform, string>> = {
  android: "Android · 전용 AVD",
  ios: "iOS · 전용 Simulator",
};

export const QA_JOB_STATE_LABELS: Readonly<Record<QaJobState, string>> = {
  queued: "대기",
  leased: "배정됨",
  running: "실행 중",
  reported: "보고됨",
  unknown: "실행 미확인",
  cancelled: "취소됨",
};

export const QA_VERDICT_LABELS: Readonly<Record<QaOverallVerdict, string>> = {
  PASS: "통과",
  FAIL: "실패",
  BLOCKED: "판정 못 함",
  unknown: "실행 미확인",
  queued: "대기",
};

const GIT_SHA_RE = /^[0-9a-f]{7,40}$/i;

export function canMutateQaSession(scope: QaSessionScope | null | undefined): boolean {
  return scope === "local_owner" || scope === "desktop:attach" || scope === "mobile:standard";
}

export function evaluateQaOverallVerdict(
  requiredPlatforms: readonly QaPlatform[],
  attempts: readonly Pick<QaAttempt, "platform" | "attempt" | "state" | "result">[],
): QaOverallVerdict {
  if (requiredPlatforms.length === 0) return "BLOCKED";

  const latestByPlatform = new Map<
    QaPlatform,
    Pick<QaAttempt, "platform" | "attempt" | "state" | "result">
  >();
  for (const item of attempts) {
    const prev = latestByPlatform.get(item.platform);
    if (!prev || item.attempt > prev.attempt) {
      latestByPlatform.set(item.platform, item);
    }
  }

  let hasFail = false;
  let hasBlocked = false;
  let hasUnknown = false;
  let allRequiredPassed = true;

  for (const platform of requiredPlatforms) {
    const latest = latestByPlatform.get(platform);
    const effectiveStatus = latest?.state === "unknown" ? "unknown" : latest?.result?.status;
    if (effectiveStatus === "PASS") continue;
    allRequiredPassed = false;
    if (effectiveStatus === "FAIL") hasFail = true;
    else if (effectiveStatus === "BLOCKED") hasBlocked = true;
    else if (effectiveStatus === "unknown") hasUnknown = true;
  }

  if (allRequiredPassed) return "PASS";
  if (hasFail) return "FAIL";
  if (hasBlocked) return "BLOCKED";
  if (hasUnknown) return "unknown";
  return "queued";
}

export function listPlatformAttempts(request: QaRequest, platform: QaPlatform): QaAttempt[] {
  return request.attempts
    .filter((item) => item.requestId === request.requestId && item.platform === platform)
    .sort((a, b) => b.attempt - a.attempt);
}

export function selectPlatformAttempt(
  request: QaRequest,
  platform: QaPlatform,
  selectedAttemptNumber?: number,
): QaAttempt | null {
  const platformAttempts = listPlatformAttempts(request, platform);
  if (platformAttempts.length === 0) return null;
  const chosen =
    selectedAttemptNumber !== undefined
      ? (platformAttempts.find((item) => item.attempt === selectedAttemptNumber) ??
        platformAttempts[0])
      : platformAttempts[0];
  if (!chosen) return null;
  const isolatedArtifacts: QaArtifact[] = chosen.artifacts.filter(
    (artifact) =>
      artifact.relPath.includes(`/${platform}/${chosen.attempt}/`) ||
      !artifact.relPath.includes("/"),
  );
  return {
    ...chosen,
    artifacts: isolatedArtifacts,
  };
}

export function resolveRunPrCommit(afRun: string, prs: readonly AfPr[] | undefined): AfPr | null {
  if (!prs || prs.length === 0) return null;
  const match = prs.find((pr) => pr.run === afRun && GIT_SHA_RE.test(pr.sha));
  return match ?? null;
}

export type QaNodeRow = QaNodeListResponse["nodes"][number];
type QaNodeLiveState = "online" | "offline" | "unknown";

export interface QaNodeStatus {
  readonly state: QaNodeLiveState;
  readonly labels: readonly string[];
  readonly coveredPlatforms: readonly QaPlatform[];
  readonly missingPlatforms: readonly QaPlatform[];
}

function nodeServesProject(node: QaNodeRow, projectId: string): boolean {
  return node.projectIds.length === 0 || node.projectIds.includes(projectId);
}

function nodeServesPlatform(node: QaNodeRow, platform: QaPlatform): boolean {
  return node.platforms.length === 0 || node.platforms.includes(platform);
}

export function resolveQaNodeStatus(
  nodes: readonly QaNodeRow[] | undefined,
  projectId: string,
  platforms: readonly QaPlatform[],
): QaNodeStatus {
  if (!nodes || projectId.length === 0 || platforms.length === 0) {
    return { state: "unknown", labels: [], coveredPlatforms: [], missingPlatforms: [] };
  }
  const matched = nodes.filter(
    (node) =>
      node.online &&
      nodeServesProject(node, projectId) &&
      platforms.some((platform) => nodeServesPlatform(node, platform)),
  );
  if (matched.length === 0) {
    return { state: "offline", labels: [], coveredPlatforms: [], missingPlatforms: [...platforms] };
  }
  const coveredPlatforms = platforms.filter((platform) =>
    matched.some((node) => nodeServesPlatform(node, platform)),
  );
  return {
    state: "online",
    labels: Array.from(new Set(matched.map((node) => node.label))),
    coveredPlatforms,
    missingPlatforms: platforms.filter((platform) => !coveredPlatforms.includes(platform)),
  };
}

const CANCEL_NOTICE_LABELS: Readonly<Record<QaNodeLiveState, string>> = {
  online: "취소 요청됨",
  offline: "취소 요청됨 · 노드 오프라인",
  unknown: "취소 요청됨 · 노드 확인 불가",
};

export function resolveCancelNotice(
  attempts: readonly QaAttempt[],
  nodeState: QaNodeLiveState,
): { readonly label: string; readonly detail: string } | null {
  const pending = attempts.some(
    (item) =>
      item.cancelRequestedAt !== null && item.state !== "cancelled" && item.state !== "reported",
  );
  if (!pending) return null;
  return {
    label: CANCEL_NOTICE_LABELS[nodeState],
    detail: "노드가 실행을 멈추고 기기를 돌려준 뒤에 취소 완료로 바뀝니다",
  };
}

export function shortSha(sha: string | null | undefined, length = 12): string {
  if (!sha) return "—";
  return sha.slice(0, length);
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function createQaRequestId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `qa-${crypto.randomUUID()}`;
  }
  return `qa-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
}
