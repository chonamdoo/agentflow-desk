import { ChevronDown, Maximize2, Minimize2, Monitor, Smartphone, X } from "lucide-react";
import { type ReactNode, useCallback, useRef, useState } from "react";
import { create } from "zustand";
import { cn } from "@/lib/utils";

export type NaraPipKind = "emulator" | "simulator" | "browser";

export interface NaraPipItem {
  id: string;
  sessionId: string;
  name: string;
  kind: NaraPipKind;
  subtitle?: string;
  preview?: ReactNode;
  previewUrl?: string;
}

interface NaraPipState {
  item: NaraPipItem | null;
  collapsed: boolean;
  wide: boolean;
  setPip: (item: NaraPipItem | null) => void;
  setCollapsed: (collapsed: boolean) => void;
  toggleCollapsed: () => void;
  toggleWide: () => void;
  clearPip: () => void;
}

export const useNaraPipStore = create<NaraPipState>((set) => ({
  item: null,
  collapsed: false,
  wide: false,
  setPip: (item) => set({ item, collapsed: false }),
  setCollapsed: (collapsed) => set({ collapsed }),
  toggleCollapsed: () => set((s) => ({ collapsed: !s.collapsed })),
  toggleWide: () => set((s) => ({ wide: !s.wide })),
  clearPip: () => set({ item: null, collapsed: false, wide: false }),
}));

export function getNaraPipKindLabel(kind: NaraPipKind, lang: "ko" | "en" = "ko"): string {
  if (lang === "en") {
    return kind === "emulator" ? "Emulator" : kind === "simulator" ? "Simulator" : "Browser";
  }
  return kind === "emulator" ? "에뮬레이터" : kind === "simulator" ? "시뮬레이터" : "브라우저";
}

export interface NaraOverviewRow {
  id: string;
  label: string;
  meta?: string;
  statusLabel?: string;
  statusContent?: ReactNode;
  statusTone?: "default" | "go" | "warn" | "done";
  testId?: string;
  onSelect?: () => void;
}

export interface NaraOverviewSection {
  id: string;
  title?: string;
  items: readonly NaraOverviewRow[];
  initialCount?: number;
  headerAction?: ReactNode;
  hideCount?: boolean;
  countLabel?: string;
  body?: ReactNode;
}

function useScrollFades() {
  const elRef = useRef<HTMLDivElement | null>(null);
  const contentRef = useRef<HTMLDivElement | null>(null);
  const [fades, setFades] = useState({ up: false, down: false });

  const measure = useCallback(() => {
    const el = elRef.current;
    if (!el) return;
    const up = el.scrollTop > 1;
    const down = el.scrollTop + el.clientHeight < el.scrollHeight - 1;
    setFades((prev) => (prev.up === up && prev.down === down ? prev : { up, down }));
  }, []);

  const ref = useCallback(
    (node: HTMLDivElement | null) => {
      elRef.current = node;
      if (!node) return;
      measure();
      const observer =
        typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => measure()) : null;
      observer?.observe(node);
      if (contentRef.current) observer?.observe(contentRef.current);
      return () => observer?.disconnect();
    },
    [measure],
  );

  const innerRef = useCallback(
    (node: HTMLDivElement | null) => {
      contentRef.current = node;
      if (!node) return;
      measure();
      const observer =
        typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => measure()) : null;
      observer?.observe(node);
      return () => observer?.disconnect();
    },
    [measure],
  );

  return { ref, innerRef, fades, measure };
}

