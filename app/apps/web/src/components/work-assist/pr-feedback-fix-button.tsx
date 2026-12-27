import type { InboxItem } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Wrench } from "lucide-react";
import { toast } from "sonner";
import { LIVE_BOTS_STATUS, useBotsStatus } from "@/components/shell/bots-status";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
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
  const fix = useMutation({
    mutationFn: () => client.workAssist.startPrFeedbackFix(item.id),
    onSuccess: ({ duplicate }) => {
      toast.success(t(duplicate ? "workAssist.fix.already" : "workAssist.fix.started"));
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
    onError: (error) => toast.error(t("workAssist.fix.failed"), { description: error.message }),
  });
  if (!available || !item.sessionId || !item.pr || item.automationRunId) return null;
  return (
    <>
      <Button
        size="sm"
        variant="outline"
        data-testid="inbox-pr-feedback-fix"
        onClick={() => fix.mutate()}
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
