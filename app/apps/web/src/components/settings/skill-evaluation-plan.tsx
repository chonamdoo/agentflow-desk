import {
  SkillEvaluationImport,
  type SkillEvaluationRequest,
  type SkillEvaluationState,
} from "@codeden/contracts";
import { Download, Upload } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/design-system";

type ImportRow = Extract<SkillEvaluationRequest, { action: "import" }>["rows"][number];

function matchesPlanProviders(
  rows: ReadonlyArray<ImportRow>,
  expectedProviders: ReadonlyArray<string>,
) {
  if (rows.length !== expectedProviders.length * 4) return false;
  const seen = new Set<string>();
  for (const r of rows) {
    if (!expectedProviders.includes(r.provider)) return false;
    seen.add(`${r.provider}:${r.task}:${r.arm}`);
  }
  return seen.size === expectedProviders.length * 4;
}

export function EvaluationPlan({
  plan,
  revision,
  atLimit,
  submit,
}: {
  plan: NonNullable<SkillEvaluationState["plan"]>;
  revision: number;
  atLimit: boolean;
  submit: (request: SkillEvaluationRequest) => void;
}) {
  const fileInput = useRef<HTMLInputElement>(null);
  const [error, setError] = useState("");
  const isCli = plan.axis === "cli";
  const planHref = useMemo(
    () => `data:application/json;charset=utf-8,${encodeURIComponent(JSON.stringify(plan))}`,
    [plan],
  );
  async function load(file: File) {
    if (atLimit) return;
    setError("");
    if (file.size > 65536) {
      setError("64 KiB 이하의 JSON 파일을 선택하세요.");
      return;
    }
    try {
      const { planId, rows } = SkillEvaluationImport.parse(JSON.parse(await file.text()));
      if (planId !== plan.id || Date.parse(plan.expiresAt) <= Date.now()) {
        setError("현재 승인한 계획과 일치하지 않거나 계획이 만료됐습니다.");
        return;
      }
      if (isCli) {
        if (rows.some((r) => !r.profile)) {
          setError("CLI 비교 계획 결과에는 모든 행에 profile 필드가 필요합니다.");
          return;
        }
        if (rows.some((r) => r.profile?.qaHash !== plan.qaHash)) {
          setError("결과 파일의 QA 해시가 승인한 계획의 qaHash와 일치하지 않습니다.");
          return;
        }
        if (!matchesPlanProviders(rows, plan.providers)) {
          setError(
            "승인한 서비스마다 단순·복합 과제의 기본(pre)과 경량(post) 행 4개가 모두 필요합니다.",
          );
          return;
        }
      } else if (rows.some((r) => r.profile !== undefined)) {
        setError("현재 승인한 일반 스킬 계획에는 CLI 비교(profile) 필드를 넣을 수 없습니다.");
        return;
      }
      if (fileInput.current) submit({ action: "import", revision, planId, rows });
    } catch {
      setError("실측 결과 파일의 JSON 형식을 확인하세요.");
    }
  }
  return (
    <div className="space-y-[var(--s2u)]">
      {isCli ? (
        <>
          <p className="font-medium">CLI 기본 vs 경량 비교 계획 (양쪽 QA 필수 · QA 제거 아님)</p>
          <p>
            승인 후 24시간 동안 유효하며 구독 호출은 0회입니다. 네이티브 기본(pre)과 경량 모드(post)
            양쪽 모두 내장 QA와 필수 검사를 켠 채 환경별로 수동 측정하세요. 비교 조건이 유지됐다면
            통과·실패 결과를 모두 저장해 가져오세요. 양쪽 필수 검사 통과는 추천에만 필요합니다.
            감지된 프로젝트 실행 설정·모델·CLI·QA가 바뀌면 계획이 무효화됩니다. 외부 CLI 권한·설정은
            실시간으로 감지되지 않고 가져오기 시 해시로만 대조하므로, 바뀌었다면 가져오지 않거나
            설정 저장·복원으로 계획을 취소한 뒤 다시 승인·측정하세요.
          </p>
          {plan.qaHash && <p className="ink3 [overflow-wrap:anywhere]">QA 해시 · {plan.qaHash}</p>}
        </>
      ) : (
        <p>
          승인 후 24시간 동안 유효합니다. 구독 호출은 0회입니다. 계획을 내보내 격리된 환경에서 직접
          측정한 뒤 결과 JSON을 가져오세요.
        </p>
      )}
      <div className="flex flex-wrap gap-[var(--s2u)]">
        <Button size="sm" variant="outline" asChild>
          <a
            download={isCli ? "cli-profile-evaluation.json" : "skill-evaluation.json"}
            href={planHref}
          >
            <Download />
            {isCli ? "CLI 비교 계획 내보내기" : "실측 계획 내보내기"}
          </a>
        </Button>
        <input
          type="file"
          disabled={atLimit}
          ref={fileInput}
          hidden
          aria-label="실측 결과 JSON"
          accept="application/json,.json"
          onChange={({ currentTarget }) => {
            const file = currentTarget.files?.[0];
            currentTarget.value = "";
            if (file) void load(file);
          }}
        />
        <Button
          size="sm"
          variant="outline"
          disabled={atLimit}
          onClick={() => fileInput.current?.click()}
        >
          <Upload />
          결과 가져오기
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-failed">
          {error}
        </p>
      )}
      <p className="ink3">만료 {new Date(plan.expiresAt).toLocaleString("ko-KR")}</p>
    </div>
  );
}
