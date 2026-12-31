import type { DsContextMenuEntry } from "@/components/ui/context-menu";
import type { useI18n } from "@/lib/i18n";

export interface BotContextMenuTarget {
  readonly botId: string;
  readonly name: string;
  readonly autonomyLevel: number;
  readonly paused: boolean;
  readonly estopped?: boolean;
  readonly archived?: boolean;
}

export interface BuildBotContextMenuEntriesArgs {
  readonly target: BotContextMenuTarget;
  readonly t: ReturnType<typeof useI18n>["t"];
  readonly viewOnly: boolean;
  readonly offline?: boolean;
  readonly estopActive?: boolean;
  readonly onOpenChat: () => void;
  readonly onCopyId: () => void;
  readonly onSetAutonomy: (level: 0 | 1 | 2) => void;
  readonly onOpenSettings: () => void;
  readonly onTogglePause: () => void;
  readonly onDelete: () => void;
}

export function buildBotContextMenuEntries({
  target,
  t,
  viewOnly,
  offline = false,
  estopActive = false,
  onOpenChat,
  onCopyId,
  onSetAutonomy,
  onOpenSettings,
  onTogglePause,
  onDelete,
}: BuildBotContextMenuEntriesArgs): DsContextMenuEntry[] {
  const stopped = target.paused || Boolean(target.estopped);
  const blockedByEstop = estopActive || Boolean(target.estopped);
  const locked = viewOnly || offline || Boolean(target.archived);
  const estopLocked = locked || blockedByEstop;
  const disabledReason = viewOnly
    ? t("connection.viewOnlyReadonly")
    : offline
      ? t("botMenu.offline")
      : undefined;
  const estopDisabledReason =
    disabledReason ?? (blockedByEstop ? t("stopAll.activeTitle") : undefined);
  const level = target.autonomyLevel;

  return [
    {
      kind: "item",
      id: "open-chat",
      label: t("botMenu.openChat"),
      onSelect: onOpenChat,
    },
    {
      kind: "item",
      id: "copy-id",
      label: t("botMenu.copyId"),
      onSelect: onCopyId,
    },
    { kind: "separator" },
    { kind: "group", label: t("botMenu.confirmRule") },
    {
      kind: "item",
      id: "tier-0",
      label: t("botMenu.confirmAlways"),
      checked: level === 0,
      disabled: estopLocked,
      disabledReason: estopDisabledReason,
      onSelect: () => onSetAutonomy(0),
    },
    {
      kind: "item",
      id: "tier-1",
      label: t("botMenu.confirmRisky"),
      checked: level === 1,
      disabled: estopLocked,
      disabledReason: estopDisabledReason,
      onSelect: () => onSetAutonomy(1),
    },
    {
      kind: "item",
      id: "tier-2",
      label: t("botMenu.confirmAuto"),
      checked: level >= 2,
      disabled: estopLocked,
      disabledReason: estopDisabledReason,
      onSelect: () => onSetAutonomy(2),
    },
    { kind: "separator" },
    {
      kind: "item",
      id: "bot-settings",
      label: t("botMenu.settings"),
      onSelect: onOpenSettings,
    },
    {
      kind: "item",
      id: "bot-toggle-pause",
      label: stopped ? t("botMenu.resume") : t("botMenu.pause"),
      disabled: stopped ? estopLocked : locked,
      disabledReason: stopped ? estopDisabledReason : disabledReason,
      onSelect: onTogglePause,
    },
    { kind: "separator" },
    {
      kind: "item",
      id: "bot-delete",
      label: t("botMenu.delete"),
      danger: true,
      disabled: locked,
      disabledReason,
      onSelect: onDelete,
    },
  ];
}
