import type { InboxItem } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Wrench } from "lucide-react";
import { useRef } from "react";
import { toast } from "sonner";
import type { BotsStatusPayload } from "@/components/bots/bots-api";
import { BOTS_STATUS_KEY, LIVE_BOTS_STATUS, useBotsStatus } from "@/components/shell/bots-status";
import { Button } from "@/components/ui/button";
import { ApiRequestError, useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { offlineActionErrorMessage, useClientDisconnected } from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

export function PrFeedbackFixButton({ item }: { item: InboxItem }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t, lang } = useI18n();
  const available = isCapabilityAvailable(useCapabilities(), "sessions.pr_feedback");
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const estop = useBotsStatus(LIVE_BOTS_STATUS, 15_000).data?.estop ?? false;
  const blockedReason = viewOnly
    ? VIEW_ONLY_CHANGE_REASON
    : disconnected
      ? offlineActionErrorMessage(lang)
      : estop
        ? t("workAssist.fix.estop")
        : null;
  const sending = useRef(false);
  const fix = useMutation({
    mutationFn: () => client.prFeedbackFix.start(item.id),
    onSuccess: ({ duplicate }) => {
      toast.success(t(duplicate ? "workAssist.fix.already" : "workAssist.fix.started"));
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
    onError: async (error) => {
      toast.error(t("workAssist.fix.failed"), { description: error.message });
      const code = error instanceof ApiRequestError ? error.code : null;
      if (code === "estop_active") {
        await queryClient.cancelQueries({ queryKey: BOTS_STATUS_KEY });
        queryClient.setQueryData<BotsStatusPayload>(BOTS_STATUS_KEY, (status) => ({
          ...(status ?? { runDriverRunning: true, classBEnabled: true }),
          estop: true,
          updatedAt: undefined,
        }));
        void queryClient.invalidateQueries({ queryKey: BOTS_STATUS_KEY });
      }
      if (code === "capability_unavailable") {
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
      }
      sending.current = false;
    },
  });
  const switchedOff =
    fix.error instanceof ApiRequestError && fix.error.code === "capability_unavailable";
  if (!available || switchedOff || !item.sessionId || !item.pr || item.automationRunId) return null;
  const send = () => {
    if (sending.current || fix.isPending || fix.isSuccess) return;
    sending.current = true;
    fix.mutate();
  };
  return (
    <>
      <Button
        size="sm"
        variant="outline"
        data-testid="inbox-pr-feedback-fix"
        onClick={send}
        disabled={fix.isPending || fix.isSuccess || blockedReason !== null}
        title={blockedReason ?? t("workAssist.fix.hint")}
      >
        <Wrench /> {t(fix.isPending ? "workAssist.fix.starting" : "workAssist.fix.action")}
      </Button>
      {estop && !viewOnly && !disconnected && (
        <span role="status" className="w-full text-2xs text-muted-foreground">
          {blockedReason}
        </span>
      )}
    </>
  );
}
