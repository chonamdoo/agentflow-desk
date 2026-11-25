import { cn } from "cn";
import type * as React from "react";
import type { DsStatusTone } from "@/components/ui/badge";
import {
  BotCharacter,
  type BotCharacterState,
  type BotSilhouette,
} from "@/components/ui/bot-character";
import { Kbd } from "@/components/ui/code";
import { DsIcon, type DsIconName } from "@/components/ui/ds-icon";

export interface SubagentChipItem {
  id: string;
  name: string;
  state: BotCharacterState;
  silhouette?: BotSilhouette;
  seed?: string;
}

export function SubagentChipBar({
  parentName,
  activeId,
  childrenItems,
  onSelect,
  className,
}: {
  parentName: string;
  activeId: string | null;
  childrenItems: readonly SubagentChipItem[];
  onSelect?: (id: string | null) => void;
  className?: string;
}) {
  return (
    <div
      data-slot="subagent-chip-bar"
      className={cn("flex flex-wrap items-center gap-[9px]", className)}
    >
      <button
        type="button"
        className="chip"
        aria-pressed={activeId === null}
        onClick={() => onSelect?.(null)}
      >
        <DsIcon name="roles" size={13} />
        <span>{parentName}</span>
      </button>
      {childrenItems.map((child) => {
        const pressed = activeId === child.id;
        return (
          <button
            key={child.id}
            type="button"
            className="chip"
            aria-pressed={pressed}
            onClick={() => onSelect?.(child.id)}
          >
            <BotCharacter
              seed={child.seed ?? child.name}
              silhouette={child.silhouette}
              state={child.state}
              size={16}
              ground={pressed ? "action" : "s2"}
            />
            <span>{child.name}</span>
          </button>
        );
      })}
    </div>
  );
}

export interface ShortcutItem {
  keys: string;
  label: string;
}

export function ShortcutList({
  items,
  className,
}: {
  items: readonly ShortcutItem[];
  className?: string;
}) {
  return (
    <div
      data-slot="shortcut-list"
      className={cn("grid grid-cols-1 gap-[11px] sm:grid-cols-2", className)}
    >
      {items.map((item) => (
        <p key={`${item.keys}-${item.label}`} className="flex items-center gap-[11px]">
          <Kbd className="min-w-[70px] shrink-0 justify-center">{item.keys}</Kbd>
          <span className="min-w-0 flex-1 t-2xs ink2">{item.label}</span>
        </p>
      ))}
    </div>
  );
}

export function AmbientToastCard({
  tone = "needs",
  icon = "needs",
  title,
  detail,
  className,
}: {
  tone?: DsStatusTone;
  icon?: DsIconName;
  title: React.ReactNode;
  detail?: React.ReactNode;
  className?: string;
}) {
  return (
    <div
      data-slot="ambient-toast-card"
      className={cn("toast", className)}
      style={{ "--tone": `var(--${tone})` } as React.CSSProperties}
    >
      <DsIcon name={icon} size={16} />
      <span className="grid min-w-0 flex-1 gap-0.5">
        <span className="t-2xs text-fg">{title}</span>
        {detail && <span className="t-3xs ink4">{detail}</span>}
      </span>
    </div>
  );
}
