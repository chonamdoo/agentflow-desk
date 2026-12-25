import { cn } from "cn";
import { Chip } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { DsIcon } from "@/components/ui/ds-icon";

export interface HoldControlsProps {
  repoName: string;
  generation?: number;
  onPause?: () => void;
  onCancelHold?: () => void;
  onClearHold?: () => void;
  className?: string;
}

export function HoldControls({
  repoName,
  generation,
  onPause,
  onCancelHold,
  onClearHold,
  className,
}: HoldControlsProps) {
  return (
    <Card data-slot="hold-controls" className={cn("p-[var(--s5u)]", className)}>
      <div className="mb-[var(--s4u)] flex items-center gap-[var(--s3u)]">
        <span className="min-w-0 flex-1 t-ui text-fg">자동 작업 잠김 · {repoName}</span>
        {generation !== undefined && <Chip>gen {generation}</Chip>}
      </div>
      <div className="flex flex-wrap items-center gap-[11px]">
        <Button variant="action" onClick={onPause}>
          <DsIcon name="paused" size={14} />
          <span>멈춤</span>
        </Button>
        <Button variant="danger" onClick={onCancelHold}>
          <DsIcon name="cancelled" size={14} />
          <span>작업 끝내기 · 잠김</span>
        </Button>
        <Button variant="secondary" onClick={onClearHold}>
          <DsIcon name="play" size={14} />
          <span>잠김 해제</span>
        </Button>
      </div>
      <p className="mt-[var(--s4u)] t-2xs ink3">
        작업 끝내기 · 잠김 상태에서는 멈춤으로 전환할 수 없습니다. 해제는 끝나지 않은 run이 있으면{" "}
        <code>hold_unfulfilled</code>로 막힙니다.
      </p>
    </Card>
  );
}

export interface ContainmentGradeBannerProps {
  grade?: "C" | "D";
  containment?: string;
  className?: string;
}

export function ContainmentGradeBanner({
  grade = "D",
  containment = "seatbelt",
  className,
}: ContainmentGradeBannerProps) {
  return (
    <div
      data-slot="containment-grade-banner"
      data-grade={grade}
      className={cn(
        "rounded-[var(--r-xl)] bg-[color-mix(in_oklch,var(--refusal)_8%,transparent)] p-[var(--s3u)] shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_color-mix(in_oklch,var(--refusal)_34%,transparent)]",
        className,
      )}
    >
      <p className="flex items-start gap-[9px]">
        <span className="mt-px shrink-0 text-refusal">
          <DsIcon name="shield" size={15} />
        </span>
        <span className="grid min-w-0 flex-1 gap-[var(--s1u)]">
          <span className="t-2xs font-bold text-refusal">
            범위 등급 {grade} · containment: {containment}
          </span>
          <span className="t-2xs leading-[1.6] ink2">
            이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고,
            새 실행은 막히고, 알려진 프로세스는 끝냅니다.
          </span>
        </span>
      </p>
    </div>
  );
}
