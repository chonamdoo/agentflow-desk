import type { Session } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import { toast } from "sonner";
import { useI18n } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";

export function useFollowRoleChat() {
  const router = useRouter({ warn: false });
  const queryClient = useQueryClient();
  const { t } = useI18n();
  return async (sentFrom: Session, receivedBy: string) => {
    await queryClient.invalidateQueries({ queryKey: snapshotKey });
    if (router?.state.location.pathname === `/sessions/${sentFrom.id}`) {
      if (sentFrom.role === "pm" && sentFrom.projectId) {
        await router.navigate({
          to: "/projects/$projectId/pm",
          params: { projectId: sentFrom.projectId },
        });
      } else {
        await router.navigate({
          to: "/sessions/$sessionId",
          params: { sessionId: receivedBy },
        });
      }
    }
    toast(t(sentFrom.role === "pm" ? "thread.movedToPm" : "thread.movedToCurrent"));
  };
}
