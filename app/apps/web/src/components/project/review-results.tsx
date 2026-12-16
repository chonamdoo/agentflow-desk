import type { ProjectReviewOutcomes } from "@codeden/contracts";
import {
  AlertTriangle,
  ArrowRight,
  ChevronRight,
  CircleCheck,
  Clock3,
  GitBranch,
  Info,
} from "lucide-react";
import { useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { cn } from "@/lib/utils";

export type Candidate = ProjectReviewOutcomes["candidates"][number];
type Score = NonNullable<ProjectReviewOutcomes["review_score"]>;

const verdicts = {
  true_defect: "실제 결함",
  false_positive: "오탐",
  non_reviewable_escape: "리뷰로 찾기 어려움",
  unclear: "판단 보류",
} satisfies Record<NonNullable<Candidate["owner_verdict"]>, string>;

export function PendingAction({ children }: { children: string }) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <Button
        variant="outline"
        size="lg"
        className="min-w-20 rounded-[var(--s2_5u)] px-3 disabled:border-transparent disabled:bg-[var(--shell-disabled-fill)] disabled:text-[color:var(--shell-disabled-ink)] disabled:shadow-none disabled:opacity-100 @2xl/review:h-[calc(var(--sz-control-lg)_-_var(--s1u))]"
        disabled
      >
        {children}
      </Button>
      <Badge tone="needs">연결 대기</Badge>
    </div>
  );
}

function needsVerdict(candidate: Candidate) {
  return candidate.owner_verdict === null || candidate.owner_verdict === "unclear";
}

export function ReviewStats({ data }: { data: ProjectReviewOutcomes }) {
  const { small, large, pending } = data.stats;
  const counts = [
    {
      title: "관찰 완료",
      icon: CircleCheck,
      color: "text-done",
      count: small.eligible + large.eligible,
    },
    { title: "관찰 중", icon: Clock3, color: "text-running", count: pending },
    {
      title: "확인 필요",
      icon: AlertTriangle,
      color: "text-needs",
      total: data.candidates.length,
      count: data.candidates.filter(needsVerdict).length,
    },
  ];
  return (
    <dl className="grid gap-2 @3xs:grid-cols-3 @2xl/review:gap-4">
      {counts.map(({ title, icon: Icon, color, count, total }) => (
        <Card
          flat
          key={title}
          className="flex min-w-0 flex-col justify-between border border-line px-2.5 py-[var(--s3_5u)] @2xl/review:px-5 @2xl/review:pt-[var(--lh-ui)] @2xl/review:pb-4"
        >
          <dt className="flex items-center gap-2 text-ui leading-normal font-semibold text-fg2 @md:text-body @md:leading-normal">
            <Icon aria-hidden className={cn("hidden size-4 shrink-0 @md:block", color)} />
            {title}
          </dt>
          <dd className="mt-1.5 flex flex-wrap items-baseline gap-x-1 text-[length:calc(var(--t-display)_-_var(--s0_5u))] leading-[1.2] font-semibold tabular-nums tracking-tight @2xl/review:mt-3 @2xl/review:text-[length:var(--lh-display)]">
            {total !== undefined && (
              <span className="sr-only text-ui font-medium text-fg2 @lg:not-sr-only">
                후보 {total}건 중{" "}
              </span>
            )}
            <span className="min-w-0 wrap-anywhere">
              {count.toLocaleString("ko-KR")}
              <span className="ml-0.5 text-ui text-fg3 @md:ml-1 @md:text-body">건</span>
            </span>
          </dd>
        </Card>
      ))}
    </dl>
  );
}

