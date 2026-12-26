import { useQuery } from "@tanstack/react-query";
import {
  ArrowLeft,
  ArrowRight,
  Bot,
  Monitor,
  MoreHorizontal,
  Plus,
  RotateCw,
  Server,
  X,
} from "lucide-react";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useClient } from "@/lib/api";
import { VIEWPORTS } from "@/lib/browser-input";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { ViewportMode } from "./use-panel-viewport";
import type { SessionBrowser } from "./use-session-browser";

/** Ports probed for dev servers besides the runner's own child processes. */
export const PROBE_PORTS = [3000, 3001, 4173, 4321, 5173, 5174, 8000, 8080];

const iconBtn = "text-muted-foreground";

/**
 * Back / forward / reload, the address bar, the "Agent is acting" chip, and the viewport and
 * dev-server menus.
 */
export function BrowserToolbar({
  sessionId,
  browser,
  viewportMode,
  onViewportMode,
}: {
  sessionId: string;
  browser: SessionBrowser;
  viewportMode: ViewportMode;
  onViewportMode: (mode: ViewportMode) => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  const tab = browser.activeTab;
  const [url, setUrl] = useState(tab?.url ?? "");
  const editing = useRef(false);

  useEffect(() => {
    if (!editing.current) setUrl(tab?.url ?? "");
  }, [tab?.url]);

  const history = (action: "back" | "forward" | "reload") =>
    void browser.run(t("browser.navFailed"), () =>
      client.browser.history(sessionId, action, tab?.tabId),
    );
  const submit = (e: FormEvent) => {
    e.preventDefault();
    editing.current = false;
    const target = url.trim();
    if (!target) return;
    void browser.run(t("browser.navFailed"), () =>
      client.browser.navigate(sessionId, target, tab?.tabId),
    );
  };
  const setSize = (id: string) => {
    if (id === "fit" || VIEWPORTS.some((v) => v.id === id)) onViewportMode(id as ViewportMode);
  };
  const applied = browser.viewport;

  return (
    <form
      onSubmit={submit}
      className="flex h-10 shrink-0 items-center gap-0.5 border-b border-border px-2"
    >
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        className={iconBtn}
        onClick={() => history("back")}
        aria-label={t("browser.back")}
      >
        <ArrowLeft />
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        className={iconBtn}
        onClick={() => history("forward")}
        aria-label={t("browser.forward")}
      >
        <ArrowRight />
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        className={iconBtn}
        onClick={() => history("reload")}
        aria-label={t("browser.reload")}
      >
        <RotateCw />
      </Button>
      <input
        value={url}
        onFocus={(e) => {
          editing.current = true;
          e.currentTarget.select();
        }}
        onBlur={() => (editing.current = false)}
        onChange={(e) => setUrl(e.target.value)}
        aria-label={t("browser.address")}
        placeholder={t("browser.addressPlaceholder")}
        className="mx-1 h-7 min-w-0 flex-1 rounded-md border border-border bg-background/60 px-2 font-mono text-2xs outline-none focus:border-ring"
      />
      {browser.agentActing && <AgentActingChip />}
      <DevServerMenu sessionId={sessionId} browser={browser} />
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            className={iconBtn}
            aria-label={t("browser.options")}
          >
            <MoreHorizontal />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-52">
          <ViewportItems
            mode={viewportMode}
            onMode={setSize}
            applied={applied?.mine ? applied : null}
          />
          <DropdownMenuSeparator />
          <DropdownMenuItem
            className="text-xs"
            onSelect={() =>
              void browser.run(t("browser.openTabError"), () => client.browser.newTab(sessionId))
            }
          >
            <Plus /> {t("browser.newTab")}
          </DropdownMenuItem>
          <DropdownMenuItem
            className="text-xs"
            variant="destructive"
            onSelect={() => void browser.closeBrowser()}
          >
            <X /> {t("browser.close")}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </form>
  );
}

/** Fit to panel, or a fixed device size. */
function ViewportItems({
  mode,
  onMode,
  applied,
}: {
  mode: ViewportMode;
  onMode: (id: string) => void;
  /** The applied size when the page follows this panel. */
  applied: { width: number; height: number } | null;
}) {
  const { t } = useI18n();
  return (
    <>
      <DropdownMenuLabel className="flex items-center gap-2 text-2xs">
        <Monitor className="size-3.5" /> {t("browser.viewport")}
      </DropdownMenuLabel>
      <DropdownMenuRadioGroup value={mode} onValueChange={onMode}>
        <DropdownMenuRadioItem value="fit" className="text-xs">
          {t("browser.fitToPanel")}
          {mode === "fit" && applied && (
            <span className="ml-auto font-mono text-3xs text-muted-foreground">
              {applied.width}×{applied.height}
            </span>
          )}
        </DropdownMenuRadioItem>
        {VIEWPORTS.map((v) => (
          <DropdownMenuRadioItem key={v.id} value={v.id} className="text-xs">
            {v.label}
            <span className="ml-auto font-mono text-3xs text-muted-foreground">
              {v.width}×{v.height}
            </span>
          </DropdownMenuRadioItem>
        ))}
      </DropdownMenuRadioGroup>
    </>
  );
}

/** Shown while an agent drives the browser; your own input still goes straight to the page. */
function AgentActingChip() {
  const { t } = useI18n();
  return (
    <span
      data-testid="browser-agent-acting"
      role="status"
      title={t("browser.agentActingTitle")}
      className="mr-1 flex h-6 shrink-0 items-center gap-1.5 rounded-full border border-status-running/40 bg-status-running/10 px-2 text-3xs font-medium text-status-running"
    >
      <span className="size-1.5 animate-pulse rounded-full bg-status-running" />
      <Bot className="size-3" />
      <span className="max-[380px]:sr-only">{t("browser.agentActing")}</span>
    </span>
  );
}

/** Running dev servers, opened in a new tab (or the first tab when the browser is closed). */
export function DevServerMenu({
  sessionId,
  browser,
  variant = "icon",
  disabled = false,
  title,
}: {
  sessionId: string;
  browser: SessionBrowser;
  variant?: "icon" | "button";
  disabled?: boolean;
  title?: string;
}) {
  const client = useClient();
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const servers = useQuery({
    queryKey: ["dev-servers"],
    queryFn: () => client.browser.devServers(PROBE_PORTS),
    enabled: open && !disabled,
    staleTime: 5_000,
  });
  const launch = (port: number, url: string) => {
    if (disabled) return;
    if (browser.open)
      void browser.run(t("browser.openDevServerError"), () =>
        client.browser.openDevServer(sessionId, port),
      );
    else void browser.openBrowser(url);
  };
  return (
    <DropdownMenu open={!disabled && open} onOpenChange={(next) => setOpen(!disabled && next)}>
      <DropdownMenuTrigger asChild>
        {variant === "icon" ? (
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            className={iconBtn}
            disabled={disabled}
            title={title}
            aria-label={t("browser.devServers")}
          >
            <Server />
          </Button>
        ) : (
          <Button type="button" size="sm" variant="outline" disabled={disabled} title={title}>
            <Server /> {t("browser.devServers")}
          </Button>
        )}
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-60">
        <DropdownMenuLabel className="text-2xs">{t("browser.runningDevServers")}</DropdownMenuLabel>
        {servers.isLoading && (
          <div className="px-2 py-1.5 text-2xs text-muted-foreground">
            {t("browser.lookingDevServers")}
          </div>
        )}
        {servers.data?.servers.length === 0 && (
          <div className="px-2 py-1.5 text-2xs text-muted-foreground">
            {t("browser.noDevServers")}
          </div>
        )}
        {servers.data?.servers.map((s) => (
          <DropdownMenuItem key={s.port} className="text-xs" onSelect={() => launch(s.port, s.url)}>
            <span className={cn("size-1.5 rounded-full bg-status-done")} />
            <span className="font-mono">{s.url.replace(/^https?:\/\//, "")}</span>
            {s.pid !== null && (
              <span className="ml-auto text-3xs text-muted-foreground">pid {s.pid}</span>
            )}
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
