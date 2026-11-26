import type { AfCard, AfPresetSummary } from "@codeden/contracts";
import { AlertTriangle, FolderGit2, ShieldAlert, ShieldBan } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import type { ExecuteAf } from "./af-card-actions";
import { BEST_EFFORT_NOTICE } from "./af-scope-badge";

export function AfStartDialog({
  projectId,
  card: startTargetCard,
  presets = [],
  activeCards = [],
  refusalMessage = null,
  busy,
  startLocked = false,
  bestEffortNotice = false,
  onOpenChange,
  executeAf,
}: {
  projectId: string;
  card: AfCard | null;
  presets?: AfPresetSummary[];
  activeCards?: AfCard[];
  refusalMessage?: string | null;
  busy: boolean;
  startLocked?: boolean;
  bestEffortNotice?: boolean;
  onOpenChange: (open: boolean) => void;
  executeAf: ExecuteAf;
}) {
  const [startTitle, setStartTitle] = useState(
    startTargetCard?.title || startTargetCard?.key || "",
  );
  const [startTask, setStartTask] = useState(startTargetCard?.title || startTargetCard?.key || "");
  const initialProvider = (() => {
    const p = startTargetCard?.provider;
    if (p === "claude" || p === "codex") return p;
    if (p && presets.some((preset) => preset.name === p)) return p;
    return "claude";
  })();
  const [startProvider, setStartProvider] = useState<string>(initialProvider);
  const normalizedTitle = startTitle.trim().toLowerCase();
  const duplicateCard = activeCards.find(
    (item) =>
      (startTargetCard && item.key === startTargetCard.key) ||
      (normalizedTitle.length > 0 && (item.title ?? "").trim().toLowerCase() === normalizedTitle),
  );
  const workKeyLabel = startTargetCard?.origin ?? startTargetCard?.key ?? "신규 작업 키 자동 생성";

  const onStartSubmit = async () => {
    if (!startTitle.trim()) {
      toast.error("제목을 입력해주세요.");
      return;
    }
    if (!startTask.trim()) {
      toast.error("작업 내용을 입력해주세요.");
      return;
    }
    const cardKey = startTargetCard?.origin?.startsWith("card:")
      ? startTargetCard.origin.slice("card:".length)
      : undefined;

    const started = await executeAf(
      "start",
      {
        project: projectId,
        card: cardKey,
        title: startTitle.trim(),
        task: startTask.trim(),
        provider: startProvider,
        composition: "core-stage1",
      },
      "작업을 시작했습니다.",
    );
    if (started) onOpenChange(false);
  };

  return (
    <Dialog open onOpenChange={onOpenChange}>
      <DialogContent
        data-testid="af-start-dialog"
        className="border-[var(--line-2)] bg-[var(--s1)] shadow-[var(--lift-3)] sm:max-w-[520px]"
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            {startTargetCard && (
              <span className="chip t-3xs py-0.5 font-mono">{startTargetCard.key}</span>
            )}
            <span>{startTargetCard ? "작업 시작" : "새 AgentFlow 작업 시작"}</span>
          </DialogTitle>
          <DialogDescription className="text-[var(--fg3)]">
            실행 위치·모델·권한을 확인한 뒤 시작합니다. 보내는 순간 값이 고정됩니다.
          </DialogDescription>
        </DialogHeader>
        {duplicateCard && (
          <div
            role="status"
            data-testid="af-start-duplicate-notice"
            className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_42%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2.5 text-xs text-[var(--fg2)]"
          >
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-[var(--needs)]" />
            <div>
              <p className="font-medium text-[var(--fg)]">같은 작업이 이미 진행 중입니다</p>
              <p className="mt-0.5 font-mono text-3xs text-[var(--fg3)]">
                {duplicateCard.title || duplicateCard.key} · {duplicateCard.card_state}
              </p>
            </div>
          </div>
        )}
        {refusalMessage && (
          <div
            role="alert"
            data-testid="af-start-refusal-notice"
            className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--refusal)_38%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_12%,var(--s1))] px-3 py-2.5 text-xs text-[var(--refusal)]"
          >
            <ShieldBan className="mt-0.5 size-4 shrink-0" />
            <span>{refusalMessage}</span>
          </div>
        )}
        {bestEffortNotice && (
          <div
            role="alert"
            data-testid="af-start-best-effort-notice"
            className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2 text-xs text-[var(--needs)]"
          >
            <ShieldAlert className="mt-0.5 size-4 shrink-0" />
            <span>{BEST_EFFORT_NOTICE}</span>
          </div>
        )}
        <dl className="kv rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3.5 py-2.5">
          <dt>작업 키</dt>
          <dd className="text-[var(--fg)]">{workKeyLabel}</dd>
          <dt>실행 위치</dt>
          <dd className="inline-flex items-center gap-1.5 text-[var(--fg2)]">
            <FolderGit2 className="size-3.5 text-[var(--fg4)]" />새 워크트리
          </dd>
          <dt>권한</dt>
          <dd className="text-[var(--fg2)]">프로젝트 기본값 · 게이트 검증 적용</dd>
        </dl>
        <div className="space-y-3 py-1 text-sm">
          <div className="space-y-1">
            <label htmlFor="af-task-title" className="text-xs font-medium text-[var(--fg2)]">
              작업 제목
            </label>
            <Input
              id="af-task-title"
              data-testid="af-task-title-input"
              value={startTitle}
              onChange={(e) => setStartTitle(e.target.value)}
              placeholder="예: 카드 목록 화면 구현"
            />
          </div>
          <div className="space-y-1">
            <label htmlFor="af-task-desc" className="text-xs font-medium text-[var(--fg2)]">
              작업 내용 (Task)
            </label>
            <Input
              id="af-task-desc"
              data-testid="af-task-desc-input"
              value={startTask}
              onChange={(e) => setStartTask(e.target.value)}
              placeholder="실행할 작업을 상세히 입력하세요"
            />
          </div>
          <div className="space-y-1">
            <label htmlFor="af-task-provider" className="text-xs font-medium text-[var(--fg2)]">
              모델 제공자 / 프리셋
            </label>
            <select
              id="af-task-provider"
              data-testid="af-task-provider-select"
              value={startProvider}
              onChange={(e) => setStartProvider(e.target.value)}
              className="in w-full px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
            >
              <option value="claude">Claude</option>
              <option value="codex">Codex</option>
              {presets.length > 0 && (
                <optgroup label="프리셋">
                  {presets.map((preset) => (
                    <option key={preset.name} value={preset.name}>
                      {preset.name} ({preset.provider}
                      {preset.model ? ` · ${preset.model}` : ""}
                      {preset.effort ? ` · ${preset.effort}` : ""})
                    </option>
                  ))}
                </optgroup>
              )}
            </select>
          </div>
        </div>
        <DialogFooter>
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            취소
          </Button>
          <Button
            data-testid="af-start-dialog-submit"
            className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
            onClick={onStartSubmit}
            disabled={busy || startLocked}
          >
            시작하기
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
