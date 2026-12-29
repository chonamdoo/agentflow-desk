import { useState } from "react";
import { SettingRow } from "@/components/settings/settings-ui";
import { Badge } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/lib/i18n";
import {
  type ConnectorGateState,
  configureChannelConnector,
  type ExternalConnectorStatus,
  MESSENGER_PROVIDER_LABELS,
} from "./channels-api";

type SwitchableConnector = ExternalConnectorStatus & { readonly autoReceive: boolean };

function hasReceiveSwitch(connector: ExternalConnectorStatus): connector is SwitchableConnector {
  return (
    connector.kind === "telegram" &&
    connector.transportMode === "polling" &&
    typeof connector.autoReceive === "boolean"
  );
}

function receiveBadge(
  { autoReceive, pollingActive, state }: SwitchableConnector,
  gateBlocked: boolean,
) {
  if (!autoReceive) {
    return { tone: "idle", icon: "idle", label: "channels.receive.off" } as const;
  }
  if (gateBlocked || state === "error") {
    return { tone: "idle", icon: "queued", label: "channels.receive.notNow" } as const;
  }
  if (typeof pollingActive !== "boolean") return null;
  return pollingActive
    ? ({ tone: "done", icon: "check", label: "channels.receive.on" } as const)
    : ({ tone: "idle", icon: "queued", label: "channels.receive.notNow" } as const);
}

export function TelegramReceiveSwitches({
  connectors,
  gate,
  blocked = false,
  onReload,
}: {
  readonly connectors: readonly ExternalConnectorStatus[];
  readonly gate?: ConnectorGateState | null;
  readonly blocked?: boolean;
  readonly onReload: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ id: string; reason: string } | null>(null);
  const gateBlocked = Boolean(gate?.blocked) || blocked;
  const rows = connectors.filter(hasReceiveSwitch);
  if (rows.length === 0) return null;

  async function save(connectorId: string, autoReceive: boolean) {
    if (gateBlocked) return;
    setBusyId(connectorId);
    setFailure(null);
    try {
      await configureChannelConnector("telegram", { config: { autoReceive } }, connectorId);
      await onReload();
    } catch (error) {
      setFailure({
        id: connectorId,
        reason: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setBusyId(null);
    }
  }

  const channel = MESSENGER_PROVIDER_LABELS.telegram;
  return (
    <section className="flex flex-col gap-3" data-testid="telegram-receive-section">
      {rows.map((connector) => {
        const name = rows.length > 1 ? connector.label : channel;
        const account = connector.accountLabel || null;
        const shared = rows.filter((other) => other.label === connector.label).length > 1;
        const sharedAccount =
          account !== null &&
          rows.some(
            (other) =>
              other.id !== connector.id &&
              other.label === connector.label &&
              other.accountLabel === account,
          );
        const detail = sharedAccount
          ? `${account} · ${connector.id}`
          : account || (shared ? connector.id : null);
        const switchName = rows.length > 1 && detail ? `${name} (${detail})` : name;
        const badge = receiveBadge(connector, gateBlocked);
        const help = !connector.autoReceive
          ? t("channels.receive.offHelp")
          : connector.boundBotCount === 0
            ? t("channels.receive.noBotHelp")
            : undefined;
        return (
          <div
            key={connector.id}
            className="flex flex-col gap-2"
            data-testid={`telegram-receive-${connector.id}`}
          >
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="t-ui min-w-0 font-semibold text-fg [overflow-wrap:anywhere]">
                {name}
              </h2>
              {badge ? (
                <Badge tone={badge.tone} icon={badge.icon}>
                  {t(badge.label)}
                </Badge>
              ) : null}
              {connector.lastError ? (
                <p role="status" className="t-2xs min-w-0 text-fg3 [overflow-wrap:anywhere]">
                  {t("channels.receive.lastError", { reason: connector.lastError })}
                </p>
              ) : null}
              {rows.length > 1 && detail ? (
                <span className="t-2xs min-w-0 text-fg3 [overflow-wrap:anywhere]">{detail}</span>
              ) : null}
            </div>
            <div className="card">
              <SettingRow label={t("channels.receive.label")} help={help}>
                <Switch
                  aria-label={`${switchName}: ${t("channels.receive.label")}`}
                  data-testid={`telegram-receive-switch-${connector.id}`}
                  checked={connector.autoReceive}
                  disabled={busyId !== null || gateBlocked}
                  onCheckedChange={(on) => void save(connector.id, on)}
                />
              </SettingRow>
            </div>
            {failure?.id === connector.id ? (
              <p role="alert" className="t-2xs text-[var(--failed)] [overflow-wrap:anywhere]">
                {t("channels.receive.failed", { reason: failure.reason })}
              </p>
            ) : null}
          </div>
        );
      })}
    </section>
  );
}
