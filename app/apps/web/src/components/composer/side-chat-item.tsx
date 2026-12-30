import { MessageSquareText } from "lucide-react";
import { useCallback, useState } from "react";
import {
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
} from "@/components/ui/dropdown-menu";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import {
  type SideChatEntry,
  useAskedSideChats,
  useOpenSideChat,
  useSideChatTitle,
} from "@/lib/side-chat";

export function SideChatMenuItem({
  entry,
  turnId,
  label,
  showIcon = false,
}: {
  entry: SideChatEntry;
  turnId?: string;
  label: "sideChat.ask" | "sideChat.askAside";
  showIcon?: boolean;
}) {
  const { t } = useI18n();
  return (
    <DropdownMenuItem
      disabled={entry.reason !== null || entry.pending}
      onSelect={() => entry.start(turnId)}
    >
      {showIcon && <MessageSquareText aria-hidden="true" />}
      <span className="flex min-w-0 flex-col">
        {t(label)}
        {entry.reason ? (
          <span className="text-2xs text-muted-foreground">{entry.reason}</span>
        ) : null}
      </span>
    </DropdownMenuItem>
  );
}

const RECENT = 5;

export function PastSideChats({ parentId }: { parentId: string }) {
  const { t, lang } = useI18n();
  const titleOf = useSideChatTitle("sideChat.untitled");
  const chats = useAskedSideChats(parentId);
  const open = useOpenSideChat();
  const [all, setAll] = useState(false);
  const focusOnShow = useCallback((node: HTMLDivElement | null) => node?.focus(), []);
  if (chats.length === 0) return null;
  return (
    <>
      <DropdownMenuSeparator />
      <DropdownMenuGroup>
        <DropdownMenuLabel>{t("sideChat.reopenPast")}</DropdownMenuLabel>
        {(all ? chats : chats.slice(0, RECENT)).map((chat, index) => (
          <DropdownMenuItem
            key={chat.id}
            ref={all && index === RECENT ? focusOnShow : undefined}
            onSelect={() => open(parentId, chat.id)}
          >
            <span className="min-w-0 flex-1 truncate">{titleOf(chat)}</span>
            <span className="shrink-0 text-2xs text-muted-foreground">
              {ago(chat.updatedAt, lang)}
            </span>
          </DropdownMenuItem>
        ))}
        {!all && chats.length > RECENT ? (
          <DropdownMenuItem
            onSelect={(event) => {
              event.preventDefault();
              setAll(true);
            }}
          >
            {t("sideChat.showAll")}
          </DropdownMenuItem>
        ) : null}
      </DropdownMenuGroup>
    </>
  );
}
