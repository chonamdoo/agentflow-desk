import { Plus } from "lucide-react";
import { useState } from "react";
import type { BotRoomSummary } from "@/components/bots/bot-workspace";
import type { BotRoomChange, PostStopBotRoomResult } from "@/components/bots/bots-api";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { type MessageKey, useI18n } from "@/lib/i18n";

const HOP_CHOICES = [2, 4, 6];

const REFUSALS: Record<string, MessageKey> = {
  room_member_not_eligible: "bots.group.notEligible",
  room_turn_active: "bots.group.answering",
  scope_paused: "bots.group.firstPaused",
  turn_seq_conflict: "bots.group.changed",
  room_not_active: "bots.group.ended",
};

export interface RoomBot {
  readonly botId: string;
  readonly name: string;
  readonly role?: string | null;
  readonly roomEligible?: boolean;
  readonly status?: string;
}

function BotRow({ bot, children }: { bot: RoomBot; children?: React.ReactNode }) {
  return (
    <li className="flex items-center gap-3 border-line border-b py-2 last:border-b-0">
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate font-medium text-foreground text-sm">{bot.name}</span>
        {bot.role && <span className="truncate text-muted-foreground text-xs">{bot.role}</span>}
      </span>
      {children}
    </li>
  );
}

export function RoomSettings({
  room,
  bots,
  onChange,
}: {
  room: BotRoomSummary;
  bots: readonly RoomBot[];
  onChange: (roomId: string, change: BotRoomChange) => Promise<PostStopBotRoomResult>;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const [adding, setAdding] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const members = room.members ?? [];
  const hops = room.pipelineMaxHops;
  const lead = (hops === undefined ? room.coordinatorBotId : undefined) ?? members[0];
  const answering = room.state === "TURN_ACTIVE" ? room.turnOwner : undefined;
  const usable = bots.filter((bot) => bot.roomEligible !== false);
  const stopped = bots.filter((bot) => bot.roomEligible === false && bot.status === "paused");
  const addable = usable.filter((bot) => !members.includes(bot.botId));
  const has = (list: readonly RoomBot[], botId: string) => list.some((bot) => bot.botId === botId);
  const isGone = (botId: string) => bots.length > 0 && !has(usable, botId) && !has(stopped, botId);
  const gone = members.filter(isGone);
  const kept = members.filter((botId) => !isGone(botId));
  const resting = members.filter((botId) => has(stopped, botId));
  const refused = (next: readonly string[]) =>
    saving || next.some((botId) => isGone(botId) || has(stopped, botId));
  const cannotAdd = refused(kept) || (gone.length > 0 && kept.length > 0);

  async function save(change: BotRoomChange) {
    setSaving(true);
    setError(null);
    const result = await onChange(room.roomId, { ...change, turnSeq: room.turnSeq });
    setSaving(false);
    if (result.ok) return;
    const known = result.code ? REFUSALS[result.code] : undefined;
    setError(known ? t(known) : result.error);
  }

  function saveMembers(memberBotIds: readonly string[]) {
    const leadLeft =
      room.coordinatorBotId !== undefined && !memberBotIds.includes(room.coordinatorBotId);
    const nextLead =
      memberBotIds.find((id) => bots.some((bot) => bot.botId === id && bot.status !== "paused")) ??
      memberBotIds[0];
    void save({ memberBotIds, ...(leadLeft ? { coordinatorBotId: nextLead } : {}) });
  }

  function show(next: boolean) {
    setOpen(next);
    setAdding(false);
    setError(null);
  }

  return (
    <>
      <Button variant="outline" size="sm" onClick={() => show(true)}>
        {t("bots.group.settings")}
      </Button>
      <ActionSheetDialog
        open={open}
        onOpenChange={show}
        testId="room-settings"
        title={t("bots.group.settings")}
        description={t("bots.group.about", { name: room.name })}
      >
        {error && (
          <p role="alert" className="text-destructive text-sm">
            {error}
          </p>
        )}
        {resting.length > 0 && (
          <p className="text-foreground text-sm">
            {t("bots.group.stopped", { count: resting.length })}
          </p>
        )}
        {gone.length > 0 && (
          <div className="flex flex-col items-start gap-2 text-sm">
            <p className="text-foreground">
              {t(kept.length > 0 ? "bots.group.left" : "bots.group.allLeft", {
                count: gone.length,
              })}
            </p>
            {kept.length > 0 && (
              <Button
                variant="outline"
                size="sm"
                disabled={refused(kept)}
                onClick={() => saveMembers(kept)}
              >
                {t("bots.group.clearLeft")}
              </Button>
            )}
          </div>
        )}
        <section aria-label={t("bots.group.members", { count: members.length })}>
          <h3 className="font-semibold text-sm">
            {t("bots.group.members", { count: members.length })}
          </h3>
          <ul>
            {members.map((botId) => {
              const bot = bots.find((item) => item.botId === botId) ?? {
                botId,
                name: t("bots.group.unknownBot"),
                role: botId,
              };
              return (
                <BotRow key={botId} bot={bot}>
                  {isGone(botId) ? (
                    <Badge plain>{t("bots.group.unusable")}</Badge>
                  ) : botId === lead ? (
                    <Badge plain>{t("bots.group.first")}</Badge>
                  ) : botId === answering ? (
                    <Badge plain>{t("bots.group.answeringNow")}</Badge>
                  ) : (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={refused(members.filter((id) => id !== botId))}
                      aria-label={t("bots.group.removeNamed", { name: bot.name })}
                      onClick={() => saveMembers(members.filter((id) => id !== botId))}
                    >
                      {t("bots.group.remove")}
                    </Button>
                  )}
                </BotRow>
              );
            })}
          </ul>
        </section>
        {answering && answering !== lead && members.includes(answering) && (
          <p className="text-muted-foreground text-sm">{t("bots.group.answering")}</p>
        )}
        {addable.length === 0 ? (
          stopped.length === 0 && (
            <p className="text-muted-foreground text-sm">{t("bots.group.allIn")}</p>
          )
        ) : adding ? (
          <section aria-label={t("bots.group.add")}>
            <h3 className="font-semibold text-sm">{t("bots.group.add")}</h3>
            <ul>
              {addable.map((bot) => (
                <BotRow key={bot.botId} bot={bot}>
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={cannotAdd}
                    aria-label={t("bots.group.putNamed", { name: bot.name })}
                    onClick={() => saveMembers([...kept, bot.botId])}
                  >
                    {t("bots.group.put")}
                  </Button>
                </BotRow>
              ))}
            </ul>
          </section>
        ) : (
          <Button
            variant="outline"
            size="sm"
            className="self-start"
            disabled={cannotAdd}
            onClick={() => setAdding(true)}
          >
            <Plus aria-hidden="true" />
            {t("bots.group.add")}
          </Button>
        )}
        {hops !== undefined && (
          <section className="flex items-center gap-3 border-line border-t pt-4">
            <span className="flex min-w-0 flex-1 flex-col">
              <span className="font-medium text-foreground text-sm">{t("bots.group.hops")}</span>
              <span className="text-muted-foreground text-xs">{t("bots.group.hopsNote")}</span>
            </span>
            <Select
              value={String(hops)}
              disabled={refused(members)}
              onValueChange={(next) => void save({ maxHops: Number(next) })}
            >
              <SelectTrigger size="sm" aria-label={t("bots.group.hops")}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {[...new Set([...HOP_CHOICES, hops])]
                  .sort((a, b) => a - b)
                  .map((count) => (
                    <SelectItem key={count} value={String(count)}>
                      {t("bots.group.times", { count })}
                    </SelectItem>
                  ))}
              </SelectContent>
            </Select>
          </section>
        )}
      </ActionSheetDialog>
    </>
  );
}

export function EndRoomButton({
  room,
  onEnd,
}: {
  room: BotRoomSummary;
  onEnd: (roomId: string) => Promise<PostStopBotRoomResult>;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const [ending, setEnding] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function end() {
    setEnding(true);
    setError(null);
    const result = await onEnd(room.roomId);
    setEnding(false);
    if (result.ok) setOpen(false);
    else setError(result.error);
  }

  return (
    <AlertDialog
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        setError(null);
      }}
    >
      <AlertDialogTrigger asChild>
        <Button variant="outline" size="sm">
          {t("bots.group.end")}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("bots.group.endTitle", { name: room.name })}</AlertDialogTitle>
          <AlertDialogDescription>{t("bots.group.endBody")}</AlertDialogDescription>
        </AlertDialogHeader>
        {error && (
          <p role="alert" className="text-destructive text-sm">
            {error}
          </p>
        )}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={ending}>{t("ambient.cancel")}</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            disabled={ending}
            onClick={(event) => {
              event.preventDefault();
              void end();
            }}
          >
            {t("bots.group.endConfirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