export function CandidateList({
  data,
  onSelect,
  onAll,
}: {
  data: ProjectReviewOutcomes;
  onSelect: (candidate: Candidate) => void;
  onAll?: () => void;
}) {
  const { small, large } = data.stats;
  const candidates = onAll ? data.candidates.filter(needsVerdict) : data.candidates;
  const rows = onAll ? candidates.slice(0, 3) : candidates;
  const heading = onAll ? "확인이 필요한 결함 후보" : "후속 수정 후보";
  return (
    <section className="grid gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 text-h2 font-semibold">
          {heading} <Badge>{candidates.length}</Badge>
        </h2>
        {onAll ? (
          <Button
            variant="link"
            size="sm"
            className="min-h-[var(--sz-control-lg)] text-body text-running"
            onClick={onAll}
          >
            전체 보기 <ChevronRight aria-hidden />
          </Button>
        ) : (
          <Badge>최대 10건</Badge>
        )}
      </div>
      <Card flat className="divide-y divide-line overflow-hidden border border-line">
        {rows.length === 0 && <p className="p-5 text-fg2">{heading}가 없습니다.</p>}
        {rows.map((c) => (
          <Button
            key={c.origin + c.fix}
            variant="unstyled"
            size="unstyled"
            onClick={() => onSelect(c)}
            className="flex w-full items-center gap-3 p-4 text-left hover:bg-s2 focus-visible:-outline-offset-2"
          >
            <span className="hidden size-9 shrink-0 place-items-center rounded-md bg-running/10 text-running @sm:grid">
              <GitBranch aria-hidden className="size-5" />
            </span>
            <span className="flex min-w-0 flex-1 flex-wrap items-center justify-between gap-2">
              <span className="flex flex-col gap-1">
                <span className="flex flex-wrap items-center gap-2 font-mono font-semibold">
                  {c.origin.slice(0, 8)}{" "}
                  <ArrowRight className="size-4 text-fg3" aria-label="수정 커밋" />{" "}
                  {c.fix.slice(0, 8)}
                </span>
                <span className="text-ui text-fg3">{c.days}일 후 수정</span>
              </span>
              <span className="flex flex-wrap items-center gap-2">
                <Badge tone={c.via_inner_merge ? "idle" : "running"}>
                  {c.via_inner_merge ? "병합 내부" : "직접 연결"}
                </Badge>
                <span className="text-ui text-fg2">
                  {c.owner_verdict ? verdicts[c.owner_verdict] : "판정 전"}
                </span>
              </span>
            </span>
            <ChevronRight aria-hidden className="size-4 shrink-0 text-fg3" />
          </Button>
        ))}
        <p className="flex gap-2 bg-s2 px-4 py-3 text-ui text-fg2">
          <Info aria-hidden className="size-4 shrink-0" />
          관찰 완료 기준　직접 연결 {small.direct + large.direct}건 · 병합 내부 포함{" "}
          {small.upper + large.upper}
          건　같은 수정이 두 항목에 포함될 수 있어 합산하지 않습니다.
        </p>
      </Card>
    </section>
  );
}

export function CandidateDetail({ candidate }: { candidate: Candidate }) {
  const [draft, setDraft] = useState<string | null>(candidate.owner_verdict);
  return (
    <div className="grid gap-4">
      <p>후속 수정만으로 결함을 확정할 수 없습니다. 두 변경을 비교해 판정하세요.</p>
      <div className="grid gap-4 @2xl/review:grid-cols-2">
        {[
          ["원인 커밋", candidate.origin],
          ["수정 커밋", candidate.fix],
        ].map(([label, hash]) => (
          <Card key={label} flat className="space-y-2 border border-line p-4">
            <h2 className="text-title font-semibold">{label}</h2>
            <code className="block break-all text-ui text-fg2">{hash}</code>
          </Card>
        ))}
      </div>
      <Card
        flat
        className="space-y-[var(--s3_5u)] border border-line p-4 @2xl/review:p-[var(--lh-body)]"
      >
        <fieldset>
          <legend className="mb-3 text-title font-semibold">사용자 판정</legend>
          <div className="grid gap-4 @2xl/review:grid-cols-2">
            {Object.entries(verdicts).map(([value, label]) => (
              <label
                key={value}
                className="flex min-h-[calc(var(--sz-control-lg)_+_var(--s0_5u))] cursor-pointer items-center gap-2.5 rounded-[var(--s2_5u)] border border-line px-[var(--s3_5u)] py-2 has-checked:border-running has-checked:bg-running/10"
              >
                <input
                  className="size-[var(--lh-ui)] shrink-0 accent-action"
                  name="verdict"
                  type="radio"
                  value={value}
                  checked={draft === value}
                  onChange={() => setDraft(value)}
                />
                {label}
              </label>
            ))}
          </div>
        </fieldset>
        <p className="text-ui text-fg2">이 화면을 벗어나면 선택한 내용이 사라집니다.</p>
        <PendingAction>판정 저장</PendingAction>
      </Card>
    </div>
  );
}

