import { cn } from "cn";
import {
  Bot,
  Clock,
  Copy,
  Globe,
  HardDrive,
  Layers,
  Plus,
  Search,
  Sparkles,
  Terminal,
  Upload,
} from "lucide-react";
import { type KeyboardEvent, useMemo, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { Button } from "../ui/button";
import {
  type StudioCategory,
  type StudioDeliverableItem,
  type StudioEffortLevel,
  type StudioModelOption,
  type StudioPaletteKey,
  type StudioSessionItem,
  StudioSessionView,
  type StudioSignOffPayload,
  type StudioVisualEvidenceItem,
} from "./studio-session-view";
import { type StudioVaultEntry, StudioVaultTab } from "./studio-vault-tab";

export type StudioHubTab = "studios" | "recipes" | "sessions" | "vault" | "hq";

export type StudioFilterKey = StudioCategory | "all" | "active";

export interface StudioBotRecipeCard {
  id: string;
  name: string;
  category: StudioCategory;
  description: string;
  targetPlatforms: readonly string[];
  locales: readonly string[];
  pipelineStages: readonly string[];
  artifactFilenames: readonly string[];
  qaChecks: readonly string[];
  isBuiltIn: boolean;
}

export interface StudioCardItem {
  id: string;
  name: string;
  category: StudioCategory;
  description: string;
  isTemplate: boolean;
  thumbnailDataUrl: string | null;
  thumbnailPalette: StudioPaletteKey;
  channelCount: number;
  activeCount: number;
  tags: readonly string[];
  lastActiveAt: string;
}

export interface StudioHubProps {
  studios: readonly StudioCardItem[];
  recipes?: readonly StudioBotRecipeCard[];
  sessionsByStudio?: Readonly<Record<string, readonly StudioSessionItem[]>>;
  evidenceBySession?: Readonly<Record<string, readonly StudioVisualEvidenceItem[]>>;
  deliverables?: readonly StudioVaultEntry[];
  initialTab?: StudioHubTab;
  activeTab?: StudioHubTab;
  onTabChange?: (tab: StudioHubTab) => void;
  defaultReviewer?: string;
  readOnly?: boolean;
  allowRecheck?: boolean;
  canRunBotCommand?: boolean;
  availableModels?: readonly StudioModelOption[];
  now?: Date;
  onSelectStudio?: (studioId: string) => void;
  onCreateStudio?: () => void;
  onOpenBackup?: () => void;
  onOpenBotCommand?: () => void;
  onImportRecipe?: () => void;
  onCreateFromRecipe?: (recipeId: string) => void;
  onCloneRecipe?: (recipeId: string) => void;
  onSendMessage?: (
    studioId: string,
    sessionId: string,
    payload: { text: string; model: string; effort: StudioEffortLevel },
  ) => void;
  onStopSession?: (studioId: string, sessionId: string) => void;
  onAttachImage?: (studioId: string, sessionId: string, file: File) => void;
  onSignOff?: (
    studioId: string,
    artifactId: string,
    payload: StudioSignOffPayload,
  ) => void | Promise<void>;
}

const TOP_NAV_TABS: ReadonlyArray<{ id: StudioHubTab; label: string }> = [
  { id: "studios", label: "스튜디오" },
  { id: "recipes", label: "레시피" },
  { id: "sessions", label: "세션" },
  { id: "vault", label: "창고" },
  { id: "hq", label: "본부" },
];

const CATEGORY_LABELS: Record<StudioCategory, string> = {
  shorts: "쇼츠",
  longform: "롱폼",
  blog_cardnews: "카드뉴스·블로그",
  sns_marketing: "SNS·마케팅",
  research_ops: "리서치·운영",
  development: "개발",
  custom: "커스텀",
};

const STUDIO_PALETTE_CLASSES: Record<StudioPaletteKey, string> = {
  sunset: "from-rose-500/80 via-orange-500/70 to-amber-400/70",
  ocean: "from-blue-600/80 via-sky-500/70 to-cyan-400/70",
  forest: "from-emerald-600/80 via-teal-500/70 to-lime-400/70",
  berry: "from-rose-600/80 via-pink-500/70 to-amber-400/70",
  slate: "from-slate-700/85 via-blue-600/70 to-teal-500/70",
  violet: "from-blue-950/80 via-slate-600/70 to-blue-300/70",
  stone: "from-zinc-700/80 via-stone-600/70 to-amber-500/60",
};

const PLATFORM_LABELS: Record<string, string> = {
  youtube_shorts: "유튜브 쇼츠",
  youtube_longform: "유튜브 롱폼",
  instagram: "인스타",
  threads: "스레드",
  tiktok: "틱톡",
  naver_blog: "네이버 블로그",
  x: "X",
  telegram: "텔레그램",
  slack: "슬랙",
  web: "웹",
  custom: "커스텀",
};

const SAFE_THUMB_DATA_URL_RE = /^data:image\/(?:png|jpeg|webp);base64,[A-Za-z0-9+/]+=*$/;

function isSafeThumbnail(url: string | null): url is string {
  return typeof url === "string" && SAFE_THUMB_DATA_URL_RE.test(url);
}

function formatLastActive(iso: string, now: Date): string {
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) return iso;
  const diffMin = Math.max(0, Math.floor((now.getTime() - parsed) / 60_000));
  if (diffMin < 1) return "방금 전";
  if (diffMin < 60) return `${diffMin}분 전`;
  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) return `${diffHours}시간 전`;
  const diffDays = Math.floor(diffHours / 24);
  if (diffDays < 7) return `${diffDays}일 전`;
  return iso.slice(0, 10);
}

