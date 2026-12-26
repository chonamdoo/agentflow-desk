import { type BrowserInput, CAPABILITIES_SCHEMA } from "@codeden/contracts";
import { Globe, Loader2, X } from "lucide-react";
import { useCallback, useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { offlineActionErrorMessage, useClientDisconnected } from "@/lib/offline-guard";
import { cn } from "@/lib/utils";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { BrowserCanvas } from "./browser/browser-canvas";
import { BrowserToolbar, DevServerMenu } from "./browser/browser-toolbar";
import { PageDialogLayer } from "./browser/page-dialog";
import { usePanelViewport, type ViewportMode } from "./browser/use-panel-viewport";
import { type SessionBrowser, useSessionBrowser } from "./browser/use-session-browser";
import { VisualDecisionPanel } from "./browser/visual-decision-panel";

/**
 * The browser the agents drive (§12.2): the screencast of the runner's Chromium, edge to edge. The
 * page is laid out at the panel's own size, and clicks, keys and scrolling go straight to it.
 */
export function BrowserPanel({ sessionId }: { sessionId: string }) {
  const { t } = useI18n();
  const capabilities = useCapabilities();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const unavailable =
    capabilities?.schema === CAPABILITIES_SCHEMA
      ? capabilities.items["workbench.browser"]
      : undefined;
  if (unavailable?.state === "unavailable") {
    return (
      <div className="flex h-full items-center justify-center" data-testid="browser-unavailable">
        <EmptyState icon={<Globe />} title={t("browser.unavailableTitle")}>
          {unavailable.reason === "missing_dependency"
            ? t("browser.unavailableMissingDep")
            : unavailable.reason === "disabled"
              ? t("browser.unavailableDisabled")
              : t("browser.unavailableUnsupported")}
        </EmptyState>
      </div>
    );
  }
  if (viewOnly) {
    return (
      <div className="flex h-full items-center justify-center" data-testid="browser-unavailable">
        <EmptyState icon={<Globe />} title={t("browser.cannotOpenTitle")}>
          {VIEW_ONLY_CHANGE_REASON}
        </EmptyState>
      </div>
    );
  }
  return <ActiveBrowserPanel sessionId={sessionId} />;
}

function ActiveBrowserPanel({ sessionId }: { sessionId: string }) {
  const { t } = useI18n();
  const browser = useSessionBrowser(sessionId);
  const [mode, setMode] = useState<ViewportMode>("fit");
  const channel = browser.channel;
  const onInput = useCallback((input: BrowserInput) => channel?.input(input), [channel]);
  // Re-registering as a viewer makes the runner send its current picture.
  const onStall = useCallback(() => channel?.watch(), [channel]);
  const measure = usePanelViewport(channel, mode, browser.viewport?.mine);
  const activeId = browser.activeTab?.tabId;
  const onDialogAnswer = useCallback(
    (dialogId: string, accept: boolean, text?: string) => {
      if (channel?.dialog(dialogId, accept, text)) return true;
      toast.error(t("browser.notConnectedTitle"), {
        description: t("browser.notConnectedDesc"),
      });
      return false;
    },
    [channel, t],
  );

  if (browser.fatalError) {
    return (
      <div className="flex h-full items-center justify-center" data-testid="browser-unavailable">
        <EmptyState
          icon={<Globe />}
          title={
            browser.fatalError.code === "unauthorized" || browser.fatalError.status === 401
              ? t("browser.unauthorizedTitle")
              : t("browser.cannotOpenTitle")
          }
          action={
            <Button size="sm" variant="outline" onClick={() => browser.reconnect()}>
              {t("browser.reconnect")}
            </Button>
          }
        >
          {browser.fatalError.code === "connection_refused"
            ? t("browser.connectionRefusedBody")
            : browser.fatalError.message}
        </EmptyState>
      </div>
    );
  }
  if (browser.open === false) return <ClosedState sessionId={sessionId} browser={browser} />;
  if (browser.open === null) {
    return (
      <div className="flex h-full items-center justify-center gap-2 text-xs text-muted-foreground">
        <Loader2 className="size-3.5 animate-spin" />
        {browser.connection === "closed" ? t("browser.reconnecting") : t("browser.connecting")}
      </div>
    );
  }

  return (
    <div
      className="flex h-full flex-col"
      data-part="view"
      data-view-kind="live"
      data-testid="browser-panel"
    >
      <BrowserToolbar
        sessionId={sessionId}
        browser={browser}
        viewportMode={mode}
        onViewportMode={setMode}
      />
      <BrowserTabs sessionId={sessionId} browser={browser} />
      {browser.engine === "runner" && activeId && channel && (
        <VisualDecisionPanel
          key={`${sessionId.length}:${sessionId}${activeId}`}
          viewer={channel}
          localPage={browser.activeTab?.url.startsWith("http://127.0.0.1:") ?? false}
          sessionId={sessionId}
          tabId={activeId}
          blocked={browser.connection !== "open" || browser.dialogs.length > 0}
        />
      )}
      <div
        ref={measure}
        data-testid="browser-viewport"
        data-engine={browser.engine ?? undefined}
        data-viewport={
          browser.viewport
            ? `${browser.viewport.width}x${browser.viewport.height}@${browser.viewport.deviceScaleFactor}`
            : undefined
        }
        className="relative min-h-0 flex-1 overflow-hidden bg-background"
      >
        <BrowserCanvas
          onFrame={browser.onFrame}
          onInput={onInput}
          onStall={onStall}
          // Fill only when the page follows this panel; a preset or another viewer's size is
          // fitted inside instead of stretched.
          fit={mode === "fit" && browser.viewport?.mine ? "fill" : "contain"}
          title={browser.activeTab?.title || t("browser.title")}
        />
        <PageDialogLayer
          dialogs={browser.dialogs}
          tabs={browser.tabs}
          activeTabId={activeId}
          onAnswer={onDialogAnswer}
        />
      </div>
    </div>
  );
}

function BrowserTabs({ sessionId, browser }: { sessionId: string; browser: SessionBrowser }) {
  const client = useClient();
  const { t } = useI18n();
  if (browser.tabs.length < 2) return null;
  return (
    <div
      className="flex h-8 shrink-0 items-end gap-0.5 overflow-x-auto border-b border-border px-2 scroll-thin"
      role="tablist"
      aria-label={t("browser.tabsLabel")}
    >
      {browser.tabs.map((tab) => (
        <div
          key={tab.tabId}
          className={cn(
            "group flex h-7 max-w-44 min-w-0 items-center gap-1 rounded-t-[var(--r-md)] border border-b-0 px-2 text-[length:var(--t-2xs)]",
            tab.active
              ? "border-[var(--line)] bg-[var(--card)] text-[var(--fg)]"
              : "border-transparent text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
          )}
        >
          <button
            type="button"
            role="tab"
            aria-selected={tab.active}
            onClick={() =>
              void browser.run(t("browser.switchTabError"), () =>
                client.browser.activateTab(sessionId, tab.tabId),
              )
            }
            className="nara-focus-inset min-w-0 flex-1 truncate rounded-[var(--r-sm)] text-left"
            title={tab.url}
          >
            {tab.title || tab.url}
          </button>
          <button
            type="button"
            aria-label={t("browser.closeTab", { name: tab.title || tab.url })}
            onClick={() =>
              void browser.run(t("browser.closeTabError"), () =>
                client.browser.closeTab(sessionId, tab.tabId),
              )
            }
            className="nara-focus-inset rounded-[var(--r-sm)] p-0.5 opacity-0 group-hover:opacity-100 hover:bg-[var(--sel)] touch:opacity-100"
          >
            <X className="size-3" />
          </button>
        </div>
      ))}
    </div>
  );
}

function ClosedState({ sessionId, browser }: { sessionId: string; browser: SessionBrowser }) {
  const { lang, t } = useI18n();
  const disconnected = useClientDisconnected();
  const blockedReason = disconnected ? offlineActionErrorMessage(lang) : undefined;
  return (
    <div className="flex h-full items-center justify-center" data-testid="browser-closed">
      <EmptyState
        icon={<Globe />}
        title={t("browser.closedTitle")}
        action={
          <div className="flex flex-col items-center gap-2">
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                disabled={disconnected}
                title={blockedReason}
                onClick={() => void browser.openBrowser()}
              >
                <Globe /> {t("browser.open")}
              </Button>
              <DevServerMenu
                sessionId={sessionId}
                browser={browser}
                variant="button"
                disabled={disconnected}
                title={blockedReason}
              />
            </div>
            {blockedReason && (
              <p role="status" className="text-2xs text-muted-foreground">
                {blockedReason}
              </p>
            )}
          </div>
        }
      >
        {t("browser.closedBody")}
      </EmptyState>
    </div>
  );
}
