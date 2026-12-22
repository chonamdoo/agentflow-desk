import type { QaNodeListResponse } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { LogOut, Monitor } from "lucide-react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { agoLocalized } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { NETWORK_KEY } from "./network-password";
import { SettingsSection } from "./settings-ui";

const QA_NODES_KEY = ["qa", "nodes"] as const;
const PLATFORM_NAMES = { android: "Android", ios: "iOS" } as const;

type QaNode = QaNodeListResponse["nodes"][number];
type ConnectedQaNode = QaNode & { sessionId: string };

function isConnected(node: QaNode): node is ConnectedQaNode {
  return Boolean(node.sessionId) && node.state === "active";
}

export function useConnectedQaNodes(enabled: boolean): ConnectedQaNode[] {
  const client = useClient();
  const { data } = useQuery({
    queryKey: QA_NODES_KEY,
    queryFn: ({ signal }) => client.qa.listNodes({ signal }),
    enabled,
    refetchInterval: 15_000,
    retry: false,
  });
  return enabled ? (data?.nodes ?? []).filter(isConnected) : [];
}

export function QaNodes({ nodes }: { nodes: readonly ConnectedQaNode[] }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t, lang } = useI18n();
  const disconnect = useMutation({
    mutationFn: async (node: ConnectedQaNode) => {
      await client.network.signOutDevice(node.sessionId);
      const next = await client.qa.listNodes();
      queryClient.setQueryData(QA_NODES_KEY, next);
      if (next.nodes.some((n) => n.nodeId === node.nodeId && isConnected(n))) {
        throw new Error(t("settings.qaNodes.stillConnected"));
      }
    },
    onSuccess: (_, node) => toast.success(t("settings.qaNodes.done", { name: node.label })),
    onError: (e) => toast.error(t("settings.qaNodes.error"), { description: e.message }),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: QA_NODES_KEY });
      void queryClient.invalidateQueries({ queryKey: NETWORK_KEY });
    },
  });

  if (nodes.length === 0) return null;

  return (
    <SettingsSection title={t("settings.qaNodes.title")} description={t("settings.qaNodes.desc")}>
      <p className="px-4 py-2.5 text-2xs font-medium text-muted-foreground">
        {t("settings.qaNodes.count", { count: nodes.length })}
      </p>
      {nodes.map((node) => (
        <div
          key={node.nodeId}
          className="flex items-center gap-3 px-4 py-3"
          data-testid="qa-node-row"
        >
          <Monitor className="size-4 shrink-0 text-muted-foreground" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-sm font-medium" title={node.label}>
              {node.label}
            </div>
            <div className="truncate text-2xs text-muted-foreground">
              {[
                ...node.platforms.map((platform) => PLATFORM_NAMES[platform]),
                t("settings.qaNodes.seen", {
                  seen: node.lastSeenAt
                    ? agoLocalized(node.lastSeenAt, lang)
                    : t("settings.network.unknownLastSeen"),
                }),
              ].join(" · ")}
            </div>
          </div>
          <Button
            size="sm"
            variant="outline"
            data-testid="qa-node-disconnect"
            aria-label={t("settings.qaNodes.disconnectNamed", { name: node.label })}
            disabled={disconnect.isPending}
            onClick={() => disconnect.mutate(node)}
          >
            <LogOut /> {t("settings.qaNodes.disconnect")}
          </Button>
        </div>
      ))}
    </SettingsSection>
  );
}
