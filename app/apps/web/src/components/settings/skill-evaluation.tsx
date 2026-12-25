import {
  type Project,
  SkillEvaluationConfig,
  SkillEvaluationRequest,
  SkillEvaluationState,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ArrowRight, RefreshCw } from "lucide-react";
import { useMemo, useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button, FilterChip, Input } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
import { ApiRequestError, serverOrigin } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { useSnapshot } from "@/lib/queries";
import { SettingRow, SettingsSection } from "./settings-ui";
import { EvaluationPlan } from "./skill-evaluation-plan";

const services = { claude: "Claude", codex: "Codex", agy: "Antigravity" } as const;
const events = {
  onModel: "새 모델",
  onCli: "CLI 업데이트",
  onSkill: "스킬 변경",
  onFailure: "반복 실패",
} as const;
const reason = {
  model: events.onModel,
  cli: events.onCli,
  skill: events.onSkill,
  failure: events.onFailure,
  manual: "수동 평가",
  enabled: "설정 활성화",
  records: "새 기록",
};
const decisions = {
  unmeasured: "미측정",
  insufficient: "근거 부족",
  keep: "기존 유지",
  recommend: "스킬 축소 검토",
  regression: "축소 시 정확도 하락",
};
type Run = SkillEvaluationState["history"][number];
type Service = keyof typeof services;
type ActiveProject = Pick<Project, "id" | "name">;
const http = createFetcher(serverOrigin);

function errorText(error: unknown) {
  if (error instanceof ApiRequestError) {
    if (error.code === "monthly_limit") return "이번 달 평가 한도에 도달했습니다.";
    if (error.code === "project_paused") return "프로젝트가 일시 중지되었습니다.";
    if (error.code === "evaluation_disabled") return "현재 서버에서 평가를 변경할 수 없습니다.";
    if (error.code === "stale_plan" || error.code === "plan_required")
      return "계획이 만료됐거나 측정 조건이 변경됐습니다. 새 계획을 승인하세요.";
    if (error.status === 400) return "평가 조건과 실측 계획, 결과 파일 형식을 확인하세요.";
    if (error.status === 403) return "스킬 평가는 소유자만 관리할 수 있습니다.";
    if (error.status === 409) return "설정이 바뀌었습니다. 최신 상태를 확인하고 다시 시도하세요.";
    if (error.status === 429) return "평가 한도에 도달했습니다.";
  }
  return "평가 상태를 확인하지 못했습니다. 서버 연결을 확인하세요.";
}

function metricText(value: Run["results"][number]["before"], pairs: number) {
  if (!value || !pairs) return "미측정";
  const tokens =
    value.tokens === null ? "토큰 미상" : `${value.tokens.toLocaleString("ko-KR")} 토큰`;
  return `${value.passed}/${pairs} 정답 · ${tokens} · ${(value.elapsedMs / 1000).toLocaleString("ko-KR")}초`;
}

const mcpStatus = {
  read: "본문 조회 성공",
  listed: "목차만 제공",
  failed: "본문 조회 실패",
};

