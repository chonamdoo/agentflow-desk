import {
  SkillEvaluationImport,
  type SkillEvaluationRequest,
  type SkillEvaluationState,
} from "@codeden/contracts";
import { Download, Upload } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/design-system";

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
      if (fileInput.current) submit({ action: "import", revision, planId, rows });
    } catch {
      setError("실측 결과 파일의 JSON 형식을 확인하세요.");
    }
  }
  return (
    <div className="space-y-[var(--s2u)]">
      <p>
        승인 후 24시간 동안 유효합니다. 구독 호출은 0회입니다. 계획을 내보내 격리된 환경에서 직접
        측정한 뒤 결과 JSON을 가져오세요.
      </p>
      <div className="flex flex-wrap gap-[var(--s2u)]">
        <Button size="sm" variant="outline" asChild>
          <a download="skill-evaluation.json" href={planHref}>
            <Download />
            실측 계획 내보내기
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
