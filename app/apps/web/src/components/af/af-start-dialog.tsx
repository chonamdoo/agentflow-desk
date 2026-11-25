import type { AfCard, AfPresetSummary } from "@codeden/contracts";
import { ShieldAlert } from "lucide-react";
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
  busy,
  bestEffortNotice = false,
  onOpenChange,
  executeAf,
}: {
  projectId: string;
  card: AfCard | null;
  presets?: AfPresetSummary[];
  busy: boolean;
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
      <DialogContent data-testid="af-start-dialog">
        <DialogHeader>
          <DialogTitle>{startTargetCard ? "작업 시작" : "새 AgentFlow 작업 시작"}</DialogTitle>
          <DialogDescription>실행할 작업 내용과 모델 제공자를 지정하세요.</DialogDescription>
        </DialogHeader>
        {bestEffortNotice && (
          <div
            role="alert"
            data-testid="af-start-best-effort-notice"
            className="flex items-start gap-2 rounded-lg border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-3 py-2 text-xs text-[var(--needs,var(--status-waiting))]"
          >
            <ShieldAlert className="mt-0.5 size-4 shrink-0" />
            <span>{BEST_EFFORT_NOTICE}</span>
          </div>
        )}
        <div className="space-y-3 py-2 text-sm">
          <div className="space-y-1">
            <label htmlFor="af-task-title" className="text-xs font-medium text-foreground">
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
            <label htmlFor="af-task-desc" className="text-xs font-medium text-foreground">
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
            <label htmlFor="af-task-provider" className="text-xs font-medium text-foreground">
              모델 제공자 / 프리셋
            </label>
            <select
              id="af-task-provider"
              data-testid="af-task-provider-select"
              value={startProvider}
              onChange={(e) => setStartProvider(e.target.value)}
              className="w-full rounded-lg border border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--background))] px-3 py-1.5 text-xs text-[var(--fg,var(--foreground))] outline-none focus:border-[var(--ring)]"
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
            className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
            onClick={onStartSubmit}
            disabled={busy}
          >
            시작하기
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