function Results({ run }: { run: Run }) {
  const unmeasured = run.results.filter((result) => result.decision === "unmeasured");
  const fold = unmeasured.length > 3;
  const visible = fold
    ? run.results.filter((result) => result.decision !== "unmeasured")
    : run.results;
  return (
    <div className="space-y-[var(--s2u)]">
      <p className="ink3">
        {new Date(run.at).toLocaleString("ko-KR")} · {reason[run.reason]}
      </p>
      {visible.map(
        ({ provider, model, decision, pairs, rounds, before, after, reducedTasks, mcp }) => (
          <div
            key={JSON.stringify([provider, model, mcp])}
            className="space-y-[var(--s1u)] rounded-[var(--r-md)] bg-s2 p-[var(--s3u)] [overflow-wrap:anywhere]"
          >
            <div className="flex flex-wrap justify-between gap-[var(--s1u)]">
              <strong>
                {services[provider]} {model}
              </strong>
              <span>{decisions[decision]}</span>
            </div>
            {mcp && (
              <p className="ink3">
                MCP · {mcp.skillId} · {mcp.skillHash} · {mcpStatus[mcp.status]}
                <br />
                선택 스킬을 함께 제공해 코딩 원칙의 축소 판단에서 제외했습니다.
              </p>
            )}
            {reducedTasks.length > 0 && (
              <p>
                축소 검토 대상 ·{" "}
                {reducedTasks
                  .map((task) => (task === "simple" ? "단순 과제" : "복합 과제"))
                  .join(", ")}
              </p>
            )}
            {pairs > 0 && (
              <>
                <p className="ink3">
                  비교 {pairs}쌍 · 평가 {rounds}회
                </p>
                <p>스킬 미적용 · {metricText(before, pairs)}</p>
                <p>
                  {mcp ? "필수 원칙과 선택 목차 제공" : "스킬 적용"} · {metricText(after, pairs)}
                </p>
              </>
            )}
          </div>
        ),
      )}
      {fold && (
        <details>
          <summary className="cursor-pointer">미측정 모델 {unmeasured.length}개</summary>
          {unmeasured.map(({ provider, model }) => (
            <p key={JSON.stringify([provider, model])} className="[overflow-wrap:anywhere]">
              {services[provider]} {model}
            </p>
          ))}
        </details>
      )}
    </div>
  );
}

