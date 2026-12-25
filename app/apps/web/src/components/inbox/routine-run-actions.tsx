import type { InboxItem } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Bot, Play } from "lucide-react";
import { toast } from "sonner";
import { z } from "zod";
import { runBotRoutineNow } from "@/components/bots/bot-templates-api";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

const RoutineOrigin = z.object({
  routine: z.object({ botId: z.string().min(1), routineId: z.string().min(1) }),
});

export function RoutineRunActions({ item, busy }: { item: InboxItem; busy: boolean }) {
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const origin = RoutineOrigin.safeParse(item.resolution);
  const run = useMutation({
    mutationFn: ({ botId, routineId }: { botId: string; routineId: string }) =>
      runBotRoutineNow(botId, routineId),
    onError: (e: Error) => toast.error(t("inbox.routine.failed"), { description: e.message }),
    onSuccess: () =>
      toast.success(t("inbox.routine.started"), { description: t("inbox.routine.startedHint") }),
  });
  if (!origin.success) return null;
  const { botId, routineId } = origin.data.routine;
  return (
    <>
      <Button
        size="sm"
        className="bg-foreground text-background hover:bg-foreground/90"
        onClick={() => run.mutate({ botId, routineId })}
        disabled={busy || run.isPending || viewOnly}
        title={viewOnly ? VIEW_ONLY_CHANGE_REASON : undefined}
      >
        <Play /> {run.isPending ? t("inbox.routine.starting") : t("inbox.routine.runNow")}
      </Button>
      <Button size="sm" variant="outline" asChild>
        <Link to="/bots/$botId" params={{ botId }}>
          <Bot /> {t("inbox.routine.botLink")}
        </Link>
      </Button>
    </>
  );
}
