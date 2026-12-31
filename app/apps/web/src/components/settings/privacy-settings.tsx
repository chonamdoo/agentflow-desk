import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { type CSSProperties, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { platform } from "@/lib/platform";
import { useSnapshotData } from "@/lib/queries";
import { getSnapshotHost } from "@/lib/snapshot-inbox";
import { useBrowserOnline } from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";
import { SettingRow, SettingsSection } from "./settings-ui";

export type WebPermissionState = "granted" | "denied" | "prompt" | "unverifiable" | "unsupported";

export interface WebPermissionEntry {
  readonly id: string;
  readonly labelKo: string;
  readonly labelEn: string;
  readonly detailKo: string;
  readonly detailEn: string;
  readonly state: WebPermissionState;
  readonly requestable: boolean;
}

const DESKTOP_ONLY_PERMISSIONS: readonly Omit<
  WebPermissionEntry,
  "state" | "requestable" | "detailKo" | "detailEn"
>[] = [
  { id: "screen_recording", labelKo: "화면 기록", labelEn: "Screen Recording" },
  { id: "accessibility", labelKo: "손쉬운 사용", labelEn: "Accessibility" },
  { id: "full_disk", labelKo: "전체 디스크 접근", labelEn: "Full Disk Access" },
  { id: "automation", labelKo: "자동화", labelEn: "Automation" },
  { id: "local_network", labelKo: "로컬 네트워크", labelEn: "Local Network" },
  { id: "usb", labelKo: "USB 기기", labelEn: "USB Devices" },
  { id: "bluetooth", labelKo: "Bluetooth", labelEn: "Bluetooth" },
];

export function mapBrowserNotificationPermission(
  raw: NotificationPermission | "unsupported",
): WebPermissionState {
  if (raw === "granted" || raw === "denied" || raw === "default") {
    return raw === "default" ? "prompt" : raw;
  }
  return "unsupported";
}

function mapPermissionsApiState(raw: PermissionState | undefined): WebPermissionState {
  if (raw === "granted" || raw === "denied" || raw === "prompt") {
    return raw;
  }
  return "unverifiable";
}

export function buildWebDiagnosticsPreview({
  serverVersion,
  permissions,
  capabilitiesLoaded,
}: {
  readonly serverVersion: string | null;
  readonly permissions: readonly WebPermissionEntry[];
  readonly capabilitiesLoaded: boolean;
}): string {
  const permissionSummary: Record<string, WebPermissionState> = {};
  for (const entry of permissions) {
    permissionSummary[entry.id] = entry.state;
  }
  return JSON.stringify(
    {
      schema: "afdesk.privacy-diagnostics-preview.v1",
      platform: "web",
      redacted: true,
      autoSent: false,
      excluded: [
        "conversation_content",
        "account_credentials",
        "api_keys",
        "raw_env",
        "local_paths",
      ],
      usageTelemetry: "not_collected",
      serverVersion: serverVersion?.trim() ? serverVersion.trim() : null,
      capabilitiesLoaded,
      permissions: permissionSummary,
      searchScope: {
        mode: "server_host_transcript_search",
        perDeviceIndexingToggleSupported: false,
      },
    },
    null,
    2,
  );
}

function permissionBadgeLabel(state: WebPermissionState, isKo: boolean): string {
  switch (state) {
    case "granted":
      return isKo ? "허용됨" : "Allowed";
    case "denied":
      return isKo ? "차단됨" : "Blocked";
    case "prompt":
      return isKo ? "요청 전" : "Not requested";
    case "unsupported":
      return isKo ? "브라우저 미지원" : "Unsupported in browser";
    case "unverifiable":
      return isKo ? "확인할 수 없음" : "Unverifiable";
  }
}

function permissionToneVar(state: WebPermissionState): string {
  switch (state) {
    case "granted":
      return "var(--done)";
    case "denied":
      return "var(--needs)";
    default:
      return "var(--fg3)";
  }
}

export async function probeBrowserMediaPermission(
  name: "microphone" | "camera",
): Promise<WebPermissionState> {
  if (typeof navigator === "undefined" || typeof navigator.permissions?.query !== "function") {
    return "unverifiable";
  }
  try {
    const status = await navigator.permissions.query({
      name: name as PermissionName,
    });
    return mapPermissionsApiState(status?.state);
  } catch {
    return "unverifiable";
  }
}

export function PrivacySettings() {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const queryClient = useQueryClient();
  const online = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const hostKey = useConnectionStore((s) => s.hostInstanceId ?? "local");
  const snapshotHost = getSnapshotHost(queryClient);
  const rawServerVersion = useSnapshotData((s) => s.serverVersion ?? null, null);
  const serverVersionTrusted =
    online &&
    !connectionLost &&
    !hostOriginExpired &&
    (snapshotHost === undefined ||
      snapshotHost === null ||
      hostKey === "local" ||
      snapshotHost === hostKey);
  const serverVersion = serverVersionTrusted ? rawServerVersion : null;
  const capabilitiesLoaded = useSnapshotData((s) => Boolean(s.capabilities), false);

  const [previewOpen, setPreviewOpen] = useState(false);
  const [permissionsExpanded, setPermissionsExpanded] = useState(false);
  const [confirmingCopy, setConfirmingCopy] = useState(false);
  const [copyStatus, setCopyStatus] = useState<"idle" | "cancelled" | "copied" | "failed">("idle");
  const [requestingNoti, setRequestingNoti] = useState(false);
  const [probingPermissions, setProbingPermissions] = useState(false);

  const [notificationState, setNotificationState] = useState<WebPermissionState>(() =>
    mapBrowserNotificationPermission(platform.notificationPermission()),
  );
  const [micState, setMicState] = useState<WebPermissionState>("unverifiable");
  const [cameraState, setCameraState] = useState<WebPermissionState>("unverifiable");
  const probeSeqRef = useRef(0);

  const refreshReadOnlyPermissions = () => {
    setNotificationState(mapBrowserNotificationPermission(platform.notificationPermission()));
    probeSeqRef.current += 1;
    const seq = probeSeqRef.current;
    setProbingPermissions(true);
    void Promise.all([
      probeBrowserMediaPermission("microphone"),
      probeBrowserMediaPermission("camera"),
    ])
      .then(([mic, cam]) => {
        if (probeSeqRef.current !== seq) return;
        setMicState(mic);
        setCameraState(cam);
      })
      .finally(() => {
        if (probeSeqRef.current !== seq) return;
        setProbingPermissions(false);
      });
  };

  const handleTogglePermissions = () => {
    const nextOpen = !permissionsExpanded;
    setPermissionsExpanded(nextOpen);
    if (nextOpen) {
      refreshReadOnlyPermissions();
    }
  };

  const handleTogglePreview = () => {
    const nextOpen = !previewOpen;
    setConfirmingCopy(false);
    setCopyStatus("idle");
    setPreviewOpen(nextOpen);
    if (nextOpen) {
      refreshReadOnlyPermissions();
    }
  };

  const permissionEntries = useMemo<readonly WebPermissionEntry[]>(() => {
    const browserDetail = isKo
      ? "현재 브라우저에서 조회한 상태입니다."
      : "Read directly from the current browser.";
    const unknownDetail = isKo
      ? "브라우저가 상태를 제공하지 않아 확인할 수 없습니다. 사이트 설정에서 직접 확인하세요."
      : "This browser does not expose the permission state. Check site settings directly.";
    const desktopDetail = isKo
      ? "브라우저에서는 조회하거나 변경할 수 없는 운영체제 권한입니다."
      : "Operating system permission that cannot be inspected or changed in a browser.";

    const items: WebPermissionEntry[] = [
      {
        id: "notifications",
        labelKo: "알림",
        labelEn: "Notifications",
        detailKo:
          notificationState === "unsupported"
            ? isKo
              ? "이 브라우저는 웹 알림을 지원하지 않습니다."
              : browserDetail
            : browserDetail,
        detailEn:
          notificationState === "unsupported"
            ? "Web notifications are not supported in this browser."
            : browserDetail,
        state: notificationState,
        requestable: notificationState === "prompt",
      },
      {
        id: "microphone",
        labelKo: "마이크",
        labelEn: "Microphone",
        detailKo: micState === "unverifiable" ? unknownDetail : browserDetail,
        detailEn: micState === "unverifiable" ? unknownDetail : browserDetail,
        state: micState,
        requestable: false,
      },
      {
        id: "camera",
        labelKo: "카메라",
        labelEn: "Camera",
        detailKo: cameraState === "unverifiable" ? unknownDetail : browserDetail,
        detailEn: cameraState === "unverifiable" ? unknownDetail : browserDetail,
        state: cameraState,
        requestable: false,
      },
    ];

    for (const desktop of DESKTOP_ONLY_PERMISSIONS) {
      items.push({
        id: desktop.id,
        labelKo: desktop.labelKo,
        labelEn: desktop.labelEn,
        detailKo: desktopDetail,
        detailEn: desktopDetail,
        state: "unsupported",
        requestable: false,
      });
    }

    return items;
  }, [cameraState, isKo, micState, notificationState]);

  const previewJson = useMemo(() => {
    if (!previewOpen) return "";
    return buildWebDiagnosticsPreview({
      serverVersion,
      permissions: permissionEntries,
      capabilitiesLoaded,
    });
  }, [capabilitiesLoaded, permissionEntries, previewOpen, serverVersion]);

  const handleRequestNotifications = async () => {
    if (requestingNoti) return;
    setRequestingNoti(true);
    try {
      const next = await platform.requestNotificationPermission();
      setNotificationState(mapBrowserNotificationPermission(next));
    } finally {
      setRequestingNoti(false);
    }
  };

  const handleRequestCopyConfirm = () => {
    if (!previewJson || probingPermissions) return;
    setCopyStatus("idle");
    setConfirmingCopy(true);
  };

  const handleCancelCopy = () => {
    setConfirmingCopy(false);
    setCopyStatus("cancelled");
  };

  const handleConfirmCopy = async () => {
    if (!previewJson) return;
    setConfirmingCopy(false);
    const ok = await platform.writeClipboard(previewJson);
    setCopyStatus(ok ? "copied" : "failed");
  };

  return (
    <div className="space-y-6" data-testid="settings-privacy-module">
      <SettingsSection
        testId="settings-privacy-telemetry"
        title={isKo ? "개인정보 · 사용 통계" : "Privacy & usage statistics"}
        description={
          isKo
            ? "익명 사용 통계와 진단 자료 공유, 대화 검색 범위는 서로 분리되어 있으며 자동으로 보내지 않습니다."
            : "Usage statistics, diagnostics sharing, and conversation search scope are separated and never sent automatically."
        }
      >
        <SettingRow
          label={isKo ? "익명 사용 통계 공유" : "Anonymous usage statistics"}
          help={
            isKo
              ? "이 앱과 서버에는 외부 통계 수집·발송 기능이 없습니다. 토큰과 비용은 사용량 화면에서 로컬 기록만 확인합니다."
              : "This app and server do not collect or transmit external usage statistics. Token and cost records stay local in Usage."
          }
        >
          <div className="flex flex-wrap items-center gap-2">
            <span
              className="badge"
              data-testid="privacy-telemetry-status"
              style={{ "--tone": "var(--fg3)" } as CSSProperties}
            >
              {isKo ? "전송 안 함" : "Not sent"}
            </span>
            <Button asChild size="sm" variant="outline">
              <Link to="/settings/$section" params={{ section: "usage" }}>
                {isKo ? "사용량 보기" : "Open usage"}
              </Link>
            </Button>
          </div>
        </SettingRow>

        <SettingRow
          label={isKo ? "진단 자료" : "Diagnostics bundle"}
          help={
            isKo
              ? "보내기 전에 포함된 내용을 확인합니다. 대화 본문과 계정 정보, 비밀 값은 제외됩니다."
              : "Review what is included before sharing. Conversation text, account info, and secrets are excluded."
          }
        >
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="privacy-diagnostics-preview-toggle"
            onClick={handleTogglePreview}
          >
            {previewOpen ? (isKo ? "닫기" : "Close") : isKo ? "미리보기" : "Preview"}
          </Button>
        </SettingRow>

        {previewOpen && (
          <div className="space-y-3 p-[var(--s4u)]" data-testid="privacy-diagnostics-preview">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span
                className="badge"
                data-testid="privacy-diagnostics-redacted-badge"
                style={{ "--tone": "var(--fg3)" } as CSSProperties}
              >
                {isKo ? "대화 본문·계정 제외 · 전송 안 됨" : "No chats or accounts · Not sent"}
              </span>
              {!confirmingCopy && (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={probingPermissions}
                  data-testid="privacy-diagnostics-copy-btn"
                  onClick={handleRequestCopyConfirm}
                >
                  {isKo ? "진단 내용 복사" : "Copy preview"}
                </Button>
              )}
            </div>
            {confirmingCopy && (
              <div
                className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] px-[var(--s3u)] py-[var(--s2u)]"
                data-testid="privacy-diagnostics-copy-confirm-bar"
              >
                <span className="text-xs text-[var(--fg2)]">
                  {isKo
                    ? "위 진단 미리보기만 클립보드에 복사합니다. 취소하면 복사하지 않습니다."
                    : "Copy only the preview above to your clipboard. Cancel copies nothing."}
                </span>
                <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid="privacy-diagnostics-copy-cancel"
                    onClick={handleCancelCopy}
                  >
                    {isKo ? "취소" : "Cancel"}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    data-testid="privacy-diagnostics-copy-confirm"
                    onClick={() => void handleConfirmCopy()}
                  >
                    {isKo ? "복사 확인" : "Confirm copy"}
                  </Button>
                </div>
              </div>
            )}
            {probingPermissions ? (
              <p className="text-xs text-[var(--fg3)]" data-testid="privacy-diagnostics-loading">
                {isKo ? "권한 상태를 확인하는 중…" : "Checking permission states…"}
              </p>
            ) : (
              <pre
                className="overflow-x-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] font-mono text-xs text-[var(--fg2)]"
                data-testid="privacy-diagnostics-json"
              >
                {previewJson}
              </pre>
            )}
            {copyStatus === "cancelled" && (
              <p
                className="text-xs text-[var(--fg3)]"
                data-testid="privacy-diagnostics-copy-status"
              >
                {isKo
                  ? "복사를 취소했어요. 클립보드에 복사하지 않았어요."
                  : "Copy cancelled. Nothing was written to the clipboard."}
              </p>
            )}
            {copyStatus === "copied" && (
              <p
                className="text-xs text-[var(--done)]"
                data-testid="privacy-diagnostics-copy-status"
              >
                {isKo
                  ? "클립보드에 복사했습니다. 이 화면에서 외부 전송 요청을 보내지 않습니다."
                  : "Copied to clipboard. This screen sends no external requests."}
              </p>
            )}
            {copyStatus === "failed" && (
              <p
                className="text-xs text-[var(--needs)]"
                data-testid="privacy-diagnostics-copy-status"
              >
                {isKo
                  ? "복사하지 못했습니다. 내용을 직접 선택해 복사하세요."
                  : "Could not copy. Select the preview text manually."}
              </p>
            )}
          </div>
        )}

        <SettingRow
          label={isKo ? "개인정보 처리방침 주소" : "Privacy policy URL"}
          help={
            isKo
              ? "미확인 사유: 저장소에 공개 정책 주소가 없어요. 기존 보안 문서는 app/SECURITY.md를 확인하세요. 담당 범위: 저장소 문서·배포 설정 확인 필요."
              : "Unverified: no public policy URL is configured in this repository. See existing app/SECURITY.md for security reporting. Owner scope: repository docs and deployment configuration."
          }
        >
          <span
            className="badge"
            data-testid="privacy-policy-url-status"
            style={{ "--tone": "var(--needs)" } as CSSProperties}
          >
            {isKo ? "미확인" : "Unverified"}
          </span>
        </SettingRow>

        <SettingRow
          label={isKo ? "관련 안내 및 진단 경로" : "Related notices & diagnostics"}
          help={
            isKo
              ? "현재 웹 빌드의 오픈소스 고지와 기존 안전·진단 화면으로 이동합니다."
              : "Open bundled open-source notices or the existing Safety & diagnostics screen."
          }
        >
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <Button asChild size="sm" variant="outline" data-testid="privacy-go-about">
              <Link to="/settings/$section" params={{ section: "about" }}>
                {isKo ? "정보 · 오픈소스 고지" : "About & notices"}
              </Link>
            </Button>
            <Button asChild size="sm" variant="outline" data-testid="privacy-go-incidents">
              <Link to="/incidents">{isKo ? "안전·진단" : "Safety & diagnostics"}</Link>
            </Button>
          </div>
        </SettingRow>
      </SettingsSection>

      <SettingsSection
        testId="settings-privacy-permissions"
        title={isKo ? "브라우저 권한" : "Browser permissions"}
        description={
          isKo
            ? "직접 확인할 수 있는 권한과 확인할 수 없는 상태를 구분합니다. 요청 버튼은 지원되는 상태에서만 표시합니다."
            : "Separates verifiable states from unverifiable or unsupported permissions. Request buttons appear only when supported."
        }
      >
        <SettingRow
          label={isKo ? "사이트 권한" : "Site permissions"}
          help={
            isKo
              ? "현재 브라우저에서 조회할 수 있는 항목만 확인하며 자동으로 요청하지 않습니다."
              : "Inspects only what the current browser exposes without prompting automatically."
          }
        >
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="privacy-permissions-toggle"
            onClick={handleTogglePermissions}
          >
            {permissionsExpanded ? (isKo ? "접기" : "Hide") : isKo ? "보기" : "Show"}
          </Button>
        </SettingRow>

        {permissionsExpanded &&
          permissionEntries.map((entry) => (
            <SettingRow
              key={entry.id}
              label={isKo ? entry.labelKo : entry.labelEn}
              help={isKo ? entry.detailKo : entry.detailEn}
            >
              <div className="flex flex-wrap items-center gap-2">
                <span
                  className="badge"
                  data-testid={`privacy-perm-state-${entry.id}`}
                  style={{ "--tone": permissionToneVar(entry.state) } as CSSProperties}
                >
                  {permissionBadgeLabel(entry.state, isKo)}
                </span>
                {entry.requestable && entry.id === "notifications" && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={requestingNoti}
                    data-testid="privacy-perm-request-notifications"
                    onClick={() => void handleRequestNotifications()}
                  >
                    {isKo ? "권한 요청" : "Request permission"}
                  </Button>
                )}
              </div>
            </SettingRow>
          ))}
      </SettingsSection>

      <SettingsSection
        testId="settings-privacy-search-scope"
        title={isKo ? "대화 검색 범위" : "Conversation search scope"}
        description={
          isKo
            ? "검색 범위는 사용 통계 및 진단 자료와 분리되어 있습니다."
            : "Search scope is separated from usage statistics and diagnostics."
        }
      >
        <SettingRow
          label={isKo ? "연결된 서버 대화 기록" : "Connected server transcripts"}
          help={
            isKo
              ? "검색은 연결된 서버의 대화 기록에서만 수행합니다. 현재 서버는 기기별 색인 끄기 설정을 제공하지 않습니다."
              : "Search runs only against transcripts on the connected server. Per-device indexing toggles are not supported by the server."
          }
        >
          <span
            className="badge"
            data-testid="privacy-search-scope-status"
            style={{ "--tone": "var(--fg3)" } as CSSProperties}
          >
            {isKo ? "서버 범위 기준" : "Server-scoped"}
          </span>
        </SettingRow>
      </SettingsSection>
    </div>
  );
}