function Approval({
  project,
  config,
  approve,
  disabled,
}: {
  project: ActiveProject;
  config: SkillEvaluationConfig;
  approve: () => void;
  disabled: boolean;
}) {
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button type="button" variant="outline" size="sm" disabled={disabled}>
          실측 계획 승인
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>실측 계획을 승인할까요?</AlertDialogTitle>
          <AlertDialogDescription className="[overflow-wrap:anywhere]">
            {project.name}에서 {config.providers.map((id) => services[id]).join(", ")} 구독을
            사용합니다. 단순·복합 과제를 각각 스킬 적용 전후로 한 번씩 실행해 서비스당 4회, 총 최대{" "}
            {config.providers.length * 4}회입니다. 승인하면 계획만 발급됩니다. 실제 실행은 격리된
            환경에서 직접 시작해야 합니다.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>취소</AlertDialogCancel>
          <AlertDialogAction onClick={approve} disabled={disabled}>
            계획 승인
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

function EvaluationForm({
  project,
  state,
  submit,
  busy,
}: {
  project: ActiveProject;
  state: SkillEvaluationState;
  submit: (request: SkillEvaluationRequest) => void;
  busy: boolean;
}) {
  const { config, revision, history, plan } = state;
  const [draft, setDraft] = useState(config);
  const enabled = draft.enabled;
  const dirty = useMemo(() => JSON.stringify(draft) !== JSON.stringify(config), [draft, config]);
  const locked = busy || dirty || !config.enabled;
  const atLimit = state.used >= config.monthlyLimit;
  const valid = SkillEvaluationConfig.safeParse(draft).success;
  const update = (change: Partial<SkillEvaluationConfig>) =>
    setDraft((current) => ({ ...current, ...change }));
  const readyPlan =
    plan &&
    plan.id === state.planId &&
    plan.projectId === project.id &&
    Date.parse(plan.expiresAt) > Date.now() &&
    !locked;
  const reserved = !!readyPlan && state.used + 1 >= config.monthlyLimit;
  return (
    <>
      <SettingRow
        label="자동 평가"
        help={
          enabled
            ? "선택한 조건에서 이전 실행 기록을 평가합니다."
            : "이 프로젝트의 기록을 자동으로 평가하지 않습니다."
        }
      >
        <Switch
          aria-label="자동 평가"
          checked={enabled}
          disabled={busy}
          onCheckedChange={(checked) =>
            setDraft(checked ? { ...draft, enabled: true } : { ...config, enabled: false })
          }
        />
      </SettingRow>
      {enabled && (
        <>
          <SettingRow label="서비스" stacked>
            <div className="flex flex-wrap gap-[var(--s2u)]">
              {(Object.keys(services) as Service[]).map((id) => {
                const selected = draft.providers.includes(id);
                return (
                  <FilterChip
                    key={id}
                    pressed={selected}
                    disabled={busy || (selected && draft.providers.length === 1)}
                    onClick={() =>
                      update({
                        providers: selected
                          ? draft.providers.filter((p) => p !== id)
                          : [...draft.providers, id],
                      })
                    }
                  >
                    <span className="flex items-center gap-[var(--s1u)]">
                      <ProviderMark provider={id} />
                      {services[id]}
                    </span>
                  </FilterChip>
                );
              })}
            </div>
          </SettingRow>
          <SettingRow label="평가 시점" stacked>
            <div className="flex flex-wrap gap-[var(--s2u)]">
              {(Object.keys(events) as (keyof typeof events)[]).map((key) => (
                <FilterChip
                  key={key}
                  pressed={draft[key]}
                  disabled={busy}
                  onClick={() => update({ [key]: !draft[key] })}
                >
                  {events[key]}
                </FilterChip>
              ))}
            </div>
          </SettingRow>
          <SettingRow label="유휴 시간" help="1~120분 동안 작업이 없을 때 평가합니다.">
            <span className="flex items-center gap-[var(--s2u)] t-2xs">
              <Input
                type="number"
                aria-label="유휴 시간"
                min={1}
                max={120}
                disabled={busy}
                className="w-20"
                value={draft.idleMinutes || ""}
                onChange={(e) => update({ idleMinutes: Number(e.target.value) })}
              />
              분
            </span>
          </SettingRow>
          <SettingRow label="월 평가 한도" help={`이번 달 ${state.used}회 사용 · 1~100회 설정`}>
            <span className="flex items-center gap-[var(--s2u)] t-2xs">
              <Input
                type="number"
                aria-label="월 평가 한도"
                min={1}
                max={100}
                disabled={busy}
                className="w-20"
                value={draft.monthlyLimit || ""}
                onChange={(e) => update({ monthlyLimit: Number(e.target.value) })}
              />
              회
            </span>
          </SettingRow>
        </>
      )}
      {(enabled || dirty || state.canRestore) && (
        <div className="p-[var(--s4u)] space-y-[var(--s2u)]">
          {!valid && (
            <p role="alert" className="t-2xs text-failed">
              유휴 시간과 한도를 범위 안의 정수로 입력하세요.
            </p>
          )}
          {state.planId && (
            <p className="t-2xs ink3">설정을 저장하거나 복원하면 기존 실측 계획이 취소됩니다.</p>
          )}
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <Button
              size="sm"
              disabled={busy || !dirty || !valid}
              onClick={() => submit({ revision, action: "save", config: draft })}
            >
              설정 저장
            </Button>
            {dirty && (
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => setDraft(config)}>
                변경 취소
              </Button>
            )}
            <Button
              size="sm"
              variant="outline"
              disabled={busy || dirty || !state.canRestore}
              onClick={() => submit({ revision, action: "restore" })}
            >
              이전 설정 복원
            </Button>
          </div>
        </div>
      )}
      {(config.enabled || history.length > 0) && (
        <div className="p-[var(--s4u)] space-y-[var(--s3u)] t-2xs">
          <h3 className="font-medium t-ui">최근 결과{state.pending && " · 평가 대기 중"}</h3>
          <p className="ink3">가져온 결과는 참고용입니다. 스킬을 자동으로 바꾸지 않습니다.</p>
          {history[0] ? (
            <Results run={history[0]} />
          ) : (
            <p className="ink3">미측정 · 비교할 기록이 없습니다.</p>
          )}
          {history.length > 1 && (
            <details>
              <summary className="cursor-pointer">이전 평가 {history.length - 1}건</summary>
              {history.slice(1).map((run) => (
                <Results key={run.at} run={run} />
              ))}
            </details>
          )}
          {config.enabled && (
            <div className="flex flex-wrap gap-[var(--s2u)]">
              <Button
                variant="secondary"
                size="sm"
                disabled={locked || atLimit || reserved}
                onClick={() => submit({ revision, action: "evaluate" })}
              >
                <RefreshCw />
                기록 재평가
              </Button>
              <Approval
                project={project}
                config={config}
                disabled={locked || atLimit || !!readyPlan}
                approve={() => submit({ revision, action: "approve" })}
              />
            </div>
          )}
          {reserved && (
            <p role="status">마지막 평가 1회는 승인한 실측 결과를 가져올 때 사용합니다.</p>
          )}
          {config.enabled && atLimit && <p role="status">이번 달 평가 한도에 도달했습니다.</p>}
          {readyPlan && (
            <EvaluationPlan plan={plan} revision={revision} submit={submit} atLimit={atLimit} />
          )}
        </div>
      )}
    </>
  );
}