const columns = [
  ["spot_recall", "결함 위치 일치", "bg-running"],
  ["clean_false_alarm_n3", "정상 사례 오탐", "bg-needs"],
  ["format_compliance", "형식 준수", "bg-done"],
] as const;

function Metrics({ score }: { score: Score }) {
  return columns.map(([key, label, color]) => {
    const { ratio, numerator, denominator } = score[key];
    return (
      <td key={key} className="block px-4 py-2 @2xl:table-cell @2xl:py-4">
        <div className="flex flex-wrap items-center gap-1 text-ui text-fg2">
          <span className="mr-auto @2xl:hidden">{label}</span>
          {ratio === null ? (
            "미측정"
          ) : (
            <>
              <strong className="text-body text-fg">{Math.round(ratio * 1000) / 10}%</strong>
              <span>
                {numerator} / {denominator}
              </span>
            </>
          )}
        </div>
        {ratio !== null && (
          <div aria-hidden className="mt-1.5 h-1.5 overflow-hidden rounded-pill bg-s3">
            <div
              className={cn("h-full rounded-pill", color)}
              style={{ width: `${ratio * 100}%` }}
            />
          </div>
        )}
      </td>
    );
  });
}

export function ModelComparison({
  data,
  expanded = false,
}: {
  data: ProjectReviewOutcomes;
  expanded?: boolean;
}) {
  const models = Object.entries(data.model_scores?.models ?? {});
  return (
    <section className="grid gap-3">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="text-h2 font-semibold">{expanded ? "공통 평가 결과" : "모델별 비교"}</h2>
        {data.model_scores && (
          <code
            title={data.model_scores.seal}
            className="rounded-md bg-s2 px-2 py-1 text-ui text-fg2"
          >
            평가 묶음 · {data.model_scores.seal.slice(0, 10)}
          </code>
        )}
      </div>
      <Card flat className="overflow-hidden border border-line">
        {models.length ? (
          <table
            className="block w-full table-fixed text-left @2xl:table"
            aria-label="같은 평가 묶음의 모델별 비교"
          >
            <thead className="hidden bg-s2 text-ui text-fg2 @2xl:table-header-group">
              <tr>
                <th className="px-4 py-3 font-medium">공급자 / 모델</th>
                {columns.map(([key, label]) => (
                  <th key={key} className="px-4 py-3 font-medium">
                    {label}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody className="block divide-y divide-line @2xl:table-row-group">
              {models.map(([id, { model, provider, score }]) => (
                <tr key={id} className="block pb-3 @2xl:table-row">
                  <th scope="row" className="block p-4 @2xl:table-cell">
                    <span className="flex items-center gap-2">
                      <span
                        aria-hidden
                        className="grid size-8 shrink-0 place-items-center rounded-md bg-s2"
                      >
                        {Array.from(provider)[0]}
                      </span>
                      <span className="min-w-0 break-all">
                        {model}
                        <span className="block text-ui font-normal text-fg3">{provider}</span>
                      </span>
                    </span>
                  </th>
                  <Metrics score={score} />
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <p className="p-5 text-fg2">비교할 공통 평가 결과가 없습니다.</p>
        )}
      </Card>
      <p className="text-ui text-fg3">
        정상 사례 오탐은 낮을수록 좋습니다. 분모가 0이면 미측정으로 표시합니다.
      </p>
      {expanded && (
        <>
          <details className="space-y-2 rounded-xl border border-line bg-s1 p-4">
            <summary className="cursor-pointer font-semibold">별도 재생 결과</summary>
            <p className="text-ui text-fg2">공통 비교에 포함되지 않습니다.</p>
            {data.review_score ? (
              <dl>
                {columns.map(([key, label]) => {
                  const value = data.review_score?.[key];
                  return (
                    <div key={key} className="flex flex-wrap justify-between gap-2">
                      <dt>{label}</dt>
                      <dd>
                        {value?.denominator
                          ? `${value.numerator} / ${value.denominator}`
                          : "미측정"}
                      </dd>
                    </div>
                  );
                })}
              </dl>
            ) : (
              "재생 기록 없음"
            )}
          </details>
          <PendingAction>응답 채점</PendingAction>
        </>
      )}
    </section>
  );
}
