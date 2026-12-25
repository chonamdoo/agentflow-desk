import type { ProjectReviewOutcomes } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import {
  AlertTriangle,
  Box,
  ChartNoAxesCombined,
  ChevronLeft,
  ChevronRight,
  Clock3,
  Folder,
  GitBranch,
  GitCommitHorizontal,
  Layers,
  Menu,
  RefreshCw,
  Settings2,
} from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { useNow } from "@/components/factory-view/hooks";
import {
  type Candidate,
  CandidateDetail,
  CandidateList,
  ModelComparison,
  ReviewStats,
} from "@/components/project/review-results";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { ApiRequestError, useClient } from "@/lib/api";
import { useSnapshotData } from "@/lib/queries";
import { actionPalette } from "@/lib/shell-metrics";
import { cn } from "@/lib/utils";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

const views = [
  { id: "home", label: "평가", title: "코드 리뷰 평가", icon: ChartNoAxesCombined },
  { id: "candidates", label: "결함 후보", title: "결함 후보", icon: GitBranch },
  { id: "editor", label: "평가 세트", title: "평가 세트 편집", icon: Layers },
  { id: "models", label: "모델 비교", title: "모델별 비교", icon: Box },
  { id: "daily", label: "일일 집계", title: "일일 집계", icon: Clock3 },
] as const;
type View = (typeof views)[number]["id"];
const selectClass =
  "min-h-[var(--sz-control-lg)] min-w-0 w-full rounded-[var(--s2_5u)] border border-line-2 bg-s1 pr-[var(--s3u)] pl-[calc(var(--s7u)+var(--s1u))] py-[var(--s2u)] text-body font-medium text-fg2 focus-visible:ring-2 focus-visible:ring-ring";

