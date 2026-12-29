import { useNavigate, useRouter } from "@tanstack/react-router";
import { X } from "lucide-react";
import { useEffect } from "react";
import { Hotkey } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useI18n } from "@/lib/i18n";
import { resolveResponsiveSnapshot } from "@/lib/responsive-tier";
import {
  formatCombo,
  isMacPlatform,
  isTyping,
  matchesCombo,
  SHORTCUTS,
  type ShortcutId,
} from "@/lib/shortcuts";
import { useToggleRightPanel } from "@/lib/side-chat";
import { useComposerStore } from "@/stores/composer";
import { useLiveSurfaceStore } from "@/stores/live-surface";
import { type RightTab, useLayoutStore } from "@/stores/layout";
import { useThemeStore } from "@/stores/theme";
import { useUiStore } from "@/stores/ui";

const tabs: Record<string, RightTab> = {
  tab1: "diff",
  tab2: "files",
  tab3: "browser",
  tab5: "github",
  tab6: "details",
};

/** Bind app-wide shortcuts. Composer-only shortcuts are handled in the composer. */
export function useGlobalShortcuts() {
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const togglePanel = useToggleRightPanel();
  useEffect(() => {
    const handlers: Partial<Record<ShortcutId, () => void>> = {
      palette: () => useUiStore.getState().setPaletteOpen(!useUiStore.getState().paletteOpen),
      help: () => useUiStore.getState().setShortcutsOpen(true),
      theme: () => useThemeStore.getState().toggle(),
      settings: () => {
        const pathname = router?.state.location.pathname ?? window.location.pathname;
        const replace = pathname === "/settings" || pathname.startsWith("/settings/");
        void navigate({ to: "/settings/$section", params: { section: "general" }, replace });
      },
      inbox: () => void navigate({ to: "/inbox" }),
      filterSidebar: () => {
        if (document.querySelector('[data-testid="app-sidebar"]')) {
          window.dispatchEvent(new CustomEvent("nara:open-sidebar-filter"));
          requestAnimationFrame(() => {
            const input = document.querySelector<HTMLInputElement>(
              '[data-testid="sidebar-filter-input"]',
            );
            input?.focus();
            input?.select();
          });
          return;
        }
        const snapshot = resolveResponsiveSnapshot({
          width: window.innerWidth,
          height: window.innerHeight,
          coarse:
            typeof window.matchMedia === "function" &&
            window.matchMedia("(pointer: coarse)").matches,
        });
        if (snapshot.drawerNav || snapshot.railNav) {
          useUiStore.getState().setSidebarFilterPending(true);
          useUiStore.getState().setNavOpen(true);
          return;
        }
        const pathname = router?.state.location.pathname ?? window.location.pathname;
        if (pathname === "/settings" || pathname.startsWith("/settings/")) {
          return;
        }
        const layout = useLayoutStore.getState();
        if (layout.sidebarCollapsed) {
          useUiStore.getState().setSidebarFilterPending(true);
          layout.toggleSidebar();
        }
      },
      sidebar: () => {
        const live = useLiveSurfaceStore.getState();
        if (live.open && (live.autoCollapsedSidebar || live.sidebarForceExpanded)) {
          live.setSidebarForceExpanded(!live.sidebarForceExpanded);
          return;
        }
        useLayoutStore.getState().toggleSidebar();
      },
      rightPanel: () => togglePanel(),
      focusComposer: () => useComposerStore.getState().focus(),
    };
    for (const [id, tab] of Object.entries(tabs)) {
      handlers[id as ShortcutId] = () => useLayoutStore.getState().openRightTab(tab);
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      const typing = isTyping(e.target);
      for (const s of SHORTCUTS) {
        const handler = handlers[s.id];
        if (!handler || !matchesCombo(e, s.combo)) continue;
        const singleKey = !s.combo.includes("mod") && !s.combo.includes("alt");
        if (typing && (singleKey || (e.altKey && e.key === "Dead"))) continue;
        e.preventDefault();
        if (!e.repeat) handler();
        return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigate, router, togglePanel]);
}

/** A grouped list of shortcuts, used by the dialog and Settings. */
export function ShortcutList() {
  const { t } = useI18n();
  const groups = ["General", "Navigation", "Panels", "Composer"] as const;
  const activeOsLabel = isMacPlatform() ? t("shortcuts.osMac") : t("shortcuts.osOther");
  return (
    <div className="space-y-4">
      <p className="text-2xs font-medium text-muted-foreground">
        {t("shortcuts.activeOs", { os: activeOsLabel })}
      </p>
      <div className="grid gap-5 sm:grid-cols-2">
        {groups.map((g) => (
          <div key={g}>
            <div className="mb-1.5 font-mono text-3xs font-semibold tracking-[0.085em] text-muted-foreground uppercase">
              {t(`shortcuts.group.${g}`)}
            </div>
            <div className="divide-y divide-[var(--line,var(--border))] rounded-[var(--r-lg,12px)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] shadow-[inset_0_1px_0_var(--hl)]">
              {SHORTCUTS.filter((s) => s.group === g).map((s) => (
                <div
                  key={s.id}
                  className="flex items-center justify-between gap-2 px-3 py-2 text-[length:var(--t-ui)]"
                >
                  <span className="text-foreground/90">{t(`shortcuts.item.${s.id}`)}</span>
                  <Hotkey keys={formatCombo(s.combo)} />
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
      <p className="text-2xs text-muted-foreground">{t("shortcuts.footnote")}</p>
    </div>
  );
}

export function ShortcutsDialog() {
  const open = useUiStore((s) => s.shortcutsOpen);
  const setOpen = useUiStore((s) => s.setShortcutsOpen);
  const { t } = useI18n();
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent showCloseButton={false} className="max-h-[85dvh] overflow-y-auto sm:max-w-3xl">
        <DialogHeader className="pr-12">
          <DialogTitle>{t("shortcuts.title")}</DialogTitle>
          <DialogDescription>{t("shortcuts.description")}</DialogDescription>
        </DialogHeader>
        <DialogClose asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            data-testid="shortcuts-dialog-close-btn"
            className="absolute top-2 right-2 size-11 min-h-11 min-w-11"
          >
            <X className="size-4" />
            <span className="sr-only">{t("common.close")}</span>
          </Button>
        </DialogClose>
        <ShortcutList />
      </DialogContent>
    </Dialog>
  );
}
