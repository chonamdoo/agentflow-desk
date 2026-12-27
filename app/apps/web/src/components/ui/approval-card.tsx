import { cn } from "cn";
import { AuthoritySummary, BotProse } from "@/components/ui/authority";
import { CardStateBadge, Chip } from "@/components/ui/badge";
import { BotCharacter, type BotSilhouette } from "@/components/ui/bot-character";
import { Button } from "@/components/ui/button";
import type { KeyValueItem } from "@/components/ui/card";
import { DsIcon } from "@/components/ui/ds-icon";

export type ApprovalActionClass =
  | "read_local"
  | "read_remote_verified"
  | "read_remote"
  | "draft_local"
  | "write_scoped"
  | "write_external"
  | "send"
  | "financial"
  | "destructive"
  | "bot_contact"
  | "credential_fill"
  | "af_delegate";

export type ApprovalDecisionScope = "once" | "session" | "always" | "deny";

export interface DsApprovalCardProps {
  botName: string;
  botSeed?: string;
  botSilhouette?: BotSilhouette;
  meta: string;
  tool: string;
  actionClass: ApprovalActionClass;
  target: string;
  amount?: string;
  payloadSha256: string;
  policyEpoch: string | number;
  ttlLabel?: string;
  botProse?: string;
  highRisk?: boolean;
  allowSession?: boolean;
  allowAlways?: boolean;
  pendingDecision?: ApprovalDecisionScope | null;
  onDecide?: (scope: ApprovalDecisionScope) => void;
  extraFields?: readonly KeyValueItem[];
  className?: string;
}

const HIGH_RISK_CLASSES = new Set<ApprovalActionClass>([
  "financial",
  "destructive",
  "credential_fill",
]);

export function DsApprovalCard({
  botName,
  botSeed,
  botSilhouette,
  meta,
  tool,
  actionClass,
  target,
  amount,
  payloadSha256,
  policyEpoch,
  ttlLabel,
  botProse,
  highRisk,
  allowSession = true,
  allowAlways = true,
  pendingDecision = null,
  onDecide,
  extraFields,
  className,
}: DsApprovalCardProps) {
  const isHighRisk = highRisk ?? HIGH_RISK_CLASSES.has(actionClass);
  const resolvedTtl = ttlLabel ?? (isHighRisk ? "TTL 5분" : "TTL 10분");
  const fields: KeyValueItem[] = [
    {
      key: "tool",
      label: "tool (class)",
      value: (
        <>
          {tool} <span className="ink3">({actionClass})</span>
        </>
      ),
    },
    { key: "target", label: "target", value: target },
    ...(amount ? [{ key: "amount", label: "amount", value: amount }] : []),
    ...(extraFields ?? []),
    { key: "sha", label: "payload sha256", value: payloadSha256 },
    { key: "epoch", label: "policy_epoch", value: `${policyEpoch} · CAS single-use` },
  ];

  return (
    <article
      data-slot="ds-approval-card"
      data-part="ask"
      data-high-risk={isHighRisk ? "true" : undefined}
      className={cn(
        "ds-card-enter rounded-[var(--r-xl)] bg-[var(--card)] p-[var(--s4u)] shadow-[var(--lift-2)]",
        className,
      )}
    >
      <header className="mb-[var(--s4u)] flex items-center gap-2.5">
        <BotCharacter
          seed={botSeed ?? botName}
          silhouette={botSilhouette}
          state="NEEDS_YOU"
          size={30}
          ground="s1"
        />
        <div className="grid min-w-0 flex-1 gap-0.5">
          <span className="t-ui text-fg">{botName}</span>
          <span className="t-3xs ink4">{meta}</span>
        </div>
        <CardStateBadge state="NEEDS_YOU" />
        <Chip tone={isHighRisk ? "failed" : "needs"} icon="ci">
          {resolvedTtl}
        </Chip>
      </header>

      <AuthoritySummary items={fields} />

      {botProse && (
        <div className="mt-[var(--s3u)]">
          <BotProse text={botProse} />
        </div>
      )}

      {isHighRisk && (
        <p className="mt-[var(--s4u)] flex items-center gap-[var(--s2u)] t-2xs text-failed">
          <DsIcon name="face" size={14} />
          <span>생체 인증 필수 — financial / destructive</span>
        </p>
      )}

      <ul className="mt-[var(--s4u)] flex flex-col gap-[var(--s3u)]">
        <li>
          <Button
            variant="action"
            className="nara-focus-inset"
            pending={pendingDecision === "once"}
            disabled={pendingDecision !== null}
            onClick={() => onDecide?.("once")}
          >
            <DsIcon name={isHighRisk ? "face" : "check"} size={15} />
            <span>{isHighRisk ? "생체 인증으로 승인" : "이번만 승인"}</span>
          </Button>
          {!isHighRisk && (
            <p className="mt-[var(--s1u)] t-3xs ink4">CAS single-use 토큰 1회 소비</p>
          )}
        </li>

        {!isHighRisk && allowSession && (
          <li>
            <Button
              variant="secondary"
              className="nara-focus-inset"
              pending={pendingDecision === "session"}
              disabled={pendingDecision !== null}
              onClick={() => onDecide?.("session")}
            >
              <span>이 세션 동안 허용</span>
            </Button>
            <p className="mt-[var(--s1u)] t-3xs ink4">policy_epoch가 바뀌면 자동 무효</p>
          </li>
        )}

        {!isHighRisk && allowAlways && (
          <li>
            <Button
              variant="secondary"
              className="nara-focus-inset"
              pending={pendingDecision === "always"}
              disabled={pendingDecision !== null}
              onClick={() => onDecide?.("always")}
            >
              <span>항상 허용</span>
            </Button>
            <p className="mt-[var(--s1u)] t-3xs ink4">
              일일 허용 한도로 전환합니다. 되돌리려면 데스크톱에서 안전 규칙을 변경해야 합니다
            </p>
          </li>
        )}

        <li>
          <Button
            variant="danger"
            className="nara-focus-inset"
            pending={pendingDecision === "deny"}
            disabled={pendingDecision !== null}
            onClick={() => onDecide?.("deny")}
          >
            <DsIcon name="close" size={15} />
            <span>거절하고 이유 적기</span>
          </Button>
        </li>
      </ul>

      <p className="mt-[var(--s4u)] t-3xs ink4">
        거절을 고르면 이유를 적을 수 있고, 그 글이 재작업 지시로 전달됩니다.
      </p>
    </article>
  );
}