function ReviewNavigation({
  projectId,
  view,
  change,
  count,
}: {
  projectId: string;
  view: View;
  change: (view: View) => void;
  count?: number;
}) {
  const projects = useSnapshotData((s) => s.projects, []);
  const navigate = useNavigate();
  return (
    <nav
      aria-label="프로젝트 코드 리뷰"
      className="flex shrink-0 flex-wrap items-center justify-between gap-4 px-4 pt-4 @4xl:w-60 @4xl:flex-col @4xl:flex-nowrap @4xl:items-stretch @4xl:justify-start @4xl:overflow-y-auto @4xl:border-r @4xl:border-line @4xl:bg-sunk @4xl:py-6"
    >
      <div className="relative min-w-0 max-w-full">
        <Folder
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-fg2"
        />
        <select
          aria-label="프로젝트 전환"
          className={selectClass}
          value={projectId}
          onChange={(e) =>
            void navigate({
              to: "/projects/$projectId/review",
              params: { projectId: e.target.value },
            })
          }
        >
          {!projects.some((p) => p.id === projectId) && (
            <option value={projectId}>{projectId}</option>
          )}
          {projects.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
      </div>
      <div className="relative min-w-0 max-w-full @4xl:hidden">
        <Menu
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-fg2"
        />
        <select
          aria-label="코드 리뷰 메뉴"
          className={selectClass}
          value={view}
          onChange={(e) => change(e.target.value as View)}
        >
          {views.map((item) => (
            <option key={item.id} value={item.id}>
              {item.label}
            </option>
          ))}
        </select>
      </div>
      <div className="hidden space-y-1 @4xl:block">
        <p className="pt-5 pb-2 text-ui font-semibold text-fg3">프로젝트 설정</p>
        <Button
          asChild
          variant="ghost"
          className="min-h-[var(--sz-control-lg)] w-full justify-start gap-3 text-body text-fg2"
        >
          <Link to="/projects/$projectId" params={{ projectId }} search={{ tab: "settings" }}>
            <Settings2 aria-hidden /> 설정 개요
          </Link>
        </Button>
        <p className="mt-4 border-t border-line pt-5 pb-2 text-ui font-semibold text-fg3">
          코드 리뷰
        </p>
        {views.map(({ id, label, icon: Icon }) => (
          <Button
            key={id}
            variant="ghost"
            aria-current={view === id ? "page" : undefined}
            className="min-h-[var(--sz-control-lg)] w-full justify-start gap-3 text-body text-fg2 aria-[current=page]:bg-running/10 aria-[current=page]:text-running"
            onClick={() => change(id)}
          >
            <Icon aria-hidden />
            {label}
            {id === "candidates" && count !== undefined && (
              <Badge className="ml-auto">{count}</Badge>
            )}
          </Button>
        ))}
      </div>
    </nav>
  );
}

function DailyReview() {
  return (
    <div className="space-y-4">
      <Card flat className="space-y-3 border border-line p-5">
        <h2 className="text-h2 font-semibold">일일 자동 수집</h2>
        <p>
          프로젝트의 커밋과 후속 수정 내역만 집계합니다. 코드 전송과 모델 호출은 포함하지 않습니다.
        </p>
      </Card>
      <Card flat className="space-y-3 border border-line p-5">
        <h2 className="text-h2 font-semibold">유료 모델 호출</h2>
        <p>자동 수집과 별도로 관리합니다. 이 화면에서 모델을 호출하지 않습니다.</p>
      </Card>
    </div>
  );
}

function describeState(busy: boolean, error: unknown) {
  if (busy)
    return {
      title: "불러오는 중",
      description: "저장된 평가 결과를 확인하고 있습니다.",
      Icon: RefreshCw,
    };
  if (!error)
    return {
      title: "평가 데이터가 없습니다",
      description: "저장된 평가 보고서가 아직 없습니다.",
      Icon: Layers,
    };
  const status = error instanceof ApiRequestError ? error.status : undefined;
  const code = error instanceof ApiRequestError ? error.code : undefined;
  if (status === 404 && code === "review_not_connected")
    return {
      title: "연결된 평가 결과 없음",
      description: "이 프로젝트에 저장된 코드 리뷰 평가 보고서가 없습니다.",
      Icon: Layers,
    };
  if (status === 404 && code === "not_connected")
    return {
      title: "평가 조회 불가",
      description: "이 연결에서는 코드 리뷰 평가를 조회할 수 없습니다.",
      Icon: AlertTriangle,
    };
  if (status === 401)
    return {
      title: "다시 연결 필요",
      description: "평가 결과를 보려면 다시 연결하세요.",
      Icon: AlertTriangle,
    };
  if (status === 403)
    return {
      title: "조회 권한 없음",
      description: "이 프로젝트의 코드 리뷰 평가를 읽을 권한이 필요합니다.",
      Icon: AlertTriangle,
    };
  if (status === 404)
    return {
      title: "찾을 수 없음",
      description: "프로젝트 또는 평가 조회 경로를 찾을 수 없습니다.",
      Icon: AlertTriangle,
    };
  if (status === 503)
    return {
      title: "최신 집계 없음",
      description: "최근 36시간 안에 완료된 집계를 확인할 수 없습니다.",
      Icon: Clock3,
    };
  if (status === 0)
    return {
      title: "서버 연결 실패",
      description: "서버에 연결할 수 없습니다. 연결 상태를 확인한 뒤 다시 시도하세요.",
      Icon: AlertTriangle,
    };
  return {
    title: "조회 실패",
    description: "평가 결과를 불러오지 못했습니다. 잠시 후 다시 시도하세요.",
    Icon: AlertTriangle,
  };
}

function ReviewState({
  busy,
  error,
  refresh,
}: {
  busy: boolean;
  error: unknown;
  refresh: () => void;
}) {
  const { title, description, Icon } = describeState(busy, error);
  return (
    <Card
      flat
      role="status"
      className="grid justify-items-center gap-3 border border-line px-4 py-12 text-center"
    >
      <Icon aria-hidden className={cn("size-8 text-fg3", busy && "motion-safe:animate-spin")} />
      <h2 className="text-h2 font-semibold">{title}</h2>
      <p className="text-fg2">{description}</p>
      {!busy && (
        <Button variant="outline" size="lg" onClick={refresh}>
          <RefreshCw aria-hidden /> 다시 조회
        </Button>
      )}
    </Card>
  );
}

function ReviewTimestamp({ data, refresh }: { data: ProjectReviewOutcomes; refresh: () => void }) {
  const at = new Date(data.at * 1000);

  return (
    <div className="mt-2 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-ui text-fg3">
      <Clock3 aria-hidden className="size-4" />
      마지막 집계{" "}
      <time dateTime={at.toISOString()}>
        {at.toLocaleString("ko-KR", { dateStyle: "short", timeStyle: "short" })}
      </time>
      <GitCommitHorizontal aria-hidden className="size-4" />
      기준 커밋{" "}
      <code className="rounded-sm bg-s2 px-1.5 py-0.5" title={data.head}>
        {data.head.slice(0, 8)}
      </code>
      <Button
        aria-label="새로 조회"
        variant="ghost"
        size="icon-sm"
        className="@max-lg:size-[var(--sz-control-lg)]"
        onClick={refresh}
      >
        <RefreshCw aria-hidden />
      </Button>
    </div>
  );
}

function ReviewAge({ data }: { data: ProjectReviewOutcomes }) {
  const stale = useNow() >= (data.at + 36 * 60 * 60) * 1000;
  if (!stale) return null;
  return (
    <p role="status" className="mt-2 rounded-md bg-needs/10 p-3 text-needs">
      마지막 집계 후 36시간이 지났습니다. 최신 변경이 반영되지 않았을 수 있습니다.
    </p>
  );
}

export function ProjectReviewPage({ projectId }: { projectId: string }) {
  const host = useConnectionStore((s) => s.hostInstanceId);
  const account = useConnectionStore((s) => s.accountScope);
  const unauthorized = useConnectionStore((s) => s.auth === "unauthorized");
  const epoch = useComposerDraftAuthEpoch();
  const scope = useMemo(
    () => JSON.stringify([host, account, epoch, projectId]),
    [host, account, epoch, projectId],
  );
  if (unauthorized)
    return (
      <p role="status" className="p-4">
        평가 결과를 보려면 다시 연결하세요.
      </p>
    );
  return <ReviewWorkspace key={scope} projectId={projectId} scope={scope} />;
}

function ReviewWorkspace({ projectId, scope }: { projectId: string; scope: string }) {
  const client = useClient();
  const [view, setView] = useState<View>("home");
  const [selected, setSelected] = useState<Candidate>();
  const panel = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const query = useQuery({
    queryKey: ["project-review-outcomes", scope],
    queryFn: ({ signal }) => {
      if (!client.getProjectReviewOutcomes)
        throw new ApiRequestError(404, "not_connected", "평가 조회 불가");
      return client.getProjectReviewOutcomes(projectId, signal).then((report) => report ?? null);
    },
    retry: false,
    gcTime: 0,
    refetchOnWindowFocus: false,
  });
  const data = query.isError || query.isFetching ? undefined : query.data;
  const candidate = data?.candidates.find(
    (c) => c.origin === selected?.origin && c.fix === selected?.fix,
  );
  const current = views.find((item) => item.id === view) ?? views[0];
  const change = (id: View, item?: Candidate) => {
    setSelected(item);
    setView(id);
    heading.current?.focus({ preventScroll: true });
    panel.current?.scrollTo?.(0, 0);
  };
  const refresh = () => void query.refetch();
  return (
    <div
      style={actionPalette}
      className="@container flex min-h-0 min-w-0 flex-1 flex-col bg-s1 text-body text-fg"
    >
      <div className="flex min-h-0 flex-1 flex-col @4xl:flex-row">
        <ReviewNavigation
          projectId={projectId}
          view={view}
          change={change}
          count={data?.candidates.length}
        />
        <div ref={panel} className="scroll-thin min-h-0 min-w-0 flex-1 overflow-y-auto">
          <div className="@container/review mx-auto max-w-6xl space-y-[var(--s6u)] px-[var(--s4u)] pt-[var(--s4u)] pb-[calc(var(--s7u)*4)] @lg:pb-[calc(var(--s7u)*2)] @lg:px-[calc(var(--s6u)+var(--s1u))] @lg:pt-[var(--s7u)] @6xl:px-[var(--s8u)]">
            <div className="hidden flex-wrap items-center gap-2 text-body text-fg2 @lg:flex">
              <Link
                className="hover:underline"
                to="/projects/$projectId"
                params={{ projectId }}
                search={{ tab: "settings" }}
              >
                프로젝트 설정
              </Link>
              <ChevronRight aria-hidden className="size-3.5" />
              <button type="button" className="hover:underline" onClick={() => change("home")}>
                코드 리뷰
              </button>
              <ChevronRight aria-hidden className="size-3.5" />
              <strong>{candidate ? "결함 후보 상세" : current.label}</strong>
            </div>
            <header className="flex flex-wrap items-start justify-between gap-4">
              <div>
                <h1
                  tabIndex={-1}
                  ref={heading}
                  className="w-fit text-[length:calc(var(--t-display)_-_var(--s0_5u))] leading-[1.32] font-bold tracking-tighter outline-none @2xl/review:text-[length:calc(var(--t-h2)_+_var(--t-2xs))]"
                >
                  {candidate ? "결함 후보 상세" : current.title}
                </h1>
                {view === "home" && data && (
                  <ReviewTimestamp key={data.at} data={data} refresh={refresh} />
                )}
              </div>
              {view === "home" ? (
                <Button
                  key="editor"
                  size="lg"
                  className="rounded-[var(--s2_5u)] px-4 tracking-tight hover:bg-[var(--shell-brand-hover)] @2xl/review:h-[calc(var(--sz-control-lg)_-_var(--s0_5u))]"
                  onClick={() => change("editor")}
                >
                  <Layers aria-hidden className="size-[var(--lh-ui)]" />
                  평가 세트 편집
                </Button>
              ) : (
                <Button
                  key="back"
                  variant="link"
                  className="min-h-[var(--sz-control-lg)] text-body text-action"
                  onClick={() => change(candidate ? "candidates" : "home")}
                >
                  <ChevronLeft aria-hidden />
                  {candidate ? "후보 목록" : "평가로"}
                </Button>
              )}
            </header>
            {view !== "daily" && data && <ReviewAge data={data} />}
            {view === "daily" ? (
              <DailyReview />
            ) : !data ? (
              <ReviewState
                busy={query.isPending || query.isFetching}
                error={query.error}
                refresh={refresh}
              />
            ) : (
              <>
                {view === "home" && <ReviewStats data={data} />}
                {candidate ? (
                  <CandidateDetail candidate={candidate} key={candidate.origin + candidate.fix} />
                ) : (
                  (view === "home" || view === "candidates") && (
                    <CandidateList
                      data={data}
                      onSelect={(c) => change("candidates", c)}
                      onAll={view === "home" ? () => change("candidates") : undefined}
                    />
                  )
                )}
                {(view === "home" || view === "models") && (
                  <ModelComparison data={data} expanded={view === "models"} />
                )}
                {view === "editor" && (
                  <Card flat className="space-y-3 border border-line p-5">
                    <p>편집 가능한 원본 변경 내용이 없습니다.</p>
                    <p className="text-ui text-fg2">
                      확인한 연결 {data.links_checked}건 · 사례 추가 필요 {data.needs_case}건
                    </p>
                  </Card>
                )}
              </>
            )}
            <Button asChild variant="link" size="lg" className="@lg:hidden">
              <Link to="/projects/$projectId" params={{ projectId }} search={{ tab: "settings" }}>
                프로젝트 설정
              </Link>
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}
