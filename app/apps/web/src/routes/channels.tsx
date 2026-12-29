import { useNavigate } from "@tanstack/react-router";
import { ConnectionsHub } from "@/components/connections/connections-hub";
import type { ConnectionsTab } from "@/components/connections/connections-model";

export type ChannelsTab = "connectors" | "pairings" | "tickets" | "inbound" | "catalog";

export interface ChannelsPageProps {
  readonly initialTab?: ChannelsTab;
}

export function ChannelsPage({ initialTab = "connectors" }: ChannelsPageProps = {}) {
  const navigate = useNavigate();
  const mappedTab: ConnectionsTab = "channels";
  const initialAdvancedTab =
    initialTab === "pairings" || initialTab === "tickets" || initialTab === "inbound" || initialTab === "catalog"
      ? initialTab
      : undefined;
  const handleOpenExternalBotRoom = (roomId: string) => {
    const trimmed = roomId.trim();
    if (!trimmed) return;
    void navigate({
      to: "/bots",
      search: { room: trimmed },
    });
  };
  return (
    <div className="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:px-6 sm:py-6" data-testid="channels-page">
      <div className="mx-auto max-w-5xl">
        <ConnectionsHub
          initialTab={mappedTab}
          initialAdvancedTab={initialAdvancedTab}
          onOpenExternalBotRoom={handleOpenExternalBotRoom}
        />
      </div>
    </div>
  );
}
