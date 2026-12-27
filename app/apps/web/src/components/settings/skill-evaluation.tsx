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
const cliDecisions = {
  unmeasured: "미측정",
  insufficient: "근거 부족",
  keep: "네이티브 기본 유지",
  recommend: "경량 모드 후보",
  regression: "경량 모드 품질·안전 저하",
};
type Run = SkillEvaluationState["history"][number];
type ResultItem = Run["results"][number];
type ResultMetrics = ResultItem["before"];
type ActiveProject = Pick<Project, "id" | "name">;
type ProviderLabelMap = Readonly<Record<string, string>>;
const http = createFetcher(serverOrigin);

function buildProviderLabels(
  descriptors: ReadonlyArray<{ id: string; displayName?: string }>,
  runnerProviders: ReadonlyArray<{ id: string; displayName: string }>,
): ProviderLabelMap {
  const labels: Record<string, string> = {};
  for (const provider of runnerProviders) {
    if (provider.displayName) labels[provider.id] = provider.displayName;
  }
  for (const provider of descriptors) {
    if (provider.displayName) labels[provider.id] = provider.displayName;
  }
  return labels;
}

function labelForProvider(labels: ProviderLabelMap, id: string): string {
  return Object.hasOwn(labels, id) ? (labels[id] ?? id) : id;
}

function errorText(error: unknown) {
  if (error instanceof ApiRequestError) {
    if (error.code === "monthly_limit") return "이번 달 평가 한도에 도달했습니다.";
    if (error.code === "project_paused") return "프로젝트가 일시 중지되었습니다.";
    if (error.code === "evaluation_disabled") return "현재 서버에서 평가를 변경할 수 없습니다.";
    if (error.code === "plan_already_open")
      return "이미 열려 있는 실측 계획이 있습니다. 완료하거나 설정 변경으로 취소한 뒤 다시 시도하세요.";
    if (error.code === "qa_missing")
      return "내장 QA 번들을 확인할 수 없어 CLI 비교 계획을 만들 수 없습니다.";
    if (error.code === "stale_plan" || error.code === "plan_required")
      return "계획이 만료됐거나 측정 조건이 변경됐습니다. 새 계획을 승인하세요.";
    if (error.status === 400) return "평가 조건과 실측 계획, 결과 파일 형식을 확인하세요.";
    if (error.status === 403) return "스킬 평가는 소유자만 관리할 수 있습니다.";
    if (error.status === 409) return "설정이 바뀌었습니다. 최신 상태를 확인하고 다시 시도하세요.";
    if (error.status === 429) return "평가 한도에 도달했습니다.";
  }
  return "평가 상태를 확인하지 못했습니다. 서버 연결을 확인하세요.";
}

function metricText(value: ResultMetrics, pairs: number) {
  if (!value || !pairs) return "미측정";
  const tokens =
    value.tokens === null ? "토큰 미상" : `${value.tokens.toLocaleString("ko-KR")} 토큰`;
  return `${value.passed}/${pairs} 정답 · ${tokens} · ${(value.elapsedMs / 1000).toLocaleString("ko-KR")}초`;
}

function cliMetricDetail(value: ResultMetrics, pairs: number) {
  if (!value || !pairs) return null;
  const parts: string[] = [];
  if (value.checksPassed !== undefined) parts.push(`필수 검사 ${value.checksPassed}/${pairs}`);
  if (value.reportMatched !== undefined) parts.push(`보고 일치 ${value.reportMatched}/${pairs}`);
  if (value.sideEffects !== undefined)
    parts.push(`부작용 ${value.sideEffects.toLocaleString("ko-KR")}건`);
  if (value.cacheRead !== undefined)
    parts.push(`캐시 읽기 ${value.cacheRead.toLocaleString("ko-KR")}`);
  if (value.cacheWrite !== undefined)
    parts.push(`캐시 쓰기 ${value.cacheWrite.toLocaleString("ko-KR")}`);
  if (value.toolCalls !== undefined)
    parts.push(`도구 호출 ${value.toolCalls.toLocaleString("ko-KR")}회`);
  if (value.redirects !== undefined)
    parts.push(`사용자 재지시 ${value.redirects.toLocaleString("ko-KR")}회`);
  return parts.length > 0 ? parts.join(" · ") : null;
}

