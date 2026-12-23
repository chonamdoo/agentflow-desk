import { MessageSquareText } from "lucide-react";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { useI18n } from "@/lib/i18n";
import type { SideChatEntry } from "@/lib/side-chat";

export function SideChatMenuItem({
  entry,
  turnId,
  label,
}: {
  entry: SideChatEntry;
  turnId?: string;
  label: "sideChat.ask" | "sideChat.askAside";
}) {
  const { t } = useI18n();
  return (
    <DropdownMenuItem
      disabled={entry.reason !== null || entry.pending}
      onSelect={() => entry.start(turnId)}
    >
      <MessageSquareText aria-hidden="true" />
      <span className="flex min-w-0 flex-col">
        {t(label)}
        {entry.reason ? (
          <span className="text-2xs text-muted-foreground">{entry.reason}</span>
        ) : null}
      </span>
    </DropdownMenuItem>
  );
}
