import type { DeviceDiscoveryResponse, DeviceQueryKind, NetworkStatus } from "@codeden/contracts";
import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { SettingRow, SettingsSection } from "./settings-ui";

function formatKinds(kinds: readonly DeviceQueryKind[], emptyLabel: string): string {
  return kinds.length > 0 ? kinds.join(", ") : emptyLabel;
}

export function DeviceQuerySupport({ status }: { status: NetworkStatus }) {
  const client = useClient();
  const capabilities = useCapabilities();
  const { t } = useI18n();
  const standardDevices = status.devices.filter((device) => device.scope === "mobile:standard");
  const [selectedDeviceId, setSelectedDeviceId] = useState(standardDevices[0]?.id ?? "");
  const [botId, setBotId] = useState("");
  const [conversationId, setConversationId] = useState("");
  const [pendingSeq, setPendingSeq] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<{ scopeKey: string; data: DeviceDiscoveryResponse } | null>(
    null,
  );
  const seqRef = useRef(0);

  if (!isCapabilityAvailable(capabilities, "personal_assist.device_query")) {
    return null;
  }
  if (standardDevices.length === 0) {
    return null;
  }

  const loading = pendingSeq !== null;
  const activeDeviceId = standardDevices.some((d) => d.id === selectedDeviceId)
    ? selectedDeviceId
    : (standardDevices[0]?.id ?? "");
  const scopeKey = `${activeDeviceId}\u0000${botId.trim()}\u0000${conversationId.trim()}`;
  const visibleResult = result?.scopeKey === scopeKey ? result.data : null;
  const canCheck =
    !loading &&
    activeDeviceId.length > 0 &&
    botId.trim().length > 0 &&
    conversationId.trim().length > 0;

  const resetForScopeChange = () => {
    seqRef.current += 1;
    setPendingSeq(null);
    setResult(null);
    setError(null);
  };

  const checkSupport = async () => {
    if (!canCheck) return;
    seqRef.current += 1;
    const seq = seqRef.current;
    const targetScope = scopeKey;
    setPendingSeq(seq);
    setError(null);
    try {
      const data = await client.network.discoverDeviceQueries({
        deviceId: activeDeviceId,
        botId: botId.trim(),
        conversationId: conversationId.trim(),
      });
      if (seq !== seqRef.current) return;
      setResult({ scopeKey: targetScope, data });
    } catch (err) {
      if (seq !== seqRef.current) return;
      setResult(null);
      setError(err instanceof Error ? err.message : t("settings.features.deviceDiscoveryError"));
    } finally {
      setPendingSeq((current) => (current === seq ? null : current));
    }
  };

  return (
    <SettingsSection
      testId="settings-device-query-support"
      title={t("settings.features.deviceDiscoveryTitle")}
      description={t("settings.features.deviceDiscoveryDesc")}
    >
      <SettingRow label={t("settings.features.deviceDiscoveryDevice")} stacked>
        <div className="flex flex-wrap items-center gap-[var(--s2u)]">
          <select
            aria-label={t("settings.features.deviceDiscoveryDevice")}
            data-testid="device-discovery-select"
            value={activeDeviceId}
            onChange={(e) => {
              resetForScopeChange();
              setSelectedDeviceId(e.target.value);
            }}
            className="in h-8 px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
          >
            {standardDevices.map((device) => (
              <option key={device.id} value={device.id}>
                {device.label.trim() || device.platform || device.id}
              </option>
            ))}
          </select>
          <Input
            aria-label={t("settings.features.deviceDiscoveryBotId")}
            data-testid="device-discovery-bot-id"
            placeholder={t("settings.features.deviceDiscoveryBotId")}
            value={botId}
            onChange={(e) => {
              resetForScopeChange();
              setBotId(e.target.value);
            }}
            className="h-8 w-40 text-xs"
          />
          <Input
            aria-label={t("settings.features.deviceDiscoveryConversationId")}
            data-testid="device-discovery-conversation-id"
            placeholder={t("settings.features.deviceDiscoveryConversationId")}
            value={conversationId}
            onChange={(e) => {
              resetForScopeChange();
              setConversationId(e.target.value);
            }}
            className="h-8 w-44 text-xs"
          />
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="device-discovery-check"
            disabled={!canCheck}
            onClick={() => void checkSupport()}
          >
            {loading
              ? t("settings.features.deviceDiscoveryChecking")
              : t("settings.features.deviceDiscoveryCheck")}
          </Button>
        </div>
        {error && (
          <p role="alert" data-testid="device-discovery-error" className="t-2xs text-destructive">
            {error}
          </p>
        )}
        {visibleResult && (
          <dl
            data-testid="device-discovery-result"
            className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-[var(--s3u)] gap-y-[var(--s1u)] rounded-[var(--r-md)] border border-[var(--line,var(--border))] p-[var(--s3u)] text-xs"
          >
            <dt className="text-muted-foreground">
              {visibleResult.online
                ? t("settings.features.deviceDiscoveryOnline")
                : t("settings.features.deviceDiscoveryOffline")}
            </dt>
            <dd className="font-mono">{visibleResult.deviceId}</dd>
            <dt className="text-muted-foreground">
              {t("settings.features.deviceDiscoverySupported")}
            </dt>
            <dd data-testid="device-discovery-supported">
              {formatKinds(
                visibleResult.supportedKinds,
                t("settings.features.deviceDiscoveryNone"),
              )}
            </dd>
            <dt className="text-muted-foreground">
              {t("settings.features.deviceDiscoveryAllowed")}
            </dt>
            <dd data-testid="device-discovery-allowed">
              {formatKinds(visibleResult.allowedKinds, t("settings.features.deviceDiscoveryNone"))}
            </dd>
            <dt className="text-muted-foreground">
              {t("settings.features.deviceDiscoveryAvailable")}
            </dt>
            <dd data-testid="device-discovery-available" className="font-medium">
              {formatKinds(
                visibleResult.availableKinds,
                t("settings.features.deviceDiscoveryNone"),
              )}
            </dd>
          </dl>
        )}
      </SettingRow>
    </SettingsSection>
  );
}
