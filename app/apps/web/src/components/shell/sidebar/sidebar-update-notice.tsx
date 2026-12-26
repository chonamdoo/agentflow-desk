import { CODEDEN_VERSION } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ChevronRight, Download } from "lucide-react";
import { useCallback } from "react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useUpdates } from "@/lib/updates";
import { evaluateWebUpdate, useBrowserOnline, useUpdateNoticeStore } from "@/lib/web-update-policy";

export function SidebarUpdateNotice({
  compact = false,
  webBundleVersion = CODEDEN_VERSION,
}: {
  compact?: boolean;
  webBundleVersion?: string;
}) {
  const { t } = useI18n();
  const { data: status, fetchStatus, error: queryError } = useUpdates();
  const snapshotServerVersion = useOptionalSnapshotData((s) => s.serverVersion, null);
  const settingsMode = useOptionalSnapshotData((s) => s.settings.updates.mode, "notify");
  const online = useBrowserOnline();
  const deferredVersion = useUpdateNoticeStore((s) => s.deferredVersion);
  const lastSuccess = useUpdateNoticeStore((s) => s.lastSuccess);
  const checkFailure = useUpdateNoticeStore((s) => s.checkFailure);
  const registerSidebarNoticeOwner = useUpdateNoticeStore((s) => s.registerSidebarNoticeOwner);

  const ownerRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      return registerSidebarNoticeOwner();
    },
    [registerSidebarNoticeOwner],
  );

  const queryErrorMessage =
    queryError instanceof Error ? queryError.message : queryError ? String(queryError) : null;

  const evaluation = evaluateWebUpdate({
    webBundleVersion,
    snapshotServerVersion,
    status,
    lastSuccess,
    checkError: queryErrorMessage,
    checkFailure,
    isChecking: fetchStatus === "fetching",
    online,
    deferredVersion,
    noticesEnabled: settingsMode !== "off",
  });

  if (!evaluation.canShowSidebarNotice || !evaluation.targetVersion) {
    return <div ref={ownerRef} className="contents" />;
  }

  const label = t("settings.updates.sidebarNotice", { version: evaluation.targetVersion });

  if (compact) {
    return (
      <div ref={ownerRef} className="contents">
        <Tooltip>
          <TooltipTrigger asChild>
            <Link
              to="/settings/$section"
              params={{ section: "updates" }}
              aria-label={label}
              data-testid="sidebar-rail-update-notice"
              data-touch-target="true"
              className="mb-[var(--s2u)] flex size-9 shrink-0 items-center justify-center rounded-[var(--r-lg)] bg-[var(--tile-bg)] text-[var(--tile-fg)] transition-[filter] hover:brightness-[1.08] focus-visible:outline-solid focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] focus-visible:outline-[var(--fg3)] pointer-coarse:size-[var(--sz-control-lg)] pointer-coarse:min-h-[var(--sz-control-lg)] pointer-coarse:min-w-[var(--sz-control-lg)]"
            >
              <Download className="size-4" strokeWidth={1.8} aria-hidden="true" />
            </Link>
          </TooltipTrigger>
          <TooltipContent side="right">{label}</TooltipContent>
        </Tooltip>
      </div>
    );
  }

  return (
    <div ref={ownerRef} className="contents">
      <Link
        to="/settings/$section"
        params={{ section: "updates" }}
        data-testid="sidebar-update-notice"
        data-target-version={evaluation.targetVersion}
        className="mx-[var(--s3u)] mt-[var(--s1u)] mb-[var(--s2u)] flex min-h-[var(--sz-control-lg)] w-[calc(100%-var(--s6u))] shrink-0 items-center justify-start gap-[var(--s2u)] self-center rounded-[var(--r-lg)] bg-[var(--tile-bg)] px-[var(--s3u)] text-[length:var(--t-body)] font-semibold text-[var(--tile-fg)] transition-[filter] hover:brightness-[1.08] focus-visible:outline-solid focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] focus-visible:outline-[var(--fg3)]"
      >
        <Download
          className="size-[var(--sz-icon-lg)] shrink-0"
          strokeWidth={1.8}
          aria-hidden="true"
        />
        <span className="min-w-0 truncate">{label}</span>
        <ChevronRight
          className="ml-auto size-[var(--sz-icon-lg)] shrink-0"
          strokeWidth={1.8}
          aria-hidden="true"
        />
      </Link>
    </div>
  );
}
