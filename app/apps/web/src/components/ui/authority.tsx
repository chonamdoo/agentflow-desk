import { cn } from "cn";
import type * as React from "react";
import { type KeyValueItem, KeyValueList } from "@/components/ui/card";
import { DsIcon } from "@/components/ui/ds-icon";

export interface AuthoritySummaryProps extends React.ComponentProps<"div"> {
  heading?: React.ReactNode;
  items?: readonly KeyValueItem[];
}

export function AuthoritySummary({
  heading = "Nara 검증 요약 · ActionDescriptor 직접 생성",
  items,
  children,
  className,
  ...props
}: AuthoritySummaryProps) {
  return (
    <div
      data-slot="authority-summary"
      data-authority="verified"
      className={cn("authority", className)}
      {...props}
    >
      <p className="ah">
        <DsIcon name="shield" size={13} />
        <span>{heading}</span>
      </p>
      {items && items.length > 0 && <KeyValueList items={items} />}
      {children}
    </div>
  );
}

export interface BotProseProps {
  heading?: string;
  text: string;
  className?: string;
  "data-testid"?: string;
}

export function BotProse({
  heading = "봇이 쓴 글 (참고용, 판정 입력 아님)",
  text,
  className,
  "data-testid": testId,
}: BotProseProps) {
  return (
    <div
      data-slot="bot-prose"
      data-authority="untrusted-bot-text"
      data-testid={testId}
      className={cn("bot-prose", className)}
    >
      <span className="bh">{heading}</span>
      {text}
    </div>
  );
}

export interface ReadOnlyDelegationLinkProps {
  label?: string;
  note?: string;
  href?: string;
  onOpen?: () => void;
  className?: string;
}

export function ReadOnlyDelegationLink({
  label = "af 워크플로에서 승인 열기",
  note = "여기에는 승인·머지 실행 버튼이 없습니다.",
  href,
  onOpen,
  className,
}: ReadOnlyDelegationLinkProps) {
  return (
    <div data-slot="readonly-delegation-link" className={cn("mt-[var(--s4u)]", className)}>
      {href ? (
        <a
          href={href}
          className="inline-flex items-center gap-[var(--s2u)] t-2xs text-human underline underline-offset-2"
        >
          <DsIcon name="chevR" size={13} />
          <span>{label}</span>
        </a>
      ) : (
        <button
          type="button"
          onClick={onOpen}
          className="inline-flex cursor-pointer items-center gap-[var(--s2u)] border-0 bg-transparent p-0 t-2xs text-human underline underline-offset-2"
        >
          <DsIcon name="chevR" size={13} />
          <span>{label}</span>
        </button>
      )}
      {note && <p className="mt-[var(--s2u)] t-3xs ink4">{note}</p>}
    </div>
  );
}