export function StudioHub({
  studios,
  recipes = [],
  sessionsByStudio = {},
  evidenceBySession = {},
  deliverables = [],
  initialTab = "studios",
  activeTab: controlledTab,
  onTabChange,
  defaultReviewer = "",
  readOnly = false,
  allowRecheck = true,
  canRunBotCommand = true,
  now = new Date(),
  onSelectStudio,
  onCreateStudio,
  onOpenBackup,
  onOpenBotCommand,
  onImportRecipe,
  onCreateFromRecipe,
  onCloneRecipe,
  onSendMessage,
  onStopSession,
  onAttachImage,
  onSignOff,
  availableModels,
}: StudioHubProps) {
  const { t } = useI18n();
  const [uncontrolledTab, setUncontrolledTab] = useState<StudioHubTab>(initialTab);
  const activeTab = controlledTab ?? uncontrolledTab;
  const setActiveTab = (nextTab: StudioHubTab) => {
    setUncontrolledTab(nextTab);
    onTabChange?.(nextTab);
  };
  const [activeFilter, setActiveFilter] = useState<StudioFilterKey>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [recipeCategory, setRecipeCategory] = useState<StudioCategory | "all">("all");
  const [recipePlatform, setRecipePlatform] = useState<string>("all");
  const [recipeLocale, setRecipeLocale] = useState<string>("all");
  const [recipeSearch, setRecipeSearch] = useState("");
  const [selectedStudioId, setSelectedStudioId] = useState<string | null>(studios[0]?.id ?? null);
  const [selectedSessionId, setSelectedSessionId] = useState<string | null>(null);
  const tabButtonRefs = useRef<Partial<Record<StudioHubTab, HTMLButtonElement | null>>>({});

  const counts = useMemo(() => {
    const byCategory: Record<StudioCategory, number> = {
      shorts: 0,
      longform: 0,
      blog_cardnews: 0,
      sns_marketing: 0,
      research_ops: 0,
      development: 0,
      custom: 0,
    };
    let activeStudios = 0;
    for (const studio of studios) {
      byCategory[studio.category] += 1;
      if (studio.activeCount > 0) activeStudios += 1;
    }
    return {
      all: studios.length,
      active: activeStudios,
      byCategory,
    };
  }, [studios]);

  const filterPills = useMemo(() => {
    const base: Array<{ id: StudioFilterKey; label: string; count: number }> = [
      { id: "all", label: "전체", count: counts.all },
      { id: "shorts", label: "쇼츠", count: counts.byCategory.shorts },
      { id: "longform", label: "롱폼", count: counts.byCategory.longform },
      { id: "blog_cardnews", label: "카드뉴스·블로그", count: counts.byCategory.blog_cardnews },
      { id: "sns_marketing", label: "SNS·마케팅", count: counts.byCategory.sns_marketing },
      { id: "research_ops", label: "리서치·운영", count: counts.byCategory.research_ops },
      { id: "active", label: "진행 중", count: counts.active },
    ];
    if (counts.byCategory.development > 0) {
      base.push({ id: "development", label: "개발", count: counts.byCategory.development });
    }
    if (counts.byCategory.custom > 0) {
      base.push({ id: "custom", label: "커스텀", count: counts.byCategory.custom });
    }
    return base;
  }, [counts]);

  const filteredStudios = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return studios.filter((studio) => {
      if (activeFilter === "active" && studio.activeCount <= 0) return false;
      if (activeFilter !== "all" && activeFilter !== "active" && studio.category !== activeFilter) {
        return false;
      }
      if (q) {
        const hay = [
          studio.name,
          studio.description,
          CATEGORY_LABELS[studio.category],
          studio.category,
          ...studio.tags,
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [studios, activeFilter, searchQuery]);

  const recipePlatforms = useMemo(() => {
    const set = new Set<string>();
    for (const r of recipes) {
      for (const p of r.targetPlatforms) set.add(p);
    }
    return Array.from(set);
  }, [recipes]);

  const recipeLocales = useMemo(() => {
    const set = new Set<string>();
    for (const r of recipes) {
      for (const l of r.locales) set.add(l);
    }
    return Array.from(set);
  }, [recipes]);

  const filteredRecipes = useMemo(() => {
    const q = recipeSearch.trim().toLowerCase();
    return recipes.filter((recipe) => {
      if (recipeCategory !== "all" && recipe.category !== recipeCategory) return false;
      if (recipePlatform !== "all" && !recipe.targetPlatforms.includes(recipePlatform)) {
        return false;
      }
      if (recipeLocale !== "all" && !recipe.locales.includes(recipeLocale)) return false;
      if (q) {
        const hay = [
          recipe.id,
          recipe.name,
          recipe.description,
          ...recipe.targetPlatforms,
          ...recipe.locales,
          ...recipe.pipelineStages,
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [recipes, recipeCategory, recipePlatform, recipeLocale, recipeSearch]);

  const selectedStudio = studios.find((item) => item.id === selectedStudioId) ?? studios[0] ?? null;
  const selectedSessions = selectedStudio ? (sessionsByStudio[selectedStudio.id] ?? []) : [];
  const activeSession =
    selectedSessions.find((item) => item.id === selectedSessionId) ?? selectedSessions[0] ?? null;
  const activeEvidence = activeSession ? (evidenceBySession[activeSession.id] ?? []) : [];
  const activeStudioDeliverables: StudioDeliverableItem[] = selectedStudio
    ? deliverables
        .filter((entry) => entry.deliverable.studioId === selectedStudio.id)
        .map((entry) => entry.deliverable)
    : [];

  const unverifiedTotal = deliverables.filter((entry) => !entry.deliverable.verified).length;

  const openStudioSession = (studioId: string) => {
    setSelectedStudioId(studioId);
    setSelectedSessionId(sessionsByStudio[studioId]?.[0]?.id ?? null);
    setActiveTab("sessions");
    onSelectStudio?.(studioId);
  };

  const handleTabKeyDown = (event: KeyboardEvent<HTMLButtonElement>, currentIndex: number) => {
    let nextIndex: number | null = null;
    if (event.key === "ArrowRight") {
      nextIndex = (currentIndex + 1) % TOP_NAV_TABS.length;
    } else if (event.key === "ArrowLeft") {
      nextIndex = (currentIndex - 1 + TOP_NAV_TABS.length) % TOP_NAV_TABS.length;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = TOP_NAV_TABS.length - 1;
    }
    if (nextIndex === null) return;
    event.preventDefault();
    const nextTab = TOP_NAV_TABS[nextIndex];
    if (nextTab) {
      setActiveTab(nextTab.id);
      tabButtonRefs.current[nextTab.id]?.focus();
    }
  };

  return (
    <div data-testid="studio-hub" className="flex flex-col gap-5">
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border pb-3">
        <div
          role="tablist"
          aria-label="스튜디오 상위 탐색"
          className="inline-flex flex-wrap items-center gap-0.5 rounded-full bg-[var(--sunk,var(--muted))] p-[3px] shadow-[inset_0_0_0_1px_var(--line,var(--border))]"
        >
          {TOP_NAV_TABS.map((tab, index) => {
            const selected = activeTab === tab.id;
            return (
              <button
                key={tab.id}
                ref={(el) => {
                  tabButtonRefs.current[tab.id] = el;
                }}
                id={`studio-tab-${tab.id}`}
                type="button"
                role="tab"
                aria-selected={selected}
                aria-controls={`studio-panel-${tab.id}`}
                tabIndex={selected ? 0 : -1}
                onKeyDown={(e) => handleTabKeyDown(e, index)}
                onClick={() => setActiveTab(tab.id)}
                className={cn(
                  "rounded-full px-3.5 py-1 text-xs font-medium transition-colors",
                  selected
                    ? "bg-[var(--s2,var(--card))] text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_1px_2px_oklch(0_0_0/24%)]"
                    : "text-muted-foreground hover:text-foreground",
                )}
              >
                {tab.label}
              </button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {onOpenBackup && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="studio-open-backup-btn"
              onClick={onOpenBackup}
            >
              <HardDrive className="size-3.5" />
              {t("studios.backup.title")}
            </Button>
          )}
          {onOpenBotCommand && (
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="studio-open-command-btn"
              disabled={!canRunBotCommand}
              title={!canRunBotCommand ? t("studios.unavailable") : undefined}
              onClick={onOpenBotCommand}
            >
              <Terminal className="size-3.5" />
              {t("studios.command.title")}
            </Button>
          )}
          {onCreateStudio && (
            <Button type="button" size="sm" disabled={readOnly} onClick={onCreateStudio}>
              <Plus className="size-3.5" />새 스튜디오
            </Button>
          )}
        </div>
      </header>

      {activeTab === "studios" && (
        <section
          id="studio-panel-studios"
          role="tabpanel"
          aria-labelledby="studio-tab-studios"
          className="flex flex-col gap-4"
        >
          <div className="flex flex-col gap-3 md:flex-row md:items-center md:justify-between">
            <fieldset
              aria-label="스튜디오 카테고리 필터"
              className="m-0 flex flex-wrap items-center gap-1.5 border-0 p-0"
            >
              {filterPills.map((pill) => {
                const active = activeFilter === pill.id;
                return (
                  <button
                    key={pill.id}
                    type="button"
                    aria-pressed={active}
                    onClick={() => setActiveFilter(pill.id)}
                    className={cn(
                      "inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs font-medium transition-colors",
                      active
                        ? "border-transparent bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                        : "border-border bg-[var(--s1,var(--card))] text-foreground hover:bg-[var(--s2,var(--accent))]",
                    )}
                  >
                    <span>{pill.label}</span>
                    <span
                      className={cn(
                        "rounded-full px-1.5 py-0.2 font-mono text-[11px] tabular-nums",
                        active
                          ? "bg-[var(--action-ink,var(--background))]/18 text-[var(--action-ink,var(--background))]"
                          : "bg-[var(--s2,var(--muted))] text-muted-foreground",
                      )}
                    >
                      {pill.count}
                    </span>
                  </button>
                );
              })}
            </fieldset>

            <label className="relative flex w-full items-center md:w-72">
              <Search className="pointer-events-none absolute left-2.5 size-3.5 text-muted-foreground" />
              <input
                type="search"
                aria-label="스튜디오 검색"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="카테고리·채널·설명으로 찾기"
                className="h-8 w-full rounded-[var(--r-md,9px)] border border-border bg-[var(--sunk,var(--background))] pl-8 pr-3 text-xs outline-none focus-visible:border-ring"
              />
            </label>
          </div>

          {filteredStudios.length === 0 ? (
            <div className="rounded-[var(--r-xl,16px)] border border-dashed border-border bg-card/50 p-10 text-center text-sm text-muted-foreground">
              검색 조건에 맞는 스튜디오가 없습니다.
            </div>
          ) : (
            <div
              data-testid="studio-card-grid"
              className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3"
            >
              {filteredStudios.map((studio) => {
                const paletteClass =
                  STUDIO_PALETTE_CLASSES[studio.thumbnailPalette] ?? STUDIO_PALETTE_CLASSES.stone;
                return (
                  <article
                    key={studio.id}
                    data-testid={`studio-card-${studio.id}`}
                    className="group flex flex-col overflow-hidden rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))] transition-shadow hover:shadow-[var(--lift-2,inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_6px_18px_-6px_oklch(0_0_0/36%))]"
                  >
                    <button
                      type="button"
                      onClick={() => openStudioSession(studio.id)}
                      className="flex flex-1 flex-col text-left"
                    >
                      <div className="relative h-28 w-full overflow-hidden">
                        {isSafeThumbnail(studio.thumbnailDataUrl) ? (
                          <img
                            src={studio.thumbnailDataUrl}
                            alt={studio.name}
                            className="h-full w-full object-cover"
                          />
                        ) : (
                          <div
                            className={cn(
                              "flex h-full w-full items-end bg-gradient-to-br p-3",
                              paletteClass,
                            )}
                          >
                            <span className="inline-flex items-center gap-1 rounded-full bg-black/35 px-2 py-0.5 text-[11px] font-medium text-white backdrop-blur-xs">
                              <Sparkles className="size-3" />
                              {CATEGORY_LABELS[studio.category]}
                            </span>
                          </div>
                        )}

                        {studio.activeCount > 0 && (
                          <span
                            data-testid={`studio-active-badge-${studio.id}`}
                            className="absolute right-2.5 top-2.5 inline-flex items-center gap-1 rounded-full bg-status-done px-2.5 py-0.5 text-[11px] font-semibold text-white shadow-xs"
                          >
                            진행 중 {studio.activeCount}
                          </span>
                        )}
                      </div>

                      <div className="flex flex-1 flex-col gap-2 p-3.5">
                        <div className="flex items-center justify-between gap-2">
                          <h3 className="truncate text-sm font-semibold text-foreground">
                            {studio.name}
                          </h3>
                        </div>
                        <p className="line-clamp-2 text-xs text-muted-foreground">
                          {studio.description}
                        </p>
                        <div className="mt-auto flex items-center justify-between gap-2 pt-2 text-[11px] text-muted-foreground">
                          <span className="inline-flex items-center gap-1">
                            <Layers className="size-3" />
                            채널 {studio.channelCount}개
                          </span>
                          <span className="inline-flex items-center gap-1">
                            <Clock className="size-3" />
                            {formatLastActive(studio.lastActiveAt, now)}
                          </span>
                        </div>
                      </div>
                    </button>
                  </article>
                );
              })}
            </div>
          )}
        </section>
      )}

      {activeTab === "recipes" && (
        <section
          id="studio-panel-recipes"
          role="tabpanel"
          aria-labelledby="studio-tab-recipes"
          data-testid="studio-recipes-tab"
          className="flex flex-col gap-4"
        >
          <div className="flex flex-col gap-3 rounded-[var(--r-xl,16px)] border border-border bg-card p-4 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Bot className="size-4 text-[var(--ember,var(--primary))]" />
                <h2 className="text-sm font-semibold">
                  봇 레시피 카탈로그 ({filteredRecipes.length})
                </h2>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                {onImportRecipe && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid="studio-import-recipe-btn"
                    disabled={readOnly}
                    onClick={onImportRecipe}
                  >
                    <Upload className="size-3.5" />
                    {t("studios.recipes.import")}
                  </Button>
                )}
                <label className="relative flex w-full items-center sm:w-72">
                  <Search className="pointer-events-none absolute left-2.5 size-3.5 text-muted-foreground" />
                  <input
                    type="search"
                    aria-label="레시피 검색"
                    value={recipeSearch}
                    onChange={(e) => setRecipeSearch(e.target.value)}
                    placeholder="레시피·플랫폼·로캘로 찾기"
                    className="h-8 w-full rounded-[var(--r-md,9px)] border border-border bg-[var(--sunk,var(--background))] pl-8 pr-3 text-xs outline-none focus-visible:border-ring"
                  />
                </label>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <select
                aria-label="레시피 카테고리"
                value={recipeCategory}
                onChange={(e) => setRecipeCategory(e.target.value as StudioCategory | "all")}
                className="h-7 rounded-[var(--r-md,9px)] border border-border bg-[var(--sunk,var(--background))] px-2 text-xs"
              >
                <option value="all">전체 카테고리</option>
                {(Object.keys(CATEGORY_LABELS) as StudioCategory[]).map((cat) => (
                  <option key={cat} value={cat}>
                    {CATEGORY_LABELS[cat]}
                  </option>
                ))}
              </select>

              <select
                aria-label="레시피 플랫폼"
                value={recipePlatform}
                onChange={(e) => setRecipePlatform(e.target.value)}
                className="h-7 rounded-[var(--r-md,9px)] border border-border bg-[var(--sunk,var(--background))] px-2 text-xs"
              >
                <option value="all">전체 플랫폼</option>
                {recipePlatforms.map((platform) => (
                  <option key={platform} value={platform}>
                    {PLATFORM_LABELS[platform] ?? platform}
                  </option>
                ))}
              </select>

              <select
                aria-label="레시피 로캘"
                value={recipeLocale}
                onChange={(e) => setRecipeLocale(e.target.value)}
                className="h-7 rounded-[var(--r-md,9px)] border border-border bg-[var(--sunk,var(--background))] px-2 text-xs"
              >
                <option value="all">전체 언어</option>
                {recipeLocales.map((locale) => (
                  <option key={locale} value={locale}>
                    {locale}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {filteredRecipes.length === 0 ? (
            <div className="rounded-[var(--r-xl,16px)] border border-dashed border-border bg-card/50 p-10 text-center text-xs text-muted-foreground">
              조건에 맞는 봇 레시피가 없습니다.
            </div>
          ) : (
            <div className="grid gap-4 md:grid-cols-2">
              {filteredRecipes.map((recipe) => (
                <article
                  key={recipe.id}
                  data-testid={`recipe-card-${recipe.id}`}
                  className="flex flex-col gap-3 rounded-[var(--r-xl,16px)] border border-border bg-card p-4 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0">
                      <span className="inline-flex items-center rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 text-[11px] font-medium text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
                        {CATEGORY_LABELS[recipe.category]}
                      </span>
                      <h3 className="mt-1 text-sm font-semibold">{recipe.name}</h3>
                    </div>
                    <span className="inline-flex items-center gap-1 rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 text-[11px] text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
                      <Globe className="size-3" />
                      {recipe.locales.join(" · ")}
                    </span>
                  </div>

                  <p className="text-xs text-muted-foreground">{recipe.description}</p>

                  <div className="flex flex-wrap gap-1">
                    {recipe.targetPlatforms.map((platform) => (
                      <span
                        key={platform}
                        className="rounded-full bg-[color-mix(in_oklch,var(--ember,var(--primary))_12%,transparent)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--ember,var(--primary))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--ember,var(--primary))_28%,transparent)]"
                      >
                        {PLATFORM_LABELS[platform] ?? platform}
                      </span>
                    ))}
                  </div>

                  <div className="flex flex-wrap items-center gap-1 text-[11px] text-muted-foreground">
                    {Array.from(new Set(recipe.pipelineStages)).map((stage, idx) => (
                      <span
                        key={`${recipe.id}-stage-${stage}`}
                        className="inline-flex items-center gap-1"
                      >
                        {idx > 0 && <span>→</span>}
                        <span className="rounded bg-muted/60 px-1.5 py-0.5 text-foreground">
                          {stage}
                        </span>
                      </span>
                    ))}
                  </div>

                  <div className="flex flex-wrap gap-1 text-[11px]">
                    {Array.from(new Set(recipe.artifactFilenames)).map((file) => (
                      <span
                        key={`${recipe.id}-file-${file}`}
                        className="rounded-full border border-border px-2 py-0.5 font-mono text-[10px] text-muted-foreground"
                      >
                        {file}
                      </span>
                    ))}
                  </div>

                  <div className="mt-auto flex flex-wrap items-center justify-end gap-2 border-t border-border pt-3">
                    {onCloneRecipe && (
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        disabled={readOnly}
                        onClick={() => onCloneRecipe(recipe.id)}
                      >
                        <Copy className="size-3" />
                        복제·커스터마이즈
                      </Button>
                    )}
                    {onCreateFromRecipe && (
                      <Button
                        type="button"
                        size="xs"
                        disabled={readOnly}
                        onClick={() => onCreateFromRecipe(recipe.id)}
                      >
                        <Plus className="size-3" />이 레시피로 스튜디오 만들기
                      </Button>
                    )}
                  </div>
                </article>
              ))}
            </div>
          )}
        </section>
      )}

      {activeTab === "sessions" && (
        <section
          id="studio-panel-sessions"
          role="tabpanel"
          aria-labelledby="studio-tab-sessions"
          className="flex flex-col gap-3"
        >
          {selectedStudio && selectedSessions.length > 1 && (
            <div
              data-testid="studio-session-switcher"
              className="flex flex-wrap items-center gap-1.5"
            >
              {selectedSessions.map((sessionItem) => {
                const active = activeSession?.id === sessionItem.id;
                return (
                  <button
                    key={sessionItem.id}
                    type="button"
                    aria-pressed={active}
                    onClick={() => setSelectedSessionId(sessionItem.id)}
                    className={cn(
                      "rounded-full border px-3 py-1 text-xs font-medium transition-colors",
                      active
                        ? "border-transparent bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                        : "border-border bg-[var(--s1,var(--card))] text-foreground hover:bg-[var(--s2,var(--accent))]",
                    )}
                  >
                    {sessionItem.title}
                  </button>
                );
              })}
            </div>
          )}

          {selectedStudio && activeSession ? (
            <StudioSessionView
              key={activeSession.id}
              studioName={selectedStudio.name}
              session={activeSession}
              evidence={activeEvidence}
              deliverables={activeStudioDeliverables}
              availableModels={availableModels}
              defaultReviewer={defaultReviewer}
              readOnly={readOnly}
              allowRecheck={allowRecheck}
              onSendMessage={
                onSendMessage
                  ? (payload) => onSendMessage(selectedStudio.id, activeSession.id, payload)
                  : undefined
              }
              onStopSession={
                onStopSession
                  ? (sessionId) => onStopSession(selectedStudio.id, sessionId)
                  : undefined
              }
              onAttachImage={
                onAttachImage
                  ? (file) => onAttachImage(selectedStudio.id, activeSession.id, file)
                  : undefined
              }
              onSignOff={
                onSignOff
                  ? (artifactId, payload) => onSignOff(selectedStudio.id, artifactId, payload)
                  : undefined
              }
            />
          ) : (
            <div className="rounded-xl border border-dashed border-border p-10 text-center text-sm text-muted-foreground">
              선택한 스튜디오에 열려 있는 세션이 없습니다.
            </div>
          )}
        </section>
      )}

      {activeTab === "vault" && (
        <div id="studio-panel-vault" role="tabpanel" aria-labelledby="studio-tab-vault">
          <StudioVaultTab
            entries={deliverables}
            defaultReviewer={defaultReviewer}
            readOnly={readOnly}
            allowRecheck={allowRecheck}
            onSignOff={onSignOff}
          />
        </div>
      )}

      {activeTab === "hq" && (
        <section
          id="studio-panel-hq"
          role="tabpanel"
          aria-labelledby="studio-tab-hq"
          data-testid="studio-hq-tab"
          className="grid gap-3 sm:grid-cols-4"
        >
          <div className="rounded-[var(--r-xl,16px)] border border-border bg-card p-4 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
            <p className="text-3xs font-medium tracking-[0.04em] text-muted-foreground">
              운영 스튜디오
            </p>
            <p className="mt-1.5 text-[25px] leading-tight font-[680] tracking-[-0.02em] tabular-nums">
              {counts.all}
            </p>
          </div>
          <div className="rounded-[var(--r-xl,16px)] border border-border bg-card p-4 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
            <p className="text-3xs font-medium tracking-[0.04em] text-muted-foreground">
              진행 중 스튜디오
            </p>
            <p className="mt-1.5 text-[25px] leading-tight font-[680] tracking-[-0.02em] text-status-done tabular-nums">
              {counts.active}
            </p>
          </div>
          <div className="rounded-[var(--r-xl,16px)] border border-border bg-card p-4 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
            <p className="text-3xs font-medium tracking-[0.04em] text-muted-foreground">
              봇 레시피
            </p>
            <p className="mt-1.5 text-[25px] leading-tight font-[680] tracking-[-0.02em] tabular-nums">
              {recipes.length}
            </p>
          </div>
          <div className="rounded-[var(--r-xl,16px)] border border-border bg-card p-4 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
            <p className="text-3xs font-medium tracking-[0.04em] text-muted-foreground">
              확인 대기 산출물
            </p>
            <p className="mt-1.5 text-[25px] leading-tight font-[680] tracking-[-0.02em] text-status-waiting tabular-nums">
              {unverifiedTotal}
            </p>
          </div>
        </section>
      )}
    </div>
  );
}
