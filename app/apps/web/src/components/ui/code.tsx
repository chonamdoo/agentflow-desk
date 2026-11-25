import { cn } from "cn";
import type * as React from "react";
import { Badge, Chip, type DsStatusTone } from "@/components/ui/badge";
import { Card } from "@/components/ui/card";
import { DsIcon } from "@/components/ui/ds-icon";

export type AfExitCode = 0 | 1 | 2 | 3 | 4 | 78;

export const EXIT_CODE_SPEC: Readonly<
  Record<AfExitCode, { tone: DsStatusTone; labelKo: string; labelEn: string }>
> = {
  0: {
    tone: "done",
    labelKo: "요청한 일을 했다. 또는 이미 그 상태다",
    labelEn: "Completed or already in state",
  },
  1: { tone: "failed", labelKo: "오류 — 입출력, 손상", labelEn: "I/O or corruption error" },
  2: {
    tone: "refusal",
    labelKo: "거부 — 요청한 일은 하지 않았다",
    labelEn: "Refused — action not performed",
  },
  3: {
    tone: "refusal",
    labelKo: "바쁨 — 기한 안에 lock을 잡지 못했다",
    labelEn: "Busy — lock not acquired in time",
  },
  4: {
    tone: "needs",
    labelKo: "접수되었습니다. 정리 및 작업 기록이 남아 있습니다",
    labelEn: "Accepted — cleanup or ledger record pending",
  },
  78: {
    tone: "failed",
    labelKo: "설정 오류 — scope.json 없음, 등급 미달, kit가 옛 판",
    labelEn: "Configuration error",
  },
};

export type AfRefusalCode =
  | "busy"
  | "run_not_live"
  | "on_hold"
  | "stale_attempt"
  | "already_running"
  | "start_cancelled"
  | "conflict_state"
  | "no_scope"
  | "kit_too_old"
  | "forbidden_in_leaf"
  | "forbidden_role"
  | "hold_unfulfilled"
  | "needs_human"
  | "at_capacity"
  | "attempt_cancelled"
  | "sha_mismatch"
  | "state_root_mismatch"
  | "kit_upgrade_blocked"
  | "project_busy"
  | "project_moved";

export const REFUSAL_CODE_SPEC: Readonly<
  Record<AfRefusalCode, { exitCode: 2 | 3 | 78; tone: "refusal" | "failed"; guidanceKo: string }>
> = {
  busy: { exitCode: 3, tone: "refusal", guidanceKo: "건너뜀. 나중에 다시. 실패로 표시 금지" },
  run_not_live: { exitCode: 2, tone: "refusal", guidanceKo: "건너뜀" },
  on_hold: { exitCode: 2, tone: "refusal", guidanceKo: "건너뜀. 보류 중으로 표시" },
  stale_attempt: { exitCode: 2, tone: "refusal", guidanceKo: "건너뜀. 상태를 다시 읽는다" },
  already_running: { exitCode: 2, tone: "refusal", guidanceKo: "건너뜀" },
  start_cancelled: { exitCode: 2, tone: "refusal", guidanceKo: "취소됨" },
  conflict_state: { exitCode: 2, tone: "refusal", guidanceKo: "알림" },
  no_scope: { exitCode: 78, tone: "failed", guidanceKo: "af scope init · af doctor 안내" },
  kit_too_old: { exitCode: 78, tone: "failed", guidanceKo: "af install 안내" },
  forbidden_in_leaf: { exitCode: 2, tone: "refusal", guidanceKo: "건너뜀 또는 도구 오류" },
  forbidden_role: { exitCode: 2, tone: "refusal", guidanceKo: "도구 오류로 돌려준다" },
  hold_unfulfilled: { exitCode: 2, tone: "refusal", guidanceKo: "취소가 끝나지 않은 run이 있다" },
  needs_human: { exitCode: 2, tone: "refusal", guidanceKo: "INBOX에 올린다" },
  at_capacity: { exitCode: 2, tone: "refusal", guidanceKo: "건너뜀. 카드는 QUEUED" },
  attempt_cancelled: { exitCode: 2, tone: "refusal", guidanceKo: "건너뜀" },
  sha_mismatch: { exitCode: 2, tone: "refusal", guidanceKo: "화면에 알림" },
  state_root_mismatch: {
    exitCode: 78,
    tone: "failed",
    guidanceKo: "두 경로를 보이고 af doctor 안내",
  },
  kit_upgrade_blocked: { exitCode: 78, tone: "failed", guidanceKo: "끝나지 않은 run 목록" },
  project_busy: { exitCode: 2, tone: "refusal", guidanceKo: "알림" },
  project_moved: { exitCode: 2, tone: "refusal", guidanceKo: "--rebind 안내" },
};

export function CodeBlock({ className, ...props }: React.ComponentProps<"pre">) {
  return <pre data-slot="code-block" className={cn("code", className)} {...props} />;
}

export function CommandPill({ className, ...props }: React.ComponentProps<"code">) {
  return <code data-slot="command-pill" className={cn("cmd", className)} {...props} />;
}

export function Kbd({ className, ...props }: React.ComponentProps<"kbd">) {
  return <kbd data-slot="kbd" className={cn("kbd", className)} {...props} />;
}

export function ExitCodeBadge({ code, className }: { code: AfExitCode; className?: string }) {
  const spec = EXIT_CODE_SPEC[code];
  return (
    <Badge
      data-exit-code={code}
      tone={spec.tone}
      title={spec.labelKo}
      className={cn("mono", className)}
    >
      {code}
    </Badge>
  );
}

export function RefusalCodeChip({
  code,
  detail,
  className,
}: {
  code: AfRefusalCode;
  detail?: string;
  className?: string;
}) {
  const spec = REFUSAL_CODE_SPEC[code];
  return (
    <Chip
      data-refusal-code={code}
      data-exit-code={spec.exitCode}
      tone={spec.tone}
      title={spec.guidanceKo}
      className={cn("mono", className)}
    >
      {detail ? `${code} · ${detail}` : code}
    </Chip>
  );
}

export function CleanupPendingCard({
  pending,
  recovery,
  className,
}: {
  pending: readonly string[];
  recovery: readonly string[];
  className?: string;
}) {
  return (
    <Card data-slot="cleanup-pending-card" className={cn("p-3", className)}>
      <p className="mb-2 flex items-center gap-1.5 t-2xs caps ink4">
        <DsIcon name="controller" size={14} />
        <span>cleanup.pending</span>
      </p>
      <div className="flex flex-wrap items-center gap-1.5">
        {pending.map((item) => (
          <Chip key={item} tone="refusal" className="mono">
            {item}
          </Chip>
        ))}
      </div>
      <hr className="hr my-4" />
      <p className="mb-2 flex items-center gap-1.5 t-2xs caps ink4">
        <DsIcon name="info" size={14} />
        <span>cleanup.recovery</span>
      </p>
      {recovery.length > 0 ? (
        <div className="flex flex-wrap items-center gap-1.5">
          {recovery.map((item) => (
            <Chip key={item} className="mono">
              {item}
            </Chip>
          ))}
        </div>
      ) : (
        <p className="t-2xs ink2">비어 있습니다. 범위 밖에서 다음 조작이 일어날 때 정리됩니다.</p>
      )}
    </Card>
  );
}
