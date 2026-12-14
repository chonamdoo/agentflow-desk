import type { UpdateStatus } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowUpCircle, CheckCircle2, Loader2, X } from "lucide-react";
import { type ReactNode, useState } from "react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { installSelfUpdate, restartSelfUpdate } from "@/lib/api/updates-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData, useSnapshotData } from "@/lib/queries";
import {
  dismissUpdate,
  updateDismissed,
  updatedTo,
  updatesKey,
  useHandover,
  useHandoverStore,
  useUpdates,
} from "@/lib/updates";
import { cn } from "@/lib/utils";
import { useUpdateNoticeStore } from "@/lib/web-update-policy";
import { WhatsNewDialog } from "./whats-new-dialog";

type Tone = "info" | "busy" | "done" | "warn";

// Stacked, the icon sits beside the message's first line; in one row it is centred in the row.
const icon = "mt-0.5 size-4 shrink-0 @[40rem]:mt-0";
const icons: Record<Tone, ReactNode> = {
  info: <ArrowUpCircle className={cn(icon, "text-status-running")} />,
  busy: <Loader2 className={cn(icon, "animate-spin text-status-running")} />,
  done: <CheckCircle2 className={cn(icon, "text-status-done")} />,
  warn: <AlertTriangle className={cn(icon, "text-status-failed")} />,
};

/**
 * One banner row when it gets 40rem (640 px) or more: icon, message, actions, ×. Narrower (a
 * phone, or a desktop column squeezed by the sidebar and panel) it stacks so the message keeps
 * the full width: the icon and message on top, the actions on a row below (wrapping if needed,
 * their text in line with the message) and × in the top-right corner. A container query, so it
 * follows the space the banner gets rather than the window's width.
 */
function Bar({
  tone,
  state,
  children,
  actions,
  onClose,
}: {
  tone: Tone;
  state: string;
  children: ReactNode;
  actions?: ReactNode;
  onClose?: () => void;
}) {
  const { t } = useI18n();
  return (
    <div className="@container shrink-0 px-3 pt-2">
      <div
        role="status"
        data-testid="update-banner"
        data-state={state}
        className={cn(
          "relative flex flex-col gap-1.5 rounded-[var(--r-lg,12px)] border bg-[var(--s1,var(--card))] px-3.5 py-2 text-sm shadow-[var(--lift-1,0_1px_2px_oklch(0_0_0/22%)),inset_0_1px_0_var(--hl,oklch(1_0_0/7%))] @[40rem]:flex-row @[40rem]:flex-wrap @[40rem]:items-center @[40rem]:gap-x-3",
          tone === "warn" && "border-status-failed/40",
        )}
      >
        <div
          className={cn(
            "flex min-w-0 items-start gap-2 @[40rem]:flex-1 @[40rem]:items-center @[40rem]:gap-3",
            onClose && "pr-6 @[40rem]:pr-0",
          )}
        >
          {icons[tone]}
          <div className="min-w-0 flex-1">{children}</div>
        </div>
        {actions && (
          <div className="flex flex-wrap items-center gap-1.5 pl-4 @[40rem]:pl-0">{actions}</div>
        )}
        {onClose && (
          <Button
            size="icon-xs"
            variant="ghost"
            aria-label={t("update.dismiss")}
            className="absolute top-1.5 right-1.5 @[40rem]:static"
            onClick={onClose}
          >
            <X />
          </Button>
        )}
      </div>
    </div>
  );
}

const Code = ({ children }: { children: ReactNode }) => (
  <code className="rounded bg-muted px-1.5 py-0.5 font-mono text-xs">{children}</code>
);

/**
 * The self-update banner (§16): a newer version on open ("What's new · Update now · Later"),
 * then install progress, the restart hand-over and failures with Retry. Non-blocking: it sits
 * above the page and never takes focus.
 */
function BannerRetryButton() {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const install = useMutation({
    mutationFn: () => installSelfUpdate(client.updates),
    onSuccess: (status: UpdateStatus) => queryClient.setQueryData(updatesKey, status),
  });
  return (
    <Button size="xs" onClick={() => install.mutate()} disabled={install.isPending}>
      {t("update.retry")}
    </Button>
  );
}

