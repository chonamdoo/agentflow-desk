import { cn } from "cn";
import { Clock, Layers, Plus, Search, Sparkles } from "lucide-react";
import { useMemo, useState } from "react";
import { Button } from "../ui/button";
import {
  type StudioCategory,
  type StudioDeliverableItem,
  type StudioEffortLevel,
  type StudioSessionItem,
  StudioSessionView,
  type StudioSignOffDecision,
  type StudioVisualEvidenceItem,
} from "./studio-session-view";
import { type StudioVaultEntry, StudioVaultTab } from "./studio-vault-tab";

export type StudioHubTab = "studios" | "sessions" | "vault" | "hq";

export type StudioFilterKey = StudioCategory | "all" | "active";

export interface StudioCardItem {
  id: string;
  name: string;
  category: StudioCategory;
  description: string;
  isTemplate: boolean;
  thumbnailDataUrl: string | null;
  thumbnailPalette: string;
  channelCount: number;
  activeCount: number;
  tags: readonly string[];
  lastActiveAt: string;
}

export interface StudioHubProps {
  studios: readonly StudioCardItem[];
  sessionsByStudio?: Readonly<Record<string, readonly StudioSessionItem[]>>;
  evidenceBySession?: Readonly<Record<string, readonly StudioVisualEvidenceItem[]>>;
  deliverables?: readonly StudioVaultEntry[];
  initialTab?: StudioHubTab;
  readOnly?: boolean;
  now?: Date;
  onSelectStudio?: (studioId: string) => void;
  onCreateStudio?: () => void;
  onSendMessage?: (
    studioId: string,
    sessionId: string,
    payload: { text: string; model: string; effort: StudioEffortLevel },
  ) => void;
  onStopSession?: (studioId: string, sessionId: string) => void;
  onAttachImage?: (studioId: string, sessionId: string, file: File) => void;
  onSignOff?: (studioId: string, artifactId: string, decision: StudioSignOffDecision) => void;
}

