import { type FormEvent, useId, useState } from "react";
import {
  Button,
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Textarea,
} from "@/components/ui/design-system";
import type { CreateReproPlanInput, OncallReproPlan, ReproSurface } from "./health-studio-api";

const SURFACE_OPTIONS: ReadonlyArray<{ readonly id: ReproSurface; readonly label: string }> = [
  { id: "web", label: "웹" },
  { id: "gpui", label: "데스크톱" },
  { id: "api", label: "서버 API" },
  { id: "ios", label: "iOS" },
  { id: "android", label: "Android" },
];

export interface OncallReproFormProps {
  readonly submitting: boolean;
  readonly error: string | null;
  readonly onCreatePlan: (input: CreateReproPlanInput) => Promise<OncallReproPlan | null>;
  readonly onCreated: (plan: OncallReproPlan) => void;
}

export function OncallReproForm({
  submitting,
  error,
  onCreatePlan,
  onCreated,
}: OncallReproFormProps) {
  const fieldId = useId();
  const [title, setTitle] = useState("");
  const [incidentSummary, setIncidentSummary] = useState("");
  const [errorLog, setErrorLog] = useState("");
  const [surface, setSurface] = useState<ReproSurface>("web");
  const [baselineRef, setBaselineRef] = useState("HEAD~1");
  const [targetRef, setTargetRef] = useState("main");
  const [affectedRoute, setAffectedRoute] = useState("");
  const [formError, setFormError] = useState<string | null>(null);

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    setFormError(null);
    if (!title.trim() && !incidentSummary.trim() && !errorLog.trim()) {
      setFormError("장애 제목이나 요약, 오류 로그 중 하나 이상을 입력해 주세요.");
      return;
    }
    const created = await onCreatePlan({
      title: title.trim(),
      incidentSummary: incidentSummary.trim(),
      ...(errorLog.trim() ? { errorLog: errorLog.trim() } : {}),
      surface,
      baselineRef: baselineRef.trim() || "HEAD~1",
      targetRef: targetRef.trim() || "main",
      ...(affectedRoute.trim() ? { affectedRoute: affectedRoute.trim() } : {}),
    });
    if (created) {
      onCreated(created);
      setTitle("");
      setIncidentSummary("");
      setErrorLog("");
      setAffectedRoute("");
    }
  }

  return (
    <Card className="border border-line">
      <CardHeader>
        <CardTitle>새 온콜 재현 계획 만들기</CardTitle>
        <CardDescription>
          장애 보고와 비교할 커밋을 입력하면 민감 정보를 마스킹한 뒤 읽기 전용 재현 단계를
          생성합니다.
        </CardDescription>
      </CardHeader>
      <form onSubmit={(event) => void handleSubmit(event)} data-testid="oncall-repro-form">
        <CardContent className="space-y-3">
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            <div className="space-y-1 text-xs">
              <label htmlFor={`${fieldId}-title`} className="block font-medium text-fg2">
                장애 제목
              </label>
              <Input
                id={`${fieldId}-title`}
                type="text"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                placeholder="예: 봇 대화 화면에서 503 오류 발생"
                data-testid="oncall-repro-title-input"
              />
            </div>
            <div className="space-y-1 text-xs">
              <span className="block font-medium text-fg2">대상 표면</span>
              <Select value={surface} onValueChange={(val) => setSurface(val as ReproSurface)}>
                <SelectTrigger className="w-full" data-testid="oncall-repro-surface-select">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {SURFACE_OPTIONS.map((opt) => (
                    <SelectItem key={opt.id} value={opt.id}>
                      {opt.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
            <div className="space-y-1 text-xs">
              <label htmlFor={`${fieldId}-baseline`} className="block font-medium text-fg2">
                기준 커밋
              </label>
              <Input
                id={`${fieldId}-baseline`}
                type="text"
                value={baselineRef}
                onChange={(e) => setBaselineRef(e.target.value)}
                className="font-mono"
                data-testid="oncall-repro-baseline-input"
              />
            </div>
            <div className="space-y-1 text-xs">
              <label htmlFor={`${fieldId}-target`} className="block font-medium text-fg2">
                비교 대상
              </label>
              <Input
                id={`${fieldId}-target`}
                type="text"
                value={targetRef}
                onChange={(e) => setTargetRef(e.target.value)}
                className="font-mono"
                data-testid="oncall-repro-target-input"
              />
            </div>
            <div className="space-y-1 text-xs">
              <label htmlFor={`${fieldId}-route`} className="block font-medium text-fg2">
                영향 경로 (선택)
              </label>
              <Input
                id={`${fieldId}-route`}
                type="text"
                value={affectedRoute}
                onChange={(e) => setAffectedRoute(e.target.value)}
                placeholder="/bots 또는 /api/bots/health-summary"
                className="font-mono"
                data-testid="oncall-repro-route-input"
              />
            </div>
          </div>

          <div className="space-y-1 text-xs">
            <label htmlFor={`${fieldId}-summary`} className="block font-medium text-fg2">
              장애 요약
            </label>
            <Textarea
              id={`${fieldId}-summary`}
              rows={2}
              value={incidentSummary}
              onChange={(e) => setIncidentSummary(e.target.value)}
              placeholder="발생 조건, 기대 동작, 실제 증상을 적어 주세요."
              data-testid="oncall-repro-summary-input"
            />
          </div>

          <div className="space-y-1 text-xs">
            <label htmlFor={`${fieldId}-log`} className="block font-medium text-fg2">
              오류 로그 (선택 · 시크릿 자동 마스킹)
            </label>
            <Textarea
              id={`${fieldId}-log`}
              rows={2}
              value={errorLog}
              onChange={(e) => setErrorLog(e.target.value)}
              placeholder="오류 메시지나 스택 일부를 붙여 넣으면 상태 코드와 화면 요소를 추출합니다."
              className="font-mono"
              data-testid="oncall-repro-log-input"
            />
          </div>

          {(formError || error) && (
            <p className="text-xs text-[var(--failed)]" role="alert">
              {formError ?? error}
            </p>
          )}
        </CardContent>
        <CardFooter className="justify-between">
          <span className="text-2xs text-fg3">유료 모델 호출 0회 · 읽기 전용 계획</span>
          <Button type="submit" disabled={submitting} data-testid="oncall-repro-submit-btn">
            {submitting ? "계획 생성 중…" : "재현 계획 생성"}
          </Button>
        </CardFooter>
      </form>
    </Card>
  );
}
