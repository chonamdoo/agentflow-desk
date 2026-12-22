import { MessageSquareText } from "lucide-react";
import {
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from "@/components/ui/dropdown-menu";
import { agoLocalized } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { type SideChatEntry, useSideChats, useSideChatTitle } from "@/lib/side-chat";
import { useLayoutStore } from "@/stores/layout";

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

export function PastSideChats({ parentId }: { parentId: string }) {
  const { t, lang } = useI18n();
  const titleOf = useSideChatTitle("sideChat.untitled");
  const chats = useSideChats(parentId);
  const openSideChat = useLayoutStore((s) => s.openSideChat);
  if (chats.length === 0) return null;
  return (
    <>
      <DropdownMenuSeparator />
      <DropdownMenuGroup className="max-h-48 overflow-y-auto">
        <DropdownMenuLabel>{t("sideChat.reopenPast")}</DropdownMenuLabel>
        {chats.map((chat) => (
          <DropdownMenuItem key={chat.id} onSelect={() => openSideChat(parentId, chat.id)}>
            <span className="min-w-0 flex-1 truncate">{titleOf(chat)}</span>
            <span className="shrink-0 text-2xs text-muted-foreground">
              {agoLocalized(chat.updatedAt, lang)}
            </span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuGroup>
    </>
  );
}