export function NaraOverviewCard({
  sections,
  headerContent,
  expandLabel,
  collapseLabel = "접기",
  className,
}: {
  sections: readonly NaraOverviewSection[];
  headerContent?: ReactNode;
  expandLabel?: (count: number) => string;
  collapseLabel?: string;
  className?: string;
}) {
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const { ref, innerRef, fades, measure } = useScrollFades();
  const visibleSections = sections.filter(
    (section) => section.items.length > 0 || Boolean(section.body),
  );

  if (visibleSections.length === 0 && !headerContent) return null;

  return (
    <aside data-part="dock" data-testid="nara-overview-card" className={cn("nara-ov0", className)}>
      <div
        ref={ref}
        onScroll={measure}
        data-testid="nara-overview-scroll"
        data-fade-up={fades.up ? "true" : "false"}
        data-fade-down={fades.down ? "true" : "false"}
        className={cn("nara-ovs", fades.up && "fup", fades.down && "fdn")}
      >
        <div ref={innerRef}>
          {headerContent}
          {visibleSections.map((section) => {
            const limit = section.initialCount ?? 3;
            const isExpanded = Boolean(expanded[section.id]);
            const shown = isExpanded ? section.items : section.items.slice(0, limit);
            const hiddenCount = section.items.length - limit;

            return (
              <section key={section.id} data-overview-section={section.id}>
                {(section.title || section.headerAction) && (
                  <div className="mb-1 flex items-center justify-between px-2">
                    <h3 className="flex items-center gap-1.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg4)]">
                      {section.title && <span>{section.title}</span>}
                      {!section.hideCount && section.items.length > 0 && (
                        <span className="tabular-nums">
                          {section.countLabel ?? section.items.length}
                        </span>
                      )}
                    </h3>
                    {section.headerAction}
                  </div>
                )}
                {section.body}
                {section.items.length > 0 && (
                  <div className="flex flex-col gap-0.5">
                    {shown.map((item) => (
                      <button
                        key={item.id}
                        type="button"
                        data-testid={item.testId}
                        title={item.label}
                        onClick={item.onSelect}
                        disabled={!item.onSelect}
                        className="nara-row min-h-8 gap-2 px-2 py-1 text-[length:var(--t-ui)] disabled:cursor-default"
                      >
                        <span className="min-w-0 flex-1">
                          <b className="block truncate font-normal text-[var(--fg2)]">
                            {item.label}
                          </b>
                          {item.meta && (
                            <small className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                              {item.meta}
                            </small>
                          )}
                        </span>
                        {item.statusContent ? (
                          <span className="shrink-0">{item.statusContent}</span>
                        ) : (
                          item.statusLabel && (
                            <em
                              className={cn(
                                "shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-2 py-0.5 text-[length:var(--t-2xs)] not-italic text-[var(--fg3)]",
                                item.statusTone === "go" && "text-[var(--fg)]",
                                item.statusTone === "warn" && "text-[var(--failed)]",
                                item.statusTone === "done" && "text-[var(--fg4)]",
                              )}
                            >
                              {item.statusLabel}
                            </em>
                          )
                        )}
                      </button>
                    ))}
                    {hiddenCount > 0 && (
                      <button
                        type="button"
                        aria-expanded={isExpanded}
                        data-testid={`nara-overview-toggle-${section.id}`}
                        onClick={() => {
                          setExpanded((prev) => ({ ...prev, [section.id]: !isExpanded }));
                          requestAnimationFrame(measure);
                        }}
                        className="nara-row min-h-8 gap-2 px-2 py-1 text-[length:var(--t-ui)] text-[var(--fg3)]"
                      >
                        <ChevronDown
                          aria-hidden="true"
                          className={cn(
                            "size-3.5 shrink-0 transition-transform duration-[var(--dur-1)]",
                            isExpanded && "rotate-180",
                          )}
                        />
                        <span className="flex-1 text-[length:var(--t-ui)]">
                          {isExpanded
                            ? collapseLabel
                            : expandLabel
                              ? expandLabel(hiddenCount)
                              : `더 보기 (${hiddenCount})`}
                        </span>
                      </button>
                    )}
                  </div>
                )}
              </section>
            );
          })}
        </div>
      </div>
    </aside>
  );
}

