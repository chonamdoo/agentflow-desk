import type { MouseEvent } from "react";
import { DsContextMenu, type DsContextMenuEntry } from "@/components/ui/context-menu";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";

export interface BotMessageMenuTarget {
  readonly messageId: string;
  readonly sender: string;
  readonly content: string;
  readonly selection: string;
  readonly x: number;
  readonly y: number;
}

export function messageMenuPlace(event: MouseEvent<HTMLElement>, feed: HTMLElement | null) {
  event.preventDefault();
  const selected = window.getSelection();
  const inFeed =
    !!feed?.contains(selected?.anchorNode ?? null) && feed.contains(selected?.focusNode ?? null);
  return {
    selection: inFeed ? (selected?.toString().trim() ?? "") : "",
    x: event.clientX,
    y: event.clientY,
  };
}

export function BotMessageMenu({
  target,
  botId,
  settingsOpen,
  onFind,
  onToggleSettings,
  onClose,
}: {
  target: BotMessageMenuTarget;
  botId: string | undefined;
  settingsOpen: boolean;
  onFind: () => void;
  onToggleSettings: () => void;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const item = (id: string, label: string, onSelect: () => void): DsContextMenuEntry => ({
    kind: "item",
    id,
    label,
    onSelect,
  });
  return (
    <DsContextMenu
      open
      x={target.x}
      y={target.y}
      header={{ title: target.sender, subtitle: target.messageId }}
      entries={[
        { kind: "group", label: t("bots.menu.message") },
        ...(target.selection
          ? [
              item(
                "copy-selection",
                t("bots.menu.copySelection"),
                () => void copyWithFeedback(target.selection),
              ),
            ]
          : []),
        item(
          "copy-message",
          t("bots.menu.copyMessage"),
          () => void copyWithFeedback(target.content),
        ),
        item("find", t("bots.menu.find"), onFind),
        { kind: "separator" },
        { kind: "group", label: t("bots.menu.bot") },
        item(
          "toggle-settings",
          t(settingsOpen ? "bots.menu.closeSettings" : "bots.menu.openSettings"),
          onToggleSettings,
        ),
        ...(botId
          ? [item("copy-bot-id", t("bots.menu.copyBotId"), () => void copyWithFeedback(botId))]
          : []),
      ]}
      onClose={onClose}
    />
  );
}
