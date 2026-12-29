import { CODEDEN_VERSION } from "@codeden/contracts";
import { useCallback } from "react";
import { UpdateNoticeDot } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useUpdates } from "@/lib/updates";
import {
  evaluateWebUpdate,
  summarizeConfirmedUpdateNotice,
  useBrowserOnline,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";

export function useConfirmedUpdateNotice(webBundleVersion = CODEDEN_VERSION) {
  const { lang } = useI18n();
  const { data: status, fetchStatus, error: queryError } = useUpdates();
  const snapshotServerVersion = useOptionalSnapshotData((s) => s.serverVersion, null);
  const settingsMode = useOptionalSnapshotData((s) => s.settings.updates.mode, "notify");
  const online = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const hostKey = useConnectionStore((s) => s.hostInstanceId ?? "local");
  const activeHostKey = useUpdateNoticeStore((s) => s.activeHostKey);
  const deferredVersion = useUpdateNoticeStore((s) => s.deferredVersion);
  const deferredByItem = useUpdateNoticeStore((s) => s.deferredByItem);
  const lastSuccess = useUpdateNoticeStore((s) => s.lastSuccess);
  const checkFailure = useUpdateNoticeStore((s) => s.checkFailure);

  const isSameHost = activeHostKey === null || activeHostKey === hostKey;
  const scopedDeferredByItem = isSameHost ? deferredByItem : {};
  const scopedDeferredVersion = isSameHost
    ? (deferredByItem[`${hostKey}|app`] ?? deferredByItem.app ?? deferredVersion)
    : null;
  const scopedLastSuccess = isSameHost ? lastSuccess : null;
  const scopedCheckFailure = isSameHost ? checkFailure : null;
  const hostOnline = online && !connectionLost;
  const queryErrorMessage =
    queryError instanceof Error ? queryError.message : queryError ? String(queryError) : null;
  const noticesEnabled = settingsMode !== "off";
  const evaluation = evaluateWebUpdate({
    webBundleVersion,
    snapshotServerVersion,
    status,
    lastSuccess: scopedLastSuccess,
    checkError: queryErrorMessage,
    checkFailure: scopedCheckFailure,
    isChecking: fetchStatus === "fetching",
    online: hostOnline,
    deferredVersion: scopedDeferredVersion,
    noticesEnabled,
  });
  return summarizeConfirmedUpdateNotice({
    evaluation,
    status,
    deferredByItem: scopedDeferredByItem,
    hostKey,
    noticesEnabled,
    online: hostOnline,
    isKo: lang === "ko",
  });
}

export function SidebarUpdateNotice({
  compact = false,
  webBundleVersion = CODEDEN_VERSION,
}: {
  compact?: boolean;
  webBundleVersion?: string;
}) {
  const registerSidebarNoticeOwner = useUpdateNoticeStore((s) => s.registerSidebarNoticeOwner);
  const notice = useConfirmedUpdateNotice(webBundleVersion);

  const ownerRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      return registerSidebarNoticeOwner();
    },
    [registerSidebarNoticeOwner],
  );

  if (compact || !notice.hasUpdate || !notice.accessibleLabel) {
    return <div ref={ownerRef} className="contents" />;
  }

  return (
    <div ref={ownerRef} className="contents">
      <UpdateNoticeDot
        label={notice.accessibleLabel}
        testId="sidebar-update-notice"
        className="ml-auto"
      />
    </div>
  );
}