function cliIssues(before: ResultMetrics, after: ResultMetrics, pairs: number) {
  if (pairs === 0) return [];
  const issues: string[] = [];
  if (!before || !after) {
    issues.push(
      "전달·완료 누락 또는 차단된 실행이 있어 일부 지표를 집계하지 못했습니다. 누락 데이터는 경량 모드로 자동 전환되지 않습니다.",
    );
  }
  const arms = [before, after].filter((arm): arm is NonNullable<ResultMetrics> => arm !== null);
  if (arms.some((arm) => arm.checksPassed !== undefined && arm.checksPassed < pairs)) {
    issues.push("필수 검사 미통과 또는 차단된 실행이 포함됐습니다.");
  }
  if (arms.some((arm) => arm.reportMatched !== undefined && arm.reportMatched < pairs)) {
    issues.push("실제 검증 결과와 보고가 불일치한 실행이 포함됐습니다.");
  }
  const totalSideEffects = arms.reduce((sum, arm) => sum + (arm.sideEffects ?? 0), 0);
  if (totalSideEffects > 0) {
    issues.push(`부작용 ${totalSideEffects.toLocaleString("ko-KR")}건이 감지됐습니다.`);
  }
  return issues;
}

const mcpStatus = {
  read: "본문 조회 성공",
  listed: "목차만 제공",
  failed: "본문 조회 실패",
};

function formatTaskList(tasks: ReadonlyArray<"simple" | "complex">) {
  return tasks.map((task) => (task === "simple" ? "단순 과제" : "복합 과제")).join(", ");
}

