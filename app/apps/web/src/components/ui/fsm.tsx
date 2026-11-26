import { cn } from "cn";
import type * as React from "react";
import type { ApprovalActionClass } from "@/components/ui/approval-card";
import { Badge, type CardState, type DsStatusTone } from "@/components/ui/badge";
import { DsIcon } from "@/components/ui/ds-icon";

export type BotRunState =
  | "QUEUED"
  | "PRECHECK"
  | "RUNNING"
  | "WAITING_APPROVAL"
  | "WAITING_HUMAN_WALL"
  | "WAITING_DELEGATION"
  | "VERIFYING"
  | "AWAITING_SIGNOFF"
  | "NEEDS_YOU"
  | "QUIET_SKIP"
  | "DONE"
  | "FAILED"
  | "CANCELLED"
  | "ESTOPPED";

export type DeliverableState = "DRAFT" | "VALIDATED" | "SIGNED_OFF" | "SEALED" | "INVALID";

export type BotComputerState =
  | "BLOCKED_RECOVERY"
  | "AUTONOMOUS"
  | "WAITING_HUMAN_WALL"
  | "WAITING_APPROVAL"
  | "HUMAN_CONTROL"
  | "HANDBACK_VERIFIED";

export type RoomState =
  | "IDLE"
  | "ROUTING"
  | "TURN_ACTIVE"
  | "AWAITING_OWNER"
  | "HALTED_LOOP"
  | "HALTED_BUDGET"
  | "ESTOPPED";

export const BOT_RUN_STATES: Readonly<
  Record<
    BotRunState,
    { labelKo: string; terminal: boolean; cardState: CardState; tone: DsStatusTone }
  >
> = {
  QUEUED: { labelKo: "대기열에 올라감", terminal: false, cardState: "QUEUED", tone: "idle" },
  PRECHECK: { labelKo: "실행 전 점검", terminal: false, cardState: "WORKING", tone: "running" },
  RUNNING: { labelKo: "실행 중", terminal: false, cardState: "WORKING", tone: "running" },
  WAITING_APPROVAL: {
    labelKo: "확인 필요",
    terminal: false,
    cardState: "NEEDS_YOU",
    tone: "needs",
  },
  WAITING_HUMAN_WALL: {
    labelKo: "사람 벽 대기",
    terminal: false,
    cardState: "NEEDS_YOU",
    tone: "needs",
  },
  WAITING_DELEGATION: {
    labelKo: "맡긴 작업 대기",
    terminal: false,
    cardState: "WORKING",
    tone: "running",
  },
  VERIFYING: { labelKo: "검증 중", terminal: false, cardState: "WORKING", tone: "running" },
  AWAITING_SIGNOFF: {
    labelKo: "서명 대기",
    terminal: false,
    cardState: "NEEDS_YOU",
    tone: "needs",
  },
  NEEDS_YOU: { labelKo: "확인 필요", terminal: false, cardState: "NEEDS_YOU", tone: "needs" },
  QUIET_SKIP: {
    labelKo: "조용히 건너뜀 · 종결",
    terminal: true,
    cardState: "IDLE",
    tone: "idle",
  },
  DONE: { labelKo: "완료 · 종결", terminal: true, cardState: "READY_TO_MERGE", tone: "done" },
  FAILED: { labelKo: "실패 · 종결", terminal: true, cardState: "BLOCKED", tone: "failed" },
  CANCELLED: { labelKo: "종료됨 · 종결", terminal: true, cardState: "CANCELLED", tone: "idle" },
  ESTOPPED: {
    labelKo: "전체 봇 멈춤 · 종결",
    terminal: true,
    cardState: "CANCELLED",
    tone: "failed",
  },
};

export const BOT_COMPUTER_STATES: Readonly<
  Record<BotComputerState, { labelKo: string; tone: DsStatusTone }>
> = {
  BLOCKED_RECOVERY: { labelKo: "복구만 가능", tone: "failed" },
  AUTONOMOUS: { labelKo: "봇이 혼자 조작", tone: "running" },
  WAITING_HUMAN_WALL: { labelKo: "사람 벽에서 멈춤", tone: "needs" },
  WAITING_APPROVAL: { labelKo: "확인 필요", tone: "needs" },
  HUMAN_CONTROL: { labelKo: "사람이 조작 · 봇 관측 전면 차단", tone: "human" },
  HANDBACK_VERIFIED: { labelKo: "반환 검증 완료", tone: "done" },
};

export const ROOM_STATES: Readonly<Record<RoomState, { labelKo: string; tone: DsStatusTone }>> = {
  IDLE: { labelKo: "턴 없음", tone: "idle" },
  ROUTING: { labelKo: "다음 차례를 고르는 중", tone: "running" },
  TURN_ACTIVE: { labelKo: "한 봇이 턴을 쥐고 있음", tone: "running" },
  AWAITING_OWNER: { labelKo: "주인 결정 대기", tone: "needs" },
  HALTED_LOOP: { labelKo: "순환 감지로 멈춤", tone: "refusal" },
  HALTED_BUDGET: { labelKo: "예산 소진으로 멈춤", tone: "refusal" },
  ESTOPPED: { labelKo: "전체 봇 멈춤", tone: "failed" },
};

export const ACTION_CLASS_SPEC: Readonly<
  Record<
    ApprovalActionClass,
    { sideEffectForced: boolean; promotable: boolean; descriptionKo: string }
  >