const TOP_NAV_TABS: ReadonlyArray<{ id: StudioHubTab; label: string }> = [
  { id: "studios", label: "스튜디오" },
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
  sessionsByStudio = {},
  evidenceBySession = {},
  deliverables = [],
  initialTab = "studios",
  readOnly = false,
  now = new Date(),
  onSelectStudio,
  onCreateStudio,
  onSendMessage,
  onStopSession,
  onAttachImage,
  onSignOff,
}: StudioHubProps) {
  const [activeTab, setActiveTab] = useState<StudioHubTab>(initialTab);
  const [activeFilter, setActiveFilter] = useState<StudioFilterKey>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [selectedStudioId, setSelectedStudioId] = useState<string | null>(studios[0]?.id ?? null);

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

  const selectedStudio = studios.find((item) => item.id === selectedStudioId) ?? studios[0] ?? null;
  const selectedSessions = selectedStudio ? (sessionsByStudio[selectedStudio.id] ?? []) : [];
  const activeSession = selectedSessions[0] ?? null;
  const activeEvidence = activeSession ? (evidenceBySession[activeSession.id] ?? []) : [];
  const activeStudioDeliverables: StudioDeliverableItem[] = selectedStudio
    ? deliverables
        .filter((entry) => entry.deliverable.studioId === selectedStudio.id)
        .map((entry) => entry.deliverable)
    : [];

  const unverifiedTotal = deliverables.filter((entry) => !entry.deliverable.verified).length;

  const openStudioSession = (studioId: string) => {
    setSelectedStudioId(studioId);
    setActiveTab("sessions");
    onSelectStudio?.(studioId);
  };

  return (
    <div data-testid="studio-hub" className="flex flex-col gap-5">
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border pb-3">
        <nav aria-label="스튜디오 상위 탐색" className="flex items-center gap-1.5">
          {TOP_NAV_TABS.map((tab) => {
            const selected = activeTab === tab.id;
            return (
              <button
                key={tab.id}
                type="button"
                role="tab"
                aria-selected={selected}
                onClick={() => setActiveTab(tab.id)}
                className={cn(
                  "rounded-lg px-3 py-1.5 text-sm font-medium transition-colors",
                  selected
                    ? "bg-primary text-primary-foreground"
                    : "text-muted-foreground hover:bg-muted hover:text-foreground",
                )}
              >
                {tab.label}
              </button>
            );
          })}
        </nav>

        <div className="flex items-center gap-2">
          {onCreateStudio && (
            <Button type="button" size="sm" disabled={readOnly} onClick={onCreateStudio}>
              <Plus className="size-3.5" />새 스튜디오
            </Button>
          )}
        </div>
      </header>

      {activeTab === "studios" && (
        <section className="flex flex-col gap-4">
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
                        ? "border-primary bg-primary text-primary-foreground"
                        : "border-border bg-card text-foreground hover:bg-muted/60",
                    )}
                  >
                    <span>{pill.label}</span>
                    <span
                      className={cn(
                        "rounded-full px-1.5 py-0.2 text-[11px]",
                        active
                          ? "bg-primary-foreground/20 text-primary-foreground"
                          : "bg-muted text-muted-foreground",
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
                className="h-8 w-full rounded-lg border border-border bg-background pl-8 pr-3 text-xs outline-none focus-visible:border-ring"
              />
            </label>
          </div>

          {filteredStudios.length === 0 ? (
            <div className="rounded-xl border border-dashed border-border p-10 text-center text-sm text-muted-foreground">
              검색 조건에 맞는 스튜디오가 없습니다.
            </div>
          ) : (
            <div
              data-testid="studio-card-grid"
              className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3"
            >
              {filteredStudios.map((studio) => (
                <article
                  key={studio.id}
                  data-testid={`studio-card-${studio.id}`}
                  className="group flex flex-col overflow-hidden rounded-xl border border-border bg-card shadow-xs transition-shadow hover:shadow-md"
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
                            studio.thumbnailPalette,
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
                          className="absolute right-2.5 top-2.5 inline-flex items-center gap-1 rounded-full bg-emerald-600 px-2.5 py-0.5 text-[11px] font-semibold text-white shadow-xs"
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
              ))}
            </div>
          )}
        </section>
      )}

      {activeTab === "sessions" && (
        <section className="flex flex-col gap-3">
          {selectedStudio && activeSession ? (
            <StudioSessionView
              studioName={selectedStudio.name}
              session={activeSession}
              evidence={activeEvidence}
              deliverables={activeStudioDeliverables}
              readOnly={readOnly}
              onSendMessage={(payload) =>
                onSendMessage?.(selectedStudio.id, activeSession.id, payload)
              }
              onStopSession={(sessionId) => onStopSession?.(selectedStudio.id, sessionId)}
              onAttachImage={(file) => onAttachImage?.(selectedStudio.id, activeSession.id, file)}
              onSignOff={(artifactId, decision) =>
                onSignOff?.(selectedStudio.id, artifactId, decision)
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
        <StudioVaultTab entries={deliverables} readOnly={readOnly} onSignOff={onSignOff} />
      )}

      {activeTab === "hq" && (
        <section data-testid="studio-hq-tab" className="grid gap-3 sm:grid-cols-3">
          <div className="rounded-xl border border-border bg-card p-4">
            <p className="text-xs text-muted-foreground">운영 스튜디오</p>
            <p className="mt-1 text-2xl font-semibold">{counts.all}</p>
          </div>
          <div className="rounded-xl border border-border bg-card p-4">
            <p className="text-xs text-muted-foreground">진행 중 스튜디오</p>
            <p className="mt-1 text-2xl font-semibold text-emerald-600 dark:text-emerald-400">
              {counts.active}
            </p>
          </div>
          <div className="rounded-xl border border-border bg-card p-4">
            <p className="text-xs text-muted-foreground">확인 대기 산출물</p>
            <p className="mt-1 text-2xl font-semibold text-amber-600 dark:text-amber-400">
              {unverifiedTotal}
            </p>
          </div>
        </section>
      )}
    </div>
  );
}