export function NaraPip({
  item,
  collapsed,
  wide,
  lang = "ko",
  onToggleCollapse,
  onToggleWide,
  onExpand,
  onClose,
  className,
}: {
  item: NaraPipItem;
  collapsed: boolean;
  wide?: boolean;
  lang?: "ko" | "en";
  onToggleCollapse: () => void;
  onToggleWide?: () => void;
  onExpand?: () => void;
  onClose?: () => void;
  className?: string;
}) {
  const kindLabel = item.subtitle ?? getNaraPipKindLabel(item.kind, lang);
  const showSubtitle = !collapsed && kindLabel && kindLabel !== item.name;
  const Icon = item.kind === "browser" ? Monitor : Smartphone;

  return (
    <div
      data-part="view"
      data-testid="nara-pip"
      data-pip-collapsed={collapsed ? "true" : "false"}
      data-pip-kind={item.kind}
      className={cn("nara-pip", wide && !collapsed && "w", collapsed && "mn", className)}
    >
      <div className="nara-pip-head">
        <button
          type="button"
          onClick={onToggleCollapse}
          aria-expanded={!collapsed}
          data-testid="nara-pip-toggle"
          className="nara-focus-inset flex min-w-0 flex-1 items-center gap-2 rounded-[var(--r-md)] px-1.5 py-1 text-left hover:bg-[var(--hov)]"
        >
          <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <b className="block truncate font-medium">{item.name}</b>
            {showSubtitle && (
              <small className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {kindLabel}
              </small>
            )}
          </span>
        </button>
        {!collapsed && onToggleWide && (
          <button
            type="button"
            onClick={onToggleWide}
            data-nara-pip-size-toggle=""
            aria-label={
              wide
                ? lang === "ko"
                  ? "작게 보기"
                  : "Compact preview"
                : lang === "ko"
                  ? "넓게 보기"
                  : "Wide preview"
            }
            className="nara-focus-inset grid size-7 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            {wide ? (
              <Minimize2 className="size-3.5" aria-hidden="true" />
            ) : (
              <Maximize2 className="size-3.5" aria-hidden="true" />
            )}
          </button>
        )}
        {onClose && (
          <button
            type="button"
            onClick={onClose}
            aria-label={lang === "ko" ? "작은 화면 닫기" : "Close mini preview"}
            data-testid="nara-pip-close"
            className="nara-focus-inset grid size-7 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <X className="size-3.5" aria-hidden="true" />
          </button>
        )}
      </div>
      {!collapsed && (
        <button
          type="button"
          onClick={onExpand ?? onToggleCollapse}
          data-testid="nara-pip-body"
          className="nara-pip-body nara-focus-inset overflow-hidden bg-[var(--sunk)] text-left"
        >
          {item.preview ? (
            item.preview
          ) : item.previewUrl ? (
            <img
              src={item.previewUrl}
              alt={item.name}
              className="block h-28 w-full object-cover object-top"
            />
          ) : (
            <div className="flex h-28 flex-col items-center justify-center gap-1 p-3 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              <Icon className="size-5" aria-hidden="true" />
              <span>{kindLabel}</span>
            </div>
          )}
        </button>
      )}
    </div>
  );
}

export function NaraPipStrip({
  item,
  lang = "ko",
  onOpen,
  className,
}: {
  item: NaraPipItem;
  lang?: "ko" | "en";
  onOpen: () => void;
  className?: string;
}) {
  const Icon = item.kind === "browser" ? Monitor : Smartphone;
  const kindLabel = item.subtitle ?? getNaraPipKindLabel(item.kind, lang);
  const label = kindLabel && kindLabel !== item.name ? `${item.name} · ${kindLabel}` : item.name;

  return (
    <button
      type="button"
      onClick={onOpen}
      data-testid="nara-pip-strip"
      className={cn("nara-pst nara-pst-nrw nara-focus-inset", className)}
    >
      <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
      <span className="min-w-0 flex-1 truncate">{label}</span>
      <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
        {lang === "ko" ? "열기" : "Open"}
      </span>
    </button>
  );
}

export function NaraRightStack({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div data-testid="nara-rstack" className={cn("nara-rstack", className)}>
      {children}
    </div>
  );
}