> = {
  read_local: {
    sideEffectForced: false,
    promotable: true,
    descriptionKo: "이 기기의 로컬 파일을 읽습니다",
  },
  read_remote_verified: {
    sideEffectForced: false,
    promotable: true,
    descriptionKo: "출처가 검증된 원격을 읽습니다",
  },
  read_remote: {
    sideEffectForced: false,
    promotable: true,
    descriptionKo: "임의의 원격을 읽습니다",
  },
  draft_local: {
    sideEffectForced: false,
    promotable: true,
    descriptionKo: "보내지 않는 초안을 만듭니다",
  },
  write_scoped: {
    sideEffectForced: true,
    promotable: true,
    descriptionKo: "범위 안 경로에 씁니다",
  },
  write_external: { sideEffectForced: true, promotable: true, descriptionKo: "범위 밖에 씁니다" },
  send: { sideEffectForced: true, promotable: true, descriptionKo: "바깥으로 내보냅니다" },
  financial: { sideEffectForced: true, promotable: false, descriptionKo: "돈이 움직입니다" },
  destructive: {
    sideEffectForced: true,
    promotable: false,
    descriptionKo: "되돌릴 수 없게 지웁니다",
  },
  bot_contact: {
    sideEffectForced: true,
    promotable: true,
    descriptionKo: "다른 봇에게 말을 겁니다",
  },
  credential_fill: {
    sideEffectForced: true,
    promotable: false,
    descriptionKo: "자격 증명을 채웁니다",
  },
  af_delegate: {
    sideEffectForced: true,
    promotable: true,
    descriptionKo: "코딩 작업을 프로젝트에 맡깁니다",
  },
};

export const ANTI_LOOP_CONDITIONS = [
  { id: "max_hops", label: "max_hops", limit: "6", descriptionKo: "한 룸에서 턴이 넘어간 횟수" },
  {
    id: "duplicate_edge",
    label: "중복 간선",
    limit: "(from, to) 1회",
    descriptionKo: "같은 두 봇 사이를 두 번 오가면 멈춥니다",
  },
  {
    id: "bot_visits",
    label: "봇 방문",
    limit: "2회",
    descriptionKo: "한 봇이 세 번째로 턴을 받을 수 없습니다",
  },
  {
    id: "no_progress",
    label: "무진전",
    limit: "정규화 (to, brief_sha256)",
    descriptionKo: "같은 상대에게 같은 내용을 다시 보내면 멈춥니다",
  },
  { id: "wall_clock", label: "최대 실행 시간", limit: "30분", descriptionKo: "WakeScheduler" },
  { id: "call_rate", label: "호출 빈도", limit: "분당 12회", descriptionKo: "LoopGuard" },
] as const;

export function ProvenancePill({
  children,
  className,
}: {
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <span data-slot="provenance-pill" className={cn("prov", className)}>
      <DsIcon name="info" size={13} />
      <span>{children}</span>
    </span>
  );
}

export function DeliverableFlow({
  current,
  signoffRequired = false,
  invalid = false,
  className,
}: {
  current?: DeliverableState;
  signoffRequired?: boolean;
  invalid?: boolean;
  className?: string;
}) {
  const steps: DeliverableState[] = invalid
    ? ["DRAFT", "INVALID"]
    : signoffRequired
      ? ["DRAFT", "VALIDATED", "SIGNED_OFF", "SEALED"]
      : ["DRAFT", "VALIDATED", "SEALED"];

  return (
    <div data-slot="deliverable-flow" className={cn("flow", className)}>
      {steps.map((step, idx) => (
        <div key={step} className="contents">
          {idx > 0 && (
            <span className="a">
              <DsIcon name="chevR" size={16} />
            </span>
          )}
          <span
            className={cn("n", current === step && "ring-1 ring-fg/35")}
            data-t={step === "SEALED" ? "end" : step === "INVALID" ? "bad" : undefined}
            aria-current={current === step ? "step" : undefined}
          >
            {step}
          </span>
        </div>
      ))}
    </div>
  );
}

export function ActionClassBadge({
  actionClass,
  className,
}: {
  actionClass: ApprovalActionClass;
  className?: string;
}) {
  const spec = ACTION_CLASS_SPEC[actionClass];
  return (
    <Badge
      data-action-class={actionClass}
      data-side-effect={spec.sideEffectForced ? "1" : "0"}
      tone={spec.sideEffectForced ? (spec.promotable ? "needs" : "failed") : "idle"}
      icon={spec.sideEffectForced ? "warn" : "info"}
      className={cn("mono", className)}
      title={spec.descriptionKo}
    >
      {actionClass}
    </Badge>
  );
}

export function FsmStateCard({
  code,
  caption,
  tone,
  terminal = false,
  className,
}: {
  code: string;
  caption: string;
  tone?: DsStatusTone;
  terminal?: boolean;
  className?: string;
}) {
  return (
    <div
      data-slot="fsm-state-card"
      data-end={terminal ? "" : undefined}
      className={cn("fsm-s", className)}
    >
      <p className="flex items-center gap-[9px]">
        {tone && (
          <span
            className="size-2 shrink-0 rounded-full"
            style={{ background: `var(--${tone})` }}
            aria-hidden="true"
          />
        )}
        <span className="c min-w-0 flex-1">{code}</span>
      </p>
      <p className="k">{caption}</p>
    </div>
  );
}