function InstalledRestartBar({ version, onClose }: { version: string; onClose: () => void }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const restart = useMutation({
    mutationFn: () => restartSelfUpdate(client.updates),
    onSuccess: (status: UpdateStatus) => queryClient.setQueryData(updatesKey, status),
  });
  return (
    <Bar
      tone="done"
      state="installed"
      onClose={onClose}
      actions={
        <Button size="xs" onClick={() => restart.mutate()} disabled={restart.isPending}>
          {t("update.restartNow")}
        </Button>
      }
    >
      {t("update.installedNextOpen", { version })}
      {restart.error && <span className="ml-1 text-status-failed">{restart.error.message}</span>}
    </Bar>
  );
}

function AvailableSelfUpdateBanner({
  data,
  version,
  notesOpen,
  setNotesOpen,
  onLater,
}: {
  data: UpdateStatus;
  version: string;
  notesOpen: boolean;
  setNotesOpen: (open: boolean) => void;
  onLater: () => void;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const install = useMutation({
    mutationFn: () => installSelfUpdate(client.updates),
    onSuccess: (status: UpdateStatus) => queryClient.setQueryData(updatesKey, status),
  });
  return (
    <>
      <Bar
        tone="info"
        state="available"
        onClose={onLater}
        actions={
          <>
            <Button size="xs" variant="ghost" onClick={() => setNotesOpen(true)}>
              {t("update.whatsNew")}
            </Button>
            <Button size="xs" onClick={() => install.mutate()} disabled={install.isPending}>
              {t("update.updateNow")}
            </Button>
            <Button size="xs" variant="ghost" onClick={onLater}>
              {t("update.later")}
            </Button>
          </>
        }
      >
        <span className="font-medium">{t("update.available", { version })}</span>{" "}
        <span className="text-muted-foreground">
          {data.source === "source"
            ? t("update.fromSource")
            : t("update.onVersion", { current: data.current })}
        </span>
        {install.error && <span className="ml-1 text-status-failed">{install.error.message}</span>}
      </Bar>
      <WhatsNewDialog
        version={version}
        open={notesOpen}
        onOpenChange={setNotesOpen}
        onUpdate={() => install.mutate()}
      />
    </>
  );
}

export function UpdateBanner() {
  const { data } = useUpdates();
  const capabilities = useSnapshotData((s) => s.capabilities, undefined);
  const settingsMode = useOptionalSnapshotData((s) => s.settings.updates.mode, "notify");
  const selfUpdateAvailable = isCapabilityAvailable(capabilities, "app.self_update");
  const { t } = useI18n();
  const phase = useHandoverStore((s) => s.phase);
  const handoverTarget = useHandoverStore((s) => s.target);
  const deferredVersion = useUpdateNoticeStore((s) => s.deferredVersion);
  const deferVersion = useUpdateNoticeStore((s) => s.deferVersion);
  const sidebarOwned = useUpdateNoticeStore((s) => s.sidebarNoticeOwners > 0);
  const [notesOpen, setNotesOpen] = useState(false);
  const [hidden, setHidden] = useState<string | null>(null);
  useHandover(data);
  if (!data) return null;

  const view = bannerView(data, phase, handoverTarget);
  if (!view || hidden === view.key) return null;
  if (
    view.kind === "available" &&
    (sidebarOwned || settingsMode === "off" || deferredVersion === view.version)
  ) {
    return null;
  }
  const later = () => {
    if (data.latest) {
      deferVersion(data.latest);
      dismissUpdate(data.latest);
      return;
    }
    setHidden(view.key);
  };

  switch (view.kind) {
    case "updated":
      return (
        <Bar tone="done" state="updated" onClose={() => setHidden(view.key)}>
          <span className="font-medium">{t("update.updatedTitle", { version: view.version })}</span>{" "}
          <span className="text-muted-foreground">{t("update.updatedSub")}</span>
        </Bar>
      );
    case "handover":
      return (
        <Bar tone="busy" state="restarting">
          {t("update.handover", { version: view.version })}
        </Bar>
      );
    case "timeout":
      return (
        <Bar tone="warn" state="timeout" onClose={() => setHidden(view.key)}>
          {t("update.restartPrompt")} <Code>{data.restartCommand}</Code>
        </Bar>
      );
    case "installing":
      return (
        <Bar tone="busy" state="installing">
          <span className="font-medium">{t("update.installing", { version: view.version })}</span>{" "}
          <span className="truncate text-muted-foreground" data-testid="update-progress">
            {data.progress}
          </span>
        </Bar>
      );
    case "failed":
      return (
        <Bar
          tone="warn"
          state="failed"
          onClose={() => setHidden(view.key)}
          actions={
            selfUpdateAvailable ? canUpdate(data) ? <BannerRetryButton /> : undefined : undefined
          }
        >
          {t("update.failed", { version: view.version, error: data.installError ?? "" })}
        </Bar>
      );
    case "installed":
      return selfUpdateAvailable ? (
        data.canRestart ? (
          <InstalledRestartBar version={view.version} onClose={() => setHidden(view.key)} />
        ) : (
          <Bar tone="done" state="installed" onClose={() => setHidden(view.key)}>
            {t("update.restartPrompt")} <Code>{data.restartCommand}</Code>
          </Bar>
        )
      ) : (
        <Bar tone="done" state="installed" onClose={() => setHidden(view.key)}>
          {t("update.restartPrompt")} <Code>{data.restartCommand}</Code>
        </Bar>
      );
    case "available": {
      const readOnlyAvailableBanner = (
        <>
          <Bar
            tone="info"
            state="available"
            onClose={later}
            actions={
              <>
                <Button size="xs" variant="ghost" onClick={() => setNotesOpen(true)}>
                  {t("update.whatsNew")}
                </Button>
                <Button size="xs" variant="ghost" onClick={later}>
                  {t("update.later")}
                </Button>
              </>
            }
          >
            <span className="font-medium">{t("update.available", { version: view.version })}</span>{" "}
            <span className="text-muted-foreground">
              {data.source === "source"
                ? t("update.fromSource")
                : t("update.currentVersion", { current: data.current })}
            </span>
          </Bar>
          <WhatsNewDialog
            version={view.version}
            open={notesOpen}
            onOpenChange={setNotesOpen}
            onUpdate={undefined}
          />
        </>
      );
      return selfUpdateAvailable ? (
        canUpdate(data) ? (
          <AvailableSelfUpdateBanner
            data={data}
            version={view.version}
            notesOpen={notesOpen}
            setNotesOpen={setNotesOpen}
            onLater={later}
          />
        ) : (
          readOnlyAvailableBanner
        )
      ) : (
        readOnlyAvailableBanner
      );
    }
  }
}

export function canUpdate(data: UpdateStatus): boolean {
  return data.source !== "source";
}

interface BannerView {
  kind: "updated" | "handover" | "timeout" | "installing" | "failed" | "installed" | "available";
  version: string;
  key: string;
}

/** Which banner (if any) the status calls for; `key` identifies it for "dismiss". */
export function bannerView(
  data: UpdateStatus,
  phase: "idle" | "waiting" | "timeout",
  handoverTarget: string | null,
): BannerView | null {
  const version = data.target ?? data.latest ?? data.current;
  const make = (kind: BannerView["kind"], v = version) => ({
    kind,
    version: v,
    key: `${kind}:${v}`,
  });
  if (phase === "timeout" && handoverTarget) return make("timeout", handoverTarget);
  if (phase === "waiting" && handoverTarget) return make("handover", handoverTarget);
  if (data.state === "restarting") return make("handover");
  if (data.state === "installing") return make("installing");
  if (data.state === "failed") return make("failed");
  if (data.state === "installed") return make("installed");
  if (updatedTo && updatedTo === data.current) return make("updated", updatedTo);
  if (data.updateAvailable && data.latest && !updateDismissed(data.latest)) {
    return make("available", data.latest);
  }
  return null;
}