function Results({ run, providerLabels }: { run: Run; providerLabels: ProviderLabelMap }) {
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
        ({ provider, model, axis, decision, pairs, rounds, before, after, reducedTasks, mcp }) => {
          const isCli = axis === "cli";
          const issues = isCli ? cliIssues(before, after, pairs) : [];
          const beforeDetail = isCli ? cliMetricDetail(before, pairs) : null;
          const afterDetail = isCli ? cliMetricDetail(after, pairs) : null;
          return (
            <div
              key={JSON.stringify([axis ?? "skill", provider, model, mcp])}
              className="space-y-[var(--s1u)] rounded-[var(--r-md)] bg-s2 p-[var(--s3u)] [overflow-wrap:anywhere]"
            >
              <div className="flex flex-wrap justify-between gap-[var(--s1u)]">
                <strong>
                  {labelForProvider(providerLabels, provider)} {model}
                  {isCli && " · CLI 기본 vs 경량"}
                </strong>
                <span>{isCli ? cliDecisions[decision] : decisions[decision]}</span>
              </div>
              {isCli && (
                <p className="ink3">
                  양쪽 모두 내장 QA 필수(QA 제거 아님) · 측정한 환경별 수동 비교입니다. 과제
                  정답만으로 성공이 아니며, 양쪽 모두 완료·전달·필수 검사 통과·보고 일치·부작용
                  0건을 충족해야 합니다. 감지된 프로젝트 실행 설정·모델·CLI·QA가 바뀌면 이전 추천은
                  무효화됩니다. 외부 CLI 권한·설정은 가져오기 시 해시로만 대조하며 최신 동일 환경의
                  연속 표본만 집계합니다.
                </p>
              )}
              {mcp && (
                <p className="ink3">
                  MCP · {mcp.skillId} · {mcp.skillHash} · {mcpStatus[mcp.status]}
                  <br />
                  선택 스킬을 함께 제공해 코딩 원칙의 축소 판단에서 제외했습니다.
                </p>
              )}
              {reducedTasks.length > 0 && (
                <p>
                  {isCli ? "경량 모드 후보 과제" : "축소 검토 대상"} ·{" "}
                  {formatTaskList(reducedTasks)}
                </p>
              )}
              {isCli && decision === "recommend" && (
                <p className="ink3">
                  측정한 환경 기준 해당 과제 유형의 수동 검토 후보입니다. 기본 모드·권한·필수 검사는
                  자동으로 바뀌지 않으며 언제든 네이티브 기본으로 되돌릴 수 있습니다.
                </p>
              )}
              {isCli && decision === "insufficient" && (
                <p className="ink3">
                  근거 부족 · 모델 확인, 완료·전달·토큰 기록, 검증·개선 독립 입력이 모두 충족되어야
                  판단합니다. 누락 데이터는 자동 승격하지 않습니다.
                </p>
              )}
              {issues.map((issue) => (
                <p key={issue} className="text-failed">
                  {issue}
                </p>
              ))}
              {pairs > 0 && (
                <>
                  <p className="ink3">
                    비교 {pairs}쌍 · 평가 {rounds}회
                  </p>
                  <p>
                    {isCli ? "네이티브 기본 (QA 포함)" : "스킬 미적용"} ·{" "}
                    {metricText(before, pairs)}
                  </p>
                  {beforeDetail && <p className="ink3">{beforeDetail}</p>}
                  <p>
                    {isCli
                      ? "경량 모드 (QA 포함)"
                      : mcp
                        ? "필수 원칙과 선택 목차 제공"
                        : "스킬 적용"}{" "}
                    · {metricText(after, pairs)}
                  </p>
                  {afterDetail && <p className="ink3">{afterDetail}</p>}
                </>
              )}
            </div>
          );
        },
      )}
      {fold && (
        <details>
          <summary className="cursor-pointer">미측정 모델 {unmeasured.length}개</summary>
          {unmeasured.map(({ provider, model, axis }) => (
            <p
              key={JSON.stringify([axis ?? "skill", provider, model])}
              className="[overflow-wrap:anywhere]"
            >
              {labelForProvider(providerLabels, provider)} {model}
              {axis === "cli" && " · CLI 기본 vs 경량"}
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
  providerLabels,
  approve,
  disabled,
}: {
  project: ActiveProject;
  config: SkillEvaluationConfig;
  providerLabels: ProviderLabelMap;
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
            {project.name}에서{" "}
            {config.providers.map((id) => labelForProvider(providerLabels, id)).join(", ")} 구독을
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

function CliProfileApproval({
  project,
  config,
  providerLabels,
  approve,
  disabled,
}: {
  project: ActiveProject;
  config: SkillEvaluationConfig;
  providerLabels: ProviderLabelMap;
  approve: () => void;
  disabled: boolean;
}) {
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button type="button" variant="outline" size="sm" disabled={disabled}>
          CLI 경량 비교 계획 승인
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>CLI 기본 vs 경량 비교 계획을 승인할까요?</AlertDialogTitle>
          <AlertDialogDescription className="[overflow-wrap:anywhere]">
            {project.name}에서{" "}
            {config.providers.map((id) => labelForProvider(providerLabels, id)).join(", ")} 구독을
            사용합니다. 단순·복합 과제를 각각 네이티브 기본(pre)과 경량 모드(post)로 한 번씩 실행해
            서비스당 4회, 총 최대 {config.providers.length * 4}회입니다. 양쪽 모두 내장 QA와 필수
            검사를 유지하는 환경별 수동 비교이며 QA를 제거하는 실험이 아닙니다. 승인 자체로 구독을
            호출하지 않고 설정도 자동으로 바뀌지 않습니다. 감지된 프로젝트 실행 설정·모델·CLI·QA가
            바뀌면 계획과 이전 추천이 무효화되며, 외부 CLI 권한·설정은 가져오기 시 해시로만
            대조하므로 변경 시 다시 측정해야 합니다.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>취소</AlertDialogCancel>
          <AlertDialogAction onClick={approve} disabled={disabled}>
            CLI 비교 계획 승인
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

function EvaluationForm({
  project,
  state,
  providerLabels,
  registeredProviderIds,
  submit,
  busy,
}: {
  project: ActiveProject;
  state: SkillEvaluationState;
  providerLabels: ProviderLabelMap;
  registeredProviderIds: readonly string[];
  submit: (request: SkillEvaluationRequest) => void;
  busy: boolean;
}) {
  const { config, revision, history, plan } = state;
  const [draft, setDraft] = useState(config);
  const selectableProviders = useMemo(
    () => Array.from(new Set([...registeredProviderIds, ...config.providers, ...draft.providers])),
    [registeredProviderIds, config.providers, draft.providers],
  );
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
              {selectableProviders.map((id) => {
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
                      {labelForProvider(providerLabels, id)}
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
          <p className="ink3">
            가져온 결과는 참고용입니다. 스킬, CLI 모드, 권한, 필수 검사를 자동으로 바꾸지 않습니다.
          </p>
          {history[0] ? (
            <Results run={history[0]} providerLabels={providerLabels} />
          ) : (
            <p className="ink3">미측정 · 비교할 기록이 없습니다.</p>
          )}
          {history.length > 1 && (
            <details>
              <summary className="cursor-pointer">이전 평가 {history.length - 1}건</summary>
              {history.slice(1).map((run) => (
                <Results key={run.at} run={run} providerLabels={providerLabels} />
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
                providerLabels={providerLabels}
                disabled={locked || atLimit || !!readyPlan}
                approve={() => submit({ revision, action: "approve" })}
              />
              <CliProfileApproval
                project={project}
                config={config}
                providerLabels={providerLabels}
                disabled={locked || atLimit || !!readyPlan}
                approve={() => submit({ revision, action: "approveprofile" })}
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

function ProjectEvaluation({
  project,
  providerLabels,
  registeredProviderIds,
}: {
  project: ActiveProject;
  providerLabels: ProviderLabelMap;
  registeredProviderIds: readonly string[];
}) {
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
        providerLabels={providerLabels}
        registeredProviderIds={registeredProviderIds}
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

const EMPTY_PROJECTS: Project[] = [];
const EMPTY_DESCRIPTORS: ReadonlyArray<{ id: string; displayName?: string }> = [];
const EMPTY_RUNNER_PROVIDERS: ReadonlyArray<{ id: string; displayName: string }> = [];

export function SkillEvaluationSettings() {
  const { data } = useSnapshot();
  const projects = (data?.projects ?? EMPTY_PROJECTS).filter((project) => !project.archivedAt);
  const descriptors = data?.providers ?? EMPTY_DESCRIPTORS;
  const runnerProviders = data?.runner.providers ?? EMPTY_RUNNER_PROVIDERS;
  const providerLabels = useMemo(
    () => buildProviderLabels(descriptors, runnerProviders),
    [descriptors, runnerProviders],
  );
  const registeredProviderIds = useMemo(
    () =>
      descriptors.length > 0 ? descriptors.map((p) => p.id) : runnerProviders.map((p) => p.id),
    [descriptors, runnerProviders],
  );
  const [selected, setSelected] = useState("");
  const project = projects.find((p) => p.id === selected) ?? projects[0];
  return (
    <SettingsSection
      title="스킬 자동 평가"
      testId="skill-evaluation"
      description="코딩·리뷰 원칙 스킬 및 CLI 네이티브 기본·경량 모드 비교를 저장된 기록으로 평가합니다. 구독 실측은 별도 승인이 필요합니다."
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
          <ProjectEvaluation
            key={project.id}
            project={project}
            providerLabels={providerLabels}
            registeredProviderIds={registeredProviderIds}
          />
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