function ProjectEvaluation({ project }: { project: ActiveProject }) {
  const path = `/projects/${encodeURIComponent(project.id)}/skill-evaluation`;
  const queryKey = ["skill-evaluation", project.id];
  const client = useQueryClient();
  const status = useQuery({
    queryKey,
    queryFn: ({ signal }) => http.get(path, SkillEvaluationState.parse, { signal }),
    retry: false,
    refetchInterval: (q) =>
      q.state.data?.pending ? 10000 : q.state.data?.config.enabled ? 60000 : false,
  });
  const write = useMutation({
    mutationFn: (request: SkillEvaluationRequest) =>
      http.post(path, SkillEvaluationRequest.parse(request), SkillEvaluationState.parse),
    onMutate: () => client.cancelQueries({ queryKey }),
    onSuccess: async (next) => {
      await client.cancelQueries({ queryKey });
      client.setQueryData(queryKey, next);
    },
    onError: () => client.invalidateQueries({ queryKey }),
    retry: false,
  });
  const state = status.data;
  const formKey = useMemo(() => JSON.stringify(state?.config), [state?.config]);
  if (status.isError)
    return (
      <div className="p-[var(--s4u)] t-2xs" role="alert">
        {errorText(status.error)}{" "}
        <Button size="sm" variant="ghost" onClick={() => void status.refetch()}>
          다시 시도
        </Button>
      </div>
    );
  if (!state) return <p className="p-[var(--s4u)] t-2xs">평가 상태 확인 중…</p>;
  if (state.disabled) return <p className="p-[var(--s4u)] t-2xs">서버에서 스킬 평가를 껐습니다.</p>;
  return (
    <>
      <EvaluationForm
        key={formKey}
        project={project}
        state={state}
        submit={write.mutate}
        busy={write.isPending}
      />
      {write.error && (
        <p role="alert" className="p-[var(--s4u)] t-2xs text-failed">
          {errorText(write.error)}
        </p>
      )}
    </>
  );
}

export function SkillEvaluationSettings() {
  const { data } = useSnapshot();
  const projects = data?.projects.filter((project) => !project.archivedAt) ?? [];
  const [selected, setSelected] = useState("");
  const project = projects.find((p) => p.id === selected) ?? projects[0];
  return (
    <SettingsSection
      title="스킬 자동 평가"
      testId="skill-evaluation"
      description="코딩·리뷰 원칙 스킬의 적용 전후를 저장된 기록으로 비교합니다. 구독 실측은 별도 승인이 필요합니다."
    >
      {project ? (
        <>
          <SettingRow label="프로젝트" stacked>
            <select
              aria-label="평가 대상 프로젝트"
              className="in w-full min-w-0 max-w-full"
              value={project.id}
              onChange={(e) => setSelected(e.target.value)}
            >
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </SettingRow>
          <ProjectEvaluation key={project.id} project={project} />
        </>
      ) : (
        <p className="p-[var(--s4u)] t-2xs">
          {data ? "프로젝트를 추가하면 평가를 설정할 수 있습니다." : "프로젝트 확인 중…"}
        </p>
      )}
      <Link
        to="/health-studio"
        search={{ tab: "hill-climb" }}
        className="flex items-center gap-[var(--s1u)] p-[var(--s4u)] t-2xs font-medium hover:underline"
      >
        힐클라이밍 기록 보기 <ArrowRight className="size-4" />
      </Link>
    </SettingsSection>
  );
}
