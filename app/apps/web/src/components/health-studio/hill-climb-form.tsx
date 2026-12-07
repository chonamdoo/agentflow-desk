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
import type { StartHillClimbInput, StartHillClimbResponse } from "./health-studio-api";

export interface HillClimbFormProps {
  readonly hardMaxRoundsCap: number;
  readonly starting: boolean;
  readonly error: string | null;
  readonly onStartRun: (input: StartHillClimbInput) => Promise<StartHillClimbResponse | null>;
  readonly onStarted?: (result: StartHillClimbResponse) => void;
}

export function HillClimbForm({
  hardMaxRoundsCap,
  starting,
  error,
  onStartRun,
  onStarted,
}: HillClimbFormProps) {
  const fieldId = useId();
  const cappedMax = Math.max(1, Math.min(3, hardMaxRoundsCap));
  const roundOptions = Array.from({ length: cappedMax }, (_, idx) => String(idx + 1));

  const [skillId, setSkillId] = useState("");
  const [skillPath, setSkillPath] = useState("");
  const [benchmarkPath, setBenchmarkPath] = useState("");
  const [sealPath, setSealPath] = useState("");
  const [tracesPath, setTracesPath] = useState("");
  const [candidatesText, setCandidatesText] = useState("");
  const [maxRounds, setMaxRounds] = useState(String(cappedMax));
  const [formError, setFormError] = useState<string | null>(null);

  async function handleSubmit(event: FormEvent) {
    event.preventDefault();
    setFormError(null);

    const trimmedSkillId = skillId.trim();
    const trimmedSkillPath = skillPath.trim();
    const trimmedBenchmarkPath = benchmarkPath.trim();
    const trimmedSealPath = sealPath.trim();
    const trimmedTracesPath = tracesPath.trim();
    const candidatePaths = candidatesText
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.length > 0);

    if (!trimmedSkillId && !trimmedSkillPath) {
      setFormError("스킬 ID 또는 스킬 파일 경로 중 하나 이상을 입력해 주세요.");
      return;
    }
    if (!trimmedBenchmarkPath && !trimmedSkillId) {
      setFormError("스킬 파일 경로를 직접 지정할 때는 봉인된 기준 파일 경로도 입력해 주세요.");
      return;
    }
    if (candidatePaths.length > cappedMax) {
      setFormError(`후보 스킬 경로는 최대 ${cappedMax}개까지 입력할 수 있습니다.`);
      return;
    }

    const parsedRounds = Number(maxRounds);
    const boundedRounds =
      Number.isInteger(parsedRounds) && parsedRounds >= 1 && parsedRounds <= cappedMax
        ? parsedRounds
        : cappedMax;

    const payload: StartHillClimbInput = {
      ...(trimmedSkillId ? { skillId: trimmedSkillId } : {}),
      ...(trimmedSkillPath ? { skillPath: trimmedSkillPath } : {}),
      ...(trimmedBenchmarkPath ? { benchmarkPath: trimmedBenchmarkPath } : {}),
      ...(trimmedSealPath ? { sealPath: trimmedSealPath } : {}),
      ...(trimmedTracesPath ? { tracesPath: trimmedTracesPath } : {}),
      ...(candidatePaths.length > 0 ? { candidatePaths } : {}),
      maxRounds: boundedRounds,
    };

    const started = await onStartRun(payload);
    if (started) {
      onStarted?.(started);
      setCandidatesText("");
    }
  }

  return (
    <Card className="border border-line">
      <CardHeader>
        <CardTitle>오프라인 스킬 개선 실행</CardTitle>
        <CardDescription>
          유료 모델 호출 없이 로컬 skill-eval-loop 작업 폴더 안의 스킬과 봉인된 기준 파일로 단조
          개선 시험을 시작합니다.
        </CardDescription>
      </CardHeader>
      <form onSubmit={(event) => void handleSubmit(event)} data-testid="hill-climb-start-form">
        <CardContent className="space-y-3">
          <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
            <div className="space-y-1 text-xs">
              <label htmlFor={`${fieldId}-skill-id`} className="block font-medium text-fg2">
                스킬 ID (선택)
              </label>
              <Input
                id={`${fieldId}-skill-id`}
                type="text"
                value={skillId}
                onChange={(e) => setSkillId(e.target.value)}
                placeholder="예: ops-audit 또는 control-desk"
                className="font-mono"
                data-testid="hill-climb-skill-id-input"
              />
            </div>

            <div className="space-y-1 text-xs">
              <label htmlFor={`${fieldId}-skill-path`} className="block font-medium text-fg2">
                스킬 파일 경로 (선택)
              </label>
              <Input
                id={`${fieldId}-skill-path`}
                type="text"
                value={skillPath}
                onChange={(e) => setSkillPath(e.target.value)}
                placeholder="skill-eval-loop/inputs/base/SKILL.md"
                className="font-mono"
                data-testid="hill-climb-skill-path-input"
              />
            </div>

            <div className="space-y-1 text-xs">
              <span className="block font-medium text-fg2">최대 라운드</span>
              <Select value={maxRounds} onValueChange={setMaxRounds}>
                <SelectTrigger className="w-full" data-testid="hill-climb-max-rounds-select">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {roundOptions.map((value) => (
                    <SelectItem key={value} value={value}>
                      {value}라운드
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>

          <div className="space-y-1 text-xs">
            <label htmlFor={`${fieldId}-benchmark-path`} className="block font-medium text-fg2">
              기준 벤치마크 파일 경로 (스킬 파일 직접 지정 시 필수)
            </label>
            <Input
              id={`${fieldId}-benchmark-path`}
              type="text"
              value={benchmarkPath}
              onChange={(e) => setBenchmarkPath(e.target.value)}
              placeholder="skill-eval-loop/inputs/bench.json"
              className="font-mono"
              data-testid="hill-climb-benchmark-path-input"
            />
          </div>

          <details
            className="rounded-[var(--r-md)] border border-line bg-s2 px-3.5 py-2.5 text-xs"
            data-testid="hill-climb-advanced-options"
          >
            <summary className="cursor-pointer font-medium text-fg2">
              고급 입력 (후보 파일 · 봉인 파일 · 실행 추적)
            </summary>
            <div className="mt-3 space-y-3">
              <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                <div className="space-y-1 text-xs">
                  <label htmlFor={`${fieldId}-seal-path`} className="block font-medium text-fg2">
                    봉인 파일 경로 (선택)
                  </label>
                  <Input
                    id={`${fieldId}-seal-path`}
                    type="text"
                    value={sealPath}
                    onChange={(e) => setSealPath(e.target.value)}
                    placeholder="skill-eval-loop/inputs/bench.seal.json"
                    className="font-mono"
                    data-testid="hill-climb-seal-path-input"
                  />
                </div>
                <div className="space-y-1 text-xs">
                  <label htmlFor={`${fieldId}-traces-path`} className="block font-medium text-fg2">
                    실행 추적 경로 (선택)
                  </label>
                  <Input
                    id={`${fieldId}-traces-path`}
                    type="text"
                    value={tracesPath}
                    onChange={(e) => setTracesPath(e.target.value)}
                    placeholder="skill-eval-loop/inputs/traces.json"
                    className="font-mono"
                    data-testid="hill-climb-traces-path-input"
                  />
                </div>
              </div>

              <div className="space-y-1 text-xs">
                <label
                  htmlFor={`${fieldId}-candidates-path`}
                  className="block font-medium text-fg2"
                >
                  후보 스킬 파일 경로 (줄바꿈 구분 · 최대 {cappedMax}개)
                </label>
                <Textarea
                  id={`${fieldId}-candidates-path`}
                  rows={2}
                  value={candidatesText}
                  onChange={(e) => setCandidatesText(e.target.value)}
                  placeholder="skill-eval-loop/inputs/cand1/SKILL.md"
                  className="font-mono"
                  data-testid="hill-climb-candidates-input"
                />
              </div>
            </div>
          </details>

          {(formError || error) && (
            <p
              className="text-xs text-[var(--failed)]"
              role="alert"
              data-testid="hill-climb-start-error"
            >
              {formError ?? error}
            </p>
          )}
        </CardContent>
        <CardFooter className="justify-between">
          <span className="text-2xs text-fg3">유료 모델 호출 0회 · 오프라인 기준 실행</span>
          <Button type="submit" disabled={starting} data-testid="hill-climb-submit-btn">
            {starting ? "개선 시험 실행 중…" : "오프라인 개선 실행"}
          </Button>
        </CardFooter>
      </form>
    </Card>
  );
}
