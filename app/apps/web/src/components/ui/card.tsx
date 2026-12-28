import { cn } from "cn";
import type * as React from "react";
import type { DsStatusTone } from "@/components/ui/badge";

export interface CardProps extends React.ComponentProps<"div"> {
  flat?: boolean;
  elevation?: 1 | 2 | 3;
}

export function Card({ flat = false, elevation = 1, className, ...props }: CardProps) {
  const shadowClass = flat
    ? "shadow-none"
    : elevation === 3
      ? "ds-lift-3"
      : elevation === 2
        ? "ds-lift-2"
        : "ds-lift-1";
  return (
    <div
      data-slot="card"
      data-elevation={flat ? 0 : elevation}
      className={cn("rounded-[var(--r-xl)] bg-lift text-card-foreground", shadowClass, className)}
      {...props}
    />
  );
}

export function CardHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="card-header"
      className={cn("flex flex-col gap-1.5 p-4", className)}
      {...props}
    />
  );
}

export function CardTitle({ className, ...props }: React.ComponentProps<"div">) {
  return <div data-slot="card-title" className={cn("t-title text-fg", className)} {...props} />;
}

export function CardDescription({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="card-description"
      className={cn("text-xs leading-relaxed text-fg3", className)}
      {...props}
    />
  );
}

export function CardContent({ className, ...props }: React.ComponentProps<"div">) {
  return <div data-slot="card-content" className={cn("p-4 pt-0", className)} {...props} />;
}

export function CardFooter({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="card-footer"
      className={cn("flex items-center gap-2 border-t border-line p-4", className)}
      {...props}
    />
  );
}

export interface WellProps extends React.ComponentProps<"div"> {
  tone?: DsStatusTone;
}

export function Well({ tone, className, style, ...props }: WellProps) {
  return (
    <div
      data-slot="well"
      data-tone={tone}
      className={cn("well p-3", tone && "border-l-2 border-l-[var(--tone)] bg-s2", className)}
      style={tone ? ({ "--tone": `var(--${tone})`, ...style } as React.CSSProperties) : style}
      {...props}
    />
  );
}

export interface StatCardProps extends React.ComponentProps<"div"> {
  label: React.ReactNode;
  value: React.ReactNode;
  detail?: React.ReactNode;
}

export function StatCard({ label, value, detail, className, ...props }: StatCardProps) {
  return (
    <div data-slot="stat-card" className={cn("stat", className)} {...props}>
      <div className="l">{label}</div>
      <div className="v text-fg">{value}</div>
      {detail && <div className="d">{detail}</div>}
    </div>
  );
}

export interface RowItemProps extends React.ComponentProps<"button"> {
  current?: boolean;
}

export function RowItem({ current, className, type = "button", ...props }: RowItemProps) {
  return (
    <button
      type={type}
      data-slot="row-item"
      aria-current={current ? "true" : undefined}
      className={cn("row-item", className)}
      {...props}
    />
  );
}

export interface MeterProps extends React.ComponentProps<"div"> {
  value: number;
  max?: number;
  tone?: DsStatusTone;
}

export function Meter({ value, max = 100, tone, className, style, ...props }: MeterProps) {
  const pct = max > 0 ? Math.max(0, Math.min(100, (value / max) * 100)) : 0;
  return (
    <div
      data-slot="meter"
      role="progressbar"
      aria-valuenow={value}
      aria-valuemin={0}
      aria-valuemax={max}
      data-tone={tone}
      data-empty={pct === 0 ? "" : undefined}
      className={cn("meter", className)}
      style={tone ? ({ "--tone": `var(--${tone})`, ...style } as React.CSSProperties) : style}
      {...props}
    >
      <i style={{ width: `${pct}%` }} />
    </div>
  );
}

export interface KeyValueItem {
  label: React.ReactNode;
  value: React.ReactNode;
  key?: string;
}

export function KeyValueList({
  items,
  className,
  ...props
}: Omit<React.ComponentProps<"dl">, "children"> & {
  items: readonly KeyValueItem[];
}) {
  return (
    <dl data-slot="kv-list" className={cn("kv", className)} {...props}>
      {items.map((item, idx) => (
        <div key={item.key ?? `${idx}`} className="contents">
          <dt>{item.label}</dt>
          <dd>{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}
