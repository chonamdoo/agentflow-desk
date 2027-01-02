import type { RefreshModelsResponse, Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useEnabledProviders } from "@/lib/queries";
import { useSnapshotDiagnosticsStore } from "@/stores/snapshot-diagnostics";
import { resolveRefreshDiscoverySummary } from "./discovery-status";

export function useRefreshModels() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang, t } = useI18n();
  const providers = useEnabledProviders();
  const inFlight = useRef(false);
  const [asking, setAsking] = useState<readonly string[]>([]);

  const refresh = async (providerIds: readonly string[]) => {
    if (inFlight.current || providerIds.length === 0) return;
    inFlight.current = true;
    setAsking(providerIds);
    const outcomes = await Promise.all(
      providerIds.map(
        async (
          id,
        ): Promise<
          | { readonly ok: true; readonly result: RefreshModelsResponse }
          | {
              readonly ok: false;
              readonly reason: string | null;
              readonly result?: RefreshModelsResponse;
            }
        > => {
          const baseSeq = queryClient.getQueryData<Snapshot>(snapshotKey)?.seq ?? null;
          const baseRevision = useSnapshotDiagnosticsStore.getState().snapshotRevision;
          try {
            const result = await client.refreshModels(id);
            queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
              if (!s) return s;
              if (useSnapshotDiagnosticsStore.getState().snapshotRevision !== baseRevision)
                return s;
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
                            discoveryError: result.error,
                            discoveryFailureKind: result.discoveryFailureKind ?? undefined,
                            omittedModelCount: result.omittedModelCount,
                            omittedModelReasons: result.omittedModelReasons,
                            fetchedAt: result.fetchedAt,
                          },
                        }
                      : p,
                  ),
                },
              };
            });
            if (result.status === "failed") {
              const summary = resolveRefreshDiscoverySummary(result, lang);
              const reason =
                summary.kind === "none"
                  ? result.error
                  : summary.detail
                    ? `${summary.title} · ${summary.detail}`
                    : summary.title;
              return { ok: false, reason, result };
            }
            return { ok: true, result };
          } catch (error) {
            return { ok: false, reason: (error as Error).message };
          }
        },
      ),
    );
    await queryClient.invalidateQueries({ queryKey: snapshotKey });
    inFlight.current = false;
    setAsking([]);
    const name = (id: string) => providers.find((p) => p.id === id)?.displayName ?? id;
    providerIds.forEach((id, index) => {
      const outcome = outcomes[index];
      if (!outcome) return;
      if (!outcome.ok) {
        toast.error(t("models.refreshFailed", { name: name(id) }), {
          description: outcome.reason ?? undefined,
        });
      } else {
        const summary = resolveRefreshDiscoverySummary(outcome.result, lang);
        const description =
          summary.kind === "partial_omitted"
            ? summary.detail
              ? `${summary.title} · ${summary.detail}`
              : summary.title
            : undefined;
        toast.success(t("models.refreshed", { name: name(id) }), {
          ...(description ? { description } : {}),
        });
      }
    });
  };

  return { refresh, asking, refreshing: asking.length > 0 };
}
