import type { Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useEnabledProviders } from "@/lib/queries";
import { useSnapshotDiagnosticsStore } from "@/stores/snapshot-diagnostics";

export function useRefreshModels() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const providers = useEnabledProviders();
  const inFlight = useRef(false);
  const [asking, setAsking] = useState<readonly string[]>([]);

  const refresh = async (providerIds: readonly string[]) => {
    if (inFlight.current || providerIds.length === 0) return;
    inFlight.current = true;
    setAsking(providerIds);
    const failures = await Promise.all(
      providerIds.map(async (id) => {
        const baseSeq = queryClient.getQueryData<Snapshot>(snapshotKey)?.seq ?? null;
        const baseRevision = useSnapshotDiagnosticsStore.getState().snapshotRevision;
        try {
          const result = await client.refreshModels(id);
          if (result.status === "failed") return { id, reason: result.error };
          queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
            if (!s) return s;
            if (useSnapshotDiagnosticsStore.getState().snapshotRevision !== baseRevision) return s;
            if (baseSeq !== null && s.seq > baseSeq) return s;
            if (!s.runner.providers.some((p) => p.id === id)) return s;
            return {
              ...s,
              runner: {
                ...s.runner,
                providers: s.runner.providers.map((p) =>
                  p.id === id
                    ? {
                        ...p,
                        models: result.models,
                        capabilities: {
                          ...p.capabilities,
                          discoveryStatus: result.status,
                          discoveryError: null,
                        },
                      }
                    : p,
                ),
              },
            };
          });
          return null;
        } catch (error) {
          return { id, reason: (error as Error).message };
        }
      }),
    );
    await queryClient.invalidateQueries({ queryKey: snapshotKey });
    inFlight.current = false;
    setAsking([]);
    const name = (id: string) => providers.find((p) => p.id === id)?.displayName ?? id;
    providerIds.forEach((id, index) => {
      const failure = failures[index];
      if (failure) {
        toast.error(t("models.refreshFailed", { name: name(id) }), {
          description: failure.reason ?? undefined,
        });
      } else {
        toast.success(t("models.refreshed", { name: name(id) }));
      }
    });
  };

  return { refresh, asking, refreshing: asking.length > 0 };
}
