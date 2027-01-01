import type { Session } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RotateCcw } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import { useWriteBlockedReason } from "@/lib/view-only";

export function RestartResume({ session, running }: { session: Session; running: boolean }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const blockedReason = useWriteBlockedReason();
  const api = client.restartResume;
  const queryKey = ["restart-resume", session.id, session.status, session.updatedAt];
  const { data: resumable = false } = useQuery({
    queryKey,
    enabled: !running && api !== undefined,
    retry: false,
    queryFn: async () => (await api?.isResumable(session.id)) ?? false,
  });
  const resume = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async () => {
      if (isClientDisconnected()) throw createOfflineApiError();
      await api?.resume(session.id);
    },
    onSuccess: () => queryClient.setQueryData(queryKey, false),
    onError: (error) => {
      toast.error(isClientDisconnected() ? offlineActionErrorMessage() : error.message);
      void queryClient.invalidateQueries({ queryKey });
    },
  });
  if (running || !resumable) return null;
  return (
    <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-6 pb-2 max-[599.98px]:px-3">
      <div
        role="status"
        data-testid="restart-resume"
        className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-lg)] bg-[var(--hov)] px-3 py-2"
      >
        <span className="flex min-w-0 flex-1 items-center gap-2 text-[length:var(--t-2xs)] text-[var(--fg2)]">
          <RotateCcw aria-hidden="true" className="size-3.5 shrink-0" />
          <span className="min-w-0 break-keep">{t("thread.restartResume.text")}</span>
        </span>
        <Button
          size="xs"
          data-testid="restart-resume-btn"
          disabled={blockedReason !== null || resume.isPending}
          title={blockedReason ?? undefined}
          onClick={() => resume.mutate()}
        >
          {t("thread.restartResume.button")}
        </Button>
      </div>
    </div>
  );
}
