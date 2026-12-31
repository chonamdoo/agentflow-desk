import {
  CODEDEN_VERSION,
  classifyRemoteDevice,
  type MobileScope,
  type NetworkAddress,
  type NetworkStatus,
  type RemoteDevice,
  type TailscalePairRequest,
  type TailscalePairResponse,
  type TailscaleServeState,
  type TailscaleStatus,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  CheckCircle2,
  CircleMinus,
  Copy,
  Loader2,
  LogOut,
  Monitor,
  QrCode as QrCodeIcon,
  Radio,
  RefreshCw,
  Smartphone,
  Trash2,
  X,
} from "lucide-react";
import { type CSSProperties, useState } from "react";
import { toast } from "sonner";
import { QrCode } from "@/components/common/qr-code";
import { useNow } from "@/components/factory-view/hooks";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { fetchRawAuthStatus } from "@/lib/api/ws-ticket";
import { copyWithFeedback } from "@/lib/copy";
import { ago, messageTimestamp } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { DeviceQuerySupport } from "./device-query-support";
import { MobileSecretRequestsRow } from "./mobile-secret-requests-row";
import { NETWORK_KEY, NetworkPassword } from "./network-password";
import { PersonalStyleDevices } from "./personal-style-devices";
import {
  QA_NODES_KEY,
  QaNodeProjects,
  QaNodes,
  qaNodeCommand,
  useConnectedQaNodes,
} from "./qa-nodes";
import { SettingRow, SettingsSection } from "./settings-ui";

export const TAILSCALE_KEY = ["network", "tailscale"] as const;
const TAILSCALE_PROBE_KEY = ["network", "tailscale", "probe"] as const;

interface TailscaleVpnProbe {
  installed: boolean;
  connected: boolean;
  backendState: string;
  magicDnsName: string | null;
  tailscaleIpv4: string | null;
  tailnetName: string | null;
  httpsServeEnabled: boolean;
  peerCount: number;
  onlinePeerCount: number;
  error: string | null;
}

async function fetchTailscaleProbe(signal?: AbortSignal): Promise<TailscaleVpnProbe | null> {
  try {
    const res = await fetch("/api/network/tailscale/probe", {
      credentials: "include",
      headers: { accept: "application/json" },
      signal,
    });
    if (!res.ok) return null;
    return (await res.json()) as TailscaleVpnProbe;
  } catch {
    return null;
  }
}

function buildAgentFlowPairUri(
  pairing: TailscalePairResponse,
  baseUrl: string | null,
  version: string,
): string {
  const host = baseUrl ?? `https://${pairing.host}`;
  let env: string | null = null;
  try {
    env = new URL(pairing.qrUri).searchParams.get("env");
  } catch {
    env = null;
  }
  const params = new URLSearchParams({
    host,
    tailscaleHost: host,
    code: pairing.code,
    scope: pairing.scope,
    version,
    agUiTemplate: "/api/ag-ui/bots/{botId}/stream",
  });
  if (env) params.set("env", env);
  return `agentflow://pair?${params.toString()}`;
}

function tailscaleStateStyle(state: TailscaleServeState): {
  tone: string;
  icon: typeof CheckCircle2;
  spin?: boolean;
} {
  switch (state) {
    case "serve_ready":
    case "paired_active":
      return { tone: "var(--done)", icon: CheckCircle2 };
    case "pairing_open":
      return { tone: "var(--running)", icon: Radio };
    case "degraded":
      return { tone: "var(--failed)", icon: AlertTriangle };
    case "checking":
      return { tone: "var(--idle)", icon: Loader2, spin: true };
    default:
      return { tone: "var(--idle)", icon: CircleMinus };
  }
}

const TAILSCALE_STATE_KEY: Record<TailscaleServeState, MessageKey> = {
  disabled: "settings.network.tsState.disabled",
  checking: "settings.network.tsState.checking",
  serve_ready: "settings.network.tsState.serve_ready",
  pairing_open: "settings.network.tsState.pairing_open",
  paired_active: "settings.network.tsState.paired_active",
  degraded: "settings.network.tsState.degraded",
};

const TAILSCALE_SCOPE_KEY: Partial<Record<MobileScope, MessageKey>> = {
  "mobile:standard": "settings.network.tsScopeStandard",
  "mobile:readonly": "settings.network.tsScopeReadonly",
  "qa:node": "settings.qaNodes.title",
};

const KIND_KEY: Record<NetworkAddress["kind"], MessageKey> = {
  local: "settings.network.kindLocal",
  lan: "settings.network.kindLan",
  vpn: "settings.network.kindVpn",
};

/** "iPhone · Safari" from a user agent; good enough to tell your devices apart. */
export function deviceName(userAgent: string): string {
  const ua = userAgent.toLowerCase();
  const device = ua.includes("iphone")
    ? "iPhone"
    : ua.includes("ipad")
      ? "iPad"
      : ua.includes("android")
        ? ua.includes("mobile")
          ? "Android phone"
          : "Android tablet"
        : ua.includes("mac os")
          ? "Mac"
          : ua.includes("windows")
            ? "Windows"
            : ua.includes("linux")
              ? "Linux"
              : "Device";
  const browser = ua.includes("edg/")
    ? "Edge"
    : ua.includes("firefox") || ua.includes("fxios")
      ? "Firefox"
      : ua.includes("chrome") || ua.includes("crios")
        ? "Chrome"
        : ua.includes("safari")
          ? "Safari"
          : null;
  return browser ? `${device} · ${browser}` : device;
}

function AddressCard({ address }: { address: NetworkAddress }) {
  const { t } = useI18n();
  const scannable = address.kind !== "local";
  const kindLabel = t(KIND_KEY[address.kind]);
  return (
    <div className="card flex flex-col gap-2.5 p-3.5" data-testid="network-address">
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="chip t-3xs py-px px-2">{kindLabel}</span>
          {address.label !== kindLabel && <span className="t-2xs ink3">{address.label}</span>}
        </div>
        <button
          type="button"
          className="mono mt-2 flex max-w-full items-center gap-1.5 text-[length:var(--t-2xs)] text-muted-foreground hover:text-foreground pointer-coarse:min-h-10"
          onClick={() => void copyWithFeedback(address.url, t("settings.network.addressCopied"))}
          title={t("settings.network.copyAddress")}
        >
          <span className="truncate">{address.url}</span>
          <Copy className="size-3 shrink-0" />
        </button>
        {address.kind === "local" && (
          <p className="t-3xs ink4 mt-1.5">{t("settings.network.onlyThisComputer")}</p>
        )}
      </div>
      {scannable && (
        <div className="well mt-auto flex justify-center p-2">
          <QrCode
            value={address.url}
            label={`QR code for ${address.url}`}
            className="size-28 shrink-0 p-1 sm:size-32"
          />
        </div>
      )}
    </div>
  );
}

function DeviceRow({
  device,
  onSignOut,
  pending,
  testId = "network-device",
}: {
  device: RemoteDevice;
  onSignOut: () => void;
  pending: boolean;
  testId?: string;
}) {
  const { lang, t } = useI18n();
  const mobile = classifyRemoteDevice(device) === "mobile";
  const Icon = mobile ? Smartphone : Monitor;
  return (
    <div className="flex items-center gap-3 px-4 py-3" data-testid={testId}>
      <Icon className="size-4 shrink-0 text-muted-foreground" />
      <div className="min-w-0 flex-1">
        <div
          className="flex items-center gap-2 truncate text-[length:var(--t-ui)] font-medium"
          title={device.label}
        >
          <span className="truncate">
            {device.scope === "desktop:attach" && device.label
              ? device.label
              : deviceName(device.label)}
          </span>
          {device.scope === "desktop:attach" && (
            <span
              data-testid="ssh-attach-badge"
              className="shrink-0 rounded-full bg-[var(--s2)] px-2 py-0 text-3xs font-medium text-muted-foreground shadow-[inset_0_0_0_1px_var(--line)]"
            >
              desktop:attach
            </span>
          )}
          {device.current && (
            <span className="shrink-0 rounded-full bg-[color-mix(in_oklch,var(--ember,var(--primary))_12%,transparent)] px-2 py-px text-3xs font-medium text-[var(--ember,var(--primary))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--ember,var(--primary))_28%,transparent)]">
              {t("settings.network.thisDevice")}
            </span>
          )}
        </div>
        <div className="truncate text-2xs text-muted-foreground">
          {t("settings.network.deviceMeta", {
            address: device.address ?? t("settings.network.unknownAddress"),
            seen: device.lastSeenAt
              ? ago(device.lastSeenAt, lang)
              : t("settings.network.unknownLastSeen"),
            created: ago(device.createdAt, lang),
          })}
        </div>
      </div>
      <Button size="sm" variant="outline" onClick={onSignOut} disabled={pending}>
        <LogOut /> {t("settings.network.signOut")}
      </Button>
    </div>
  );
}

type PairGrant = Pick<TailscalePairRequest, "scope" | "projectIds">;
type OpenPairing = TailscalePairResponse & PairGrant;

function PairingCard({
  pairing,
  deeplink,
  command,
  projectNames,
  renewing,
  onRenew,
  onHide,
}: {
  pairing: TailscalePairResponse;
  deeplink: string | null;
  command: string | null;
  projectNames: readonly string[];
  renewing: boolean;
  onRenew: () => void;
  onHide: () => void;
}) {
  const { lang, t } = useI18n();
  const now = useNow(1000);
  if (now >= Date.parse(pairing.expiresAt)) {
    return (
      <div
        role="status"
        className="flex flex-wrap items-center gap-2 rounded-[var(--r-lg)] border border-border bg-card p-4"
        data-testid="tailscale-pairing-expired"
      >
        <span className="t-ui min-w-0 flex-1">
          {t(command ? "settings.qaNodes.commandExpired" : "settings.network.tsExpired")}
        </span>
        <Button size="sm" disabled={renewing} onClick={onRenew}>
          <QrCodeIcon /> {t("settings.network.tsRenew")}
        </Button>
        <Button size="sm" variant="ghost" onClick={onHide}>
          <X /> {t("settings.network.tsHide")}
        </Button>
      </div>
    );
  }
  return (
    <div
      className="flex flex-col gap-4 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--ember,var(--primary))_35%,var(--border))] bg-[color-mix(in_oklch,var(--ember,var(--primary))_6%,var(--s1,var(--card)))] p-4 shadow-[var(--lift-2)] sm:flex-row sm:items-center"
      data-testid="tailscale-pairing-card"
    >
      {!command && (
        <QrCode
          value={pairing.qrUri}
          label="Tailscale mobile pairing QR code"
          className="size-36 shrink-0 p-1.5"
        />
      )}
      <div className="min-w-0 flex-1 space-y-2">
        <div className="flex flex-wrap items-center gap-2">
          <span className="t-ui font-semibold">
            {t(command ? "settings.qaNodes.commandHeading" : "settings.network.tsScanHeading")}
          </span>
          <span className="chip t-3xs px-2 py-[var(--s0_5u)]">
            {(() => {
              const scopeKey = TAILSCALE_SCOPE_KEY[pairing.scope];
              return scopeKey ? t(scopeKey) : pairing.scope;
            })()}
          </span>
        </div>
        <p className="text-2xs text-muted-foreground" data-testid="tailscale-pair-expiry">
          {t("settings.network.tsExpiresAt", { time: messageTimestamp(pairing.expiresAt, lang) })}
        </p>
        <dl className="kv">
          <dt>{t("settings.network.tsHost")}</dt>
          <dd>{pairing.host}</dd>
          {!command && pairing.verificationCode && (
            <>
              <dt>{t("settings.network.tsVerificationCode")}</dt>
              <dd
                className="font-mono font-semibold tracking-wider"
                data-testid="tailscale-verification-code"
              >
                {pairing.verificationCode}
              </dd>
            </>
          )}
          {command && (
            <>
              <dt>{t("settings.qaNodes.projects")}</dt>
              <dd>{projectNames.join(", ")}</dd>
            </>
          )}
        </dl>
        <code className="cmd block select-all" data-testid="tailscale-pair-uri">
          {command ?? pairing.qrUri}
        </code>
        {deeplink && (
          <code
            className="cmd block select-all text-muted-foreground"
            data-testid="tailscale-mobile-deeplink"
          >
            {deeplink}
          </code>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            data-testid="tailscale-copy-uri"
            onClick={() =>
              void copyWithFeedback(
                command ?? pairing.qrUri,
                t(command ? "settings.qaNodes.commandCopied" : "settings.network.tsCopyUriToast"),
              )
            }
          >
            <Copy /> {t(command ? "settings.qaNodes.copyCommand" : "settings.network.tsCopyUri")}
          </Button>
          {deeplink && (
            <Button
              size="sm"
              variant="outline"
              data-testid="tailscale-copy-deeplink"
              onClick={() =>
                void copyWithFeedback(deeplink, t("settings.network.tsCopyMobileLinkToast"))
              }
            >
              <Copy /> {t("settings.network.tsCopyMobileLink")}
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            data-testid="tailscale-dismiss-pairing"
            onClick={onHide}
          >
            <X /> {t("settings.network.tsHide")}
          </Button>
        </div>
      </div>
    </div>
  );
}

function TailscaleMobileSection({
  canManageTailscale,
  canRevokeDevices,
  devices,
  onRevokeDevice,
  revoking,
}: {
  canManageTailscale: boolean;
  canRevokeDevices: boolean;
  devices: RemoteDevice[];
  onRevokeDevice: (id: string) => void;
  revoking: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang, t } = useI18n();
  const serverVersion = useSnapshotData((s) => s.serverVersion, CODEDEN_VERSION);
  const [scope, setScope] = useState<MobileScope>("mobile:standard");
  const [pairing, setPairing] = useState<OpenPairing | null>(null);
  const projects = useSnapshotData((s) => s.projects, []);
  const [leftOut, setLeftOut] = useState<readonly string[]>([]);
  const testable = projects.filter((p) => p.archivedAt === null);
  const chosen = testable.map((p) => p.id).filter((id) => !leftOut.includes(id));

  const {
    data: tsStatus,
    error: tsError,
    refetch: recheckStatus,
  } = useQuery({
    queryKey: TAILSCALE_KEY,
    queryFn: () => client.network.tailscale.status(),
    enabled: canManageTailscale,
    refetchInterval: 15_000,
    retry: false,
  });

  const { data: vpnProbe, refetch: recheckVpn } = useQuery({
    queryKey: TAILSCALE_PROBE_KEY,
    queryFn: ({ signal }) => fetchTailscaleProbe(signal),
    enabled: canManageTailscale && client.kind === "http",
    retry: false,
  });

  const recheck = useMutation({
    mutationFn: () =>
      Promise.all([recheckStatus(), client.kind === "http" ? recheckVpn() : undefined]),
  });

  const applyTailscale = (next: TailscaleStatus) => {
    queryClient.setQueryData(TAILSCALE_KEY, next);
    void queryClient.invalidateQueries({ queryKey: ["about", "tailscale"] });
  };

  const toggleTailscale = useMutation({
    mutationFn: (enabled: boolean) =>
      enabled ? client.network.tailscale.enable() : client.network.tailscale.disable(),
    onSuccess: (next) => {
      applyTailscale(next);
      if (!next.enabled) setPairing(null);
      toast.success(
        next.enabled ? t("settings.network.tsOnToast") : t("settings.network.tsOffToast"),
      );
    },
    onError: (e) => toast.error(t("settings.network.tsChangeError"), { description: e.message }),
  });

  const createPairing = useMutation({
    mutationFn: (grant: PairGrant) => client.network.tailscale.pair(grant),
    onSuccess: (res, grant) => {
      setPairing({ ...res, projectIds: grant.projectIds });
      void queryClient.invalidateQueries({ queryKey: TAILSCALE_KEY });
      void queryClient.invalidateQueries({ queryKey: ["about", "tailscale"] });
      toast.success(t(res.nodeId ? "settings.qaNodes.commandToast" : "settings.network.tsQrToast"));
    },
    onError: (e, grant) =>
      toast.error(
        t(
          grant.scope === "qa:node"
            ? "settings.qaNodes.commandError"
            : "settings.network.tsQrError",
        ),
        { description: e.message },
      ),
  });

  const pairedDevicesList = (
    <div className="border-t border-border" data-testid="tailscale-devices">
      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)] px-[var(--s4u)] py-[var(--s2_5u)] text-2xs font-medium text-muted-foreground">
        <span>{t("settings.network.tsPairedDevices", { count: devices.length })}</span>
        <span>기기 연결 해제는 모바일 기기 세션만 끊으며 호스트 CLI 로그인은 유지됩니다.</span>
      </div>
      {devices.length === 0 ? (
        <p className="px-4 pb-3.5 text-[length:var(--t-ui)] text-muted-foreground">
          {t("settings.network.tsNoPairedDevices")}
        </p>
      ) : (
        devices.map((device) => (
          <div
            key={device.id}
            className="flex items-center gap-3 border-t border-border/60 px-4 py-3"
            data-testid="tailscale-mobile-device"
          >
            <Smartphone className="size-4 shrink-0 text-muted-foreground" />
            <div className="min-w-0 flex-1">
              <div
                className="truncate text-[length:var(--t-body)] font-medium"
                title={device.label}
              >
                {device.label || deviceName(device.label)}
              </div>
              <div className="truncate text-2xs text-muted-foreground">
                {t("settings.network.tsDeviceMeta", {
                  seen: device.lastSeenAt
                    ? ago(device.lastSeenAt, lang)
                    : t("settings.network.unknownLastSeen"),
                  paired: ago(device.createdAt, lang),
                })}
              </div>
            </div>
            <Button
              size="sm"
              variant="outline"
              data-testid="tailscale-revoke-device"
              disabled={revoking || !canRevokeDevices}
              title={!canRevokeDevices ? t("settings.network.revokeLocalOnly") : undefined}
              onClick={() => onRevokeDevice(device.id)}
            >
              <LogOut /> {t("settings.network.tsRevoke")}
            </Button>
          </div>
        ))
      )}
      {!canRevokeDevices && devices.length > 0 && (
        <p
          role="status"
          data-testid="tailscale-revoke-readonly-notice"
          className="px-4 pb-3 text-2xs text-muted-foreground"
        >
          {t("settings.network.revokeLocalOnly")}
        </p>
      )}
    </div>
  );

  if (!canManageTailscale) {
    return (
      <SettingsSection
        title={t("settings.network.tsTitle")}
        description={t("settings.network.tsRemoteDesc")}
      >
        <p
          className="px-4 py-3.5 text-[length:var(--t-ui)] text-muted-foreground"
          data-testid="tailscale-remote-readonly"
        >
          {t("settings.network.tsRemoteBody")}
        </p>
      </SettingsSection>
    );
  }

  if (tsError) {
    const disabled = tsError instanceof ApiRequestError && tsError.code === "feature_disabled";
    return (
      <SettingsSection
        title={t("settings.network.tsTitle")}
        description={t("settings.network.tsRemoteDesc")}
      >
        <p
          className="px-4 py-3.5 text-[length:var(--t-ui)] text-muted-foreground"
          data-testid="tailscale-disabled-notice"
        >
          {disabled ? t("settings.network.tsDisabledBody") : tsError.message}
        </p>
        {devices.length > 0 && pairedDevicesList}
      </SettingsSection>
    );
  }

  if (!tsStatus) return null;

  const badgeMeta = tailscaleStateStyle(tsStatus.state);
  const BadgeIcon = badgeMeta.icon;
  const nodeCommand = pairing && qaNodeCommand(pairing, tsStatus.baseUrl);
  const mobilePairUri =
    pairing && !nodeCommand
      ? (pairing.pairUri ?? buildAgentFlowPairUri(pairing, tsStatus.baseUrl, serverVersion))
      : null;

  return (
    <div data-testid="tailscale-mobile-section">
      <SettingsSection
        title={t("settings.network.tsTitle")}
        description={t("settings.network.tsDesc")}
      >
        <SettingRow
          label={t("settings.network.tsIngress")}
          help={
            tsStatus.enabled && tsStatus.baseUrl
              ? t("settings.network.tsServingAt", { url: tsStatus.baseUrl })
              : t("settings.network.tsOffHelp")
          }
        >
          <div className="flex flex-wrap items-center justify-end gap-2.5">
            <span
              className="badge"
              style={{ "--tone": badgeMeta.tone } as CSSProperties}
              data-testid="tailscale-state"
            >
              <BadgeIcon
                className={cn("size-3.5", badgeMeta.spin && "animate-spin")}
                aria-hidden="true"
              />
              {t(TAILSCALE_STATE_KEY[tsStatus.state])}
            </span>
            <Button
              size="sm"
              variant="outline"
              data-testid="tailscale-recheck"
              disabled={recheck.isPending}
              onClick={() => recheck.mutate()}
            >
              <RefreshCw className={recheck.isPending ? "animate-spin" : undefined} />
              {t("settings.network.tsRecheck")}
            </Button>
            <Switch
              aria-label={t("settings.network.tsToggleAria")}
              data-testid="tailscale-toggle"
              checked={tsStatus.enabled}
              disabled={toggleTailscale.isPending || tsStatus.state === "checking"}
              onCheckedChange={(enabled) => toggleTailscale.mutate(enabled)}
            />
          </div>
        </SettingRow>

        {vpnProbe && (
          <SettingRow
            label={t("settings.network.tsVpnStatus")}
            help={
              vpnProbe.connected
                ? t("settings.network.tsVpnConnected", {
                    tailnet: vpnProbe.tailnetName
                      ? t("settings.network.tsVpnTo", { name: vpnProbe.tailnetName })
                      : "",
                    online: vpnProbe.onlinePeerCount,
                    total: vpnProbe.peerCount,
                  })
                : vpnProbe.installed
                  ? t("settings.network.tsVpnState", {
                      state: vpnProbe.backendState || "disconnected",
                    })
                  : t("settings.network.tsVpnNotInstalled")
            }
          >
            <div
              className="flex flex-wrap items-center justify-end gap-2"
              data-testid="tailscale-vpn-probe"
            >
              {vpnProbe.tailscaleIpv4 && (
                <code className="chip t-3xs mono">{vpnProbe.tailscaleIpv4}</code>
              )}
              <span
                className="badge"
                style={
                  {
                    "--tone": vpnProbe.connected ? "var(--done)" : "var(--idle)",
                  } as CSSProperties
                }
              >
                {vpnProbe.connected ? (
                  <CheckCircle2 className="size-3.5" aria-hidden="true" />
                ) : (
                  <CircleMinus className="size-3.5" aria-hidden="true" />
                )}
                {vpnProbe.connected
                  ? vpnProbe.httpsServeEnabled
                    ? t("settings.network.tsServeHttps")
                    : t("settings.network.tsVpnConnectedBadge")
                  : t("settings.network.tsNotConnectedBadge")}
              </span>
            </div>
          </SettingRow>
        )}

        {tsStatus.lastError && (
          <div
            className="mx-4 my-2 rounded-md border border-destructive/30 bg-destructive/5 px-3 py-2 text-2xs text-destructive"
            role="alert"
            data-testid="tailscale-error"
          >
            {tsStatus.lastError.message} ({tsStatus.lastError.code})
          </div>
        )}

        {tsStatus.enabled && (
          <SettingRow
            label={t("settings.network.tsPairDevice")}
            stacked
            help={t(
              scope === "qa:node"
                ? "settings.qaNodes.commandHelp"
                : "settings.network.tsPairDeviceHelp",
            )}
          >
            <div className="space-y-3">
              {scope === "qa:node" && (
                <QaNodeProjects
                  projects={testable}
                  selected={chosen}
                  onToggle={(id) =>
                    setLeftOut((ids) =>
                      ids.includes(id) ? ids.filter((other) => other !== id) : [...ids, id],
                    )
                  }
                />
              )}
              <div className="flex flex-wrap items-center gap-2">
                <select
                  aria-label={t("settings.network.tsScopeAria")}
                  data-testid="tailscale-pair-scope"
                  value={scope}
                  onChange={(e) => setScope(e.target.value as MobileScope)}
                  className="in h-9 w-auto px-2.5 text-[length:var(--t-ui)]"
                >
                  <option value="mobile:standard">
                    {t(
                      TAILSCALE_SCOPE_KEY["mobile:standard"] ?? "settings.network.tsScopeStandard",
                    )}
                  </option>
                  <option value="mobile:readonly">
                    {t(
                      TAILSCALE_SCOPE_KEY["mobile:readonly"] ?? "settings.network.tsScopeReadonly",
                    )}
                  </option>
                  <option value="qa:node">{t("settings.qaNodes.title")}</option>
                </select>
                <Button
                  size="sm"
                  data-testid="tailscale-pair-button"
                  disabled={createPairing.isPending || (scope === "qa:node" && chosen.length === 0)}
                  onClick={() =>
                    createPairing.mutate(
                      scope === "qa:node" ? { scope, projectIds: chosen } : { scope },
                    )
                  }
                >
                  {scope === "qa:node" ? <Monitor /> : <QrCodeIcon />}
                  {t(
                    scope === "qa:node"
                      ? "settings.qaNodes.makeCommand"
                      : "settings.network.tsGenerateQr",
                  )}
                </Button>
              </div>

              {pairing && (
                <PairingCard
                  pairing={pairing}
                  deeplink={mobilePairUri}
                  command={nodeCommand}
                  projectNames={projects
                    .filter((p) => pairing.projectIds?.includes(p.id))
                    .map((p) => p.name)}
                  renewing={createPairing.isPending}
                  onRenew={() =>
                    createPairing.mutate({ scope: pairing.scope, projectIds: pairing.projectIds })
                  }
                  onHide={() => setPairing(null)}
                />
              )}
            </div>
          </SettingRow>
        )}

        {pairedDevicesList}
      </SettingsSection>
    </div>
  );
}

/**
 * Settings › Network access (§15.1): open CodeDen from a phone or tablet on the same network
 * or over your own VPN. Changing it is for this computer only; remote devices see it read-only.
 */
export function NetworkSettings() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const [confirmDeletePw, setConfirmDeletePw] = useState(false);
  const [deletePwError, setDeletePwError] = useState<string | null>(null);
  const { data: status, error } = useQuery({
    queryKey: NETWORK_KEY,
    queryFn: () => client.network.status(),
    refetchInterval: 15_000,
  });
  const draftOrigin = client.draftIdentity?.origin;
  const { data: authStatus } = useQuery({
    queryKey: ["auth", "status", draftOrigin ?? ""],
    queryFn: ({ signal }) => fetchRawAuthStatus(draftOrigin ?? "", signal),
    enabled: Boolean(status?.remote && draftOrigin),
    retry: false,
    staleTime: 30_000,
  });
  const invalidateDeviceQueries = () => {
    void queryClient.invalidateQueries({ queryKey: NETWORK_KEY });
    void queryClient.invalidateQueries({ queryKey: TAILSCALE_KEY });
    void queryClient.invalidateQueries({ queryKey: ["about", "tailscale"] });
    void queryClient.invalidateQueries({ queryKey: QA_NODES_KEY });
  };
  const qaNodes = useConnectedQaNodes(status);
  const apply = (next: NetworkStatus) => {
    queryClient.setQueryData(NETWORK_KEY, next);
    void queryClient.invalidateQueries({ queryKey: TAILSCALE_KEY });
    void queryClient.invalidateQueries({ queryKey: ["about", "tailscale"] });
  };
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => client.network.setEnabled(enabled),
    onSuccess: (next) => {
      apply(next);
      toast.success(next.enabled ? t("settings.network.onToast") : t("settings.network.offToast"));
    },
    onError: (e) => toast.error(t("settings.network.changeError"), { description: e.message }),
  });
  const deletePassword = useMutation({
    mutationFn: () => client.network.deletePassword(),
    onSuccess: () => {
      setDeletePwError(null);
      setConfirmDeletePw(false);
      toast.success(t("settings.network.pw.deletedToast"));
      void queryClient.invalidateQueries({ queryKey: NETWORK_KEY });
    },
    onError: (e) => {
      const unsupported = e instanceof ApiRequestError && (e.status === 404 || e.status === 405);
      const message = unsupported
        ? t("settings.network.pw.deleteUnsupported")
        : t("settings.network.pw.deleteFailed");
      const detail = unsupported ? undefined : e instanceof Error ? e.message : String(e);
      setDeletePwError(detail ? `${message} (${detail})` : message);
      toast.error(message, detail ? { description: detail } : undefined);
    },
  });
  const signOut = useMutation({
    mutationFn: async (id: string | null) => {
      const devices = status?.devices ?? [];
      if (id) {
        const isCurrent = devices.some((d) => d.id === id && d.current);
        const res = await (isCurrent
          ? client.network.signOutDevice(id, { isCurrent: true })
          : client.network.signOutDevice(id));
        if (!res.ok || res.id !== id) {
          throw new Error(t("settings.network.signOutError"));
        }
        if (!res.revoked) {
          invalidateDeviceQueries();
          throw new Error(t("settings.network.alreadySignedOut"));
        }
        return res;
      }
      const includesCurrent = devices.some((d) => d.current);
      const res = await (includesCurrent
        ? client.network.signOutAll({ includesCurrent: true })
        : client.network.signOutAll());
      if (!res.ok) {
        throw new Error(t("settings.network.signOutError"));
      }
      return res;
    },
    onSuccess: () => {
      invalidateDeviceQueries();
    },
    onError: (e) => toast.error(t("settings.network.signOutError"), { description: e.message }),
  });

  if (error) {
    return (
      <SettingsSection title={t("settings.network.title")}>
        <p className="p-4 text-[length:var(--t-ui)] text-muted-foreground">
          {t("settings.network.unavailable")}
        </p>
        {error instanceof ApiRequestError && error.status === 403 && (
          <MobileSecretRequestsRow ownerDevice={false} />
        )}
      </SettingsSection>
    );
  }
  if (!status) return null;
  const remote = status.remote;
  const isSshAttach =
    remote && (authStatus?.mode === "ssh-attach" || authStatus?.scope === "desktop:attach");
  const canManageTailscale = !viewOnly && (!remote || isSshAttach);
  const canRevokeDevices = !viewOnly && !remote;
  const addresses = status.addresses.filter((a) => a.kind !== "lan");
  const qaNodeSessions = new Set(qaNodes.map((node) => node.sessionId));
  const devices = status.devices.filter((d) => !qaNodeSessions.has(d.id));
  const mobileDevices = devices.filter((d) => classifyRemoteDevice(d) === "mobile");
  const sshAttachDevices = devices.filter((d) => classifyRemoteDevice(d) === "ssh-attach");
  const lanDevices = devices.filter((d) => classifyRemoteDevice(d) === "lan");
  const nonMobileDevices = [...sshAttachDevices, ...lanDevices];
  const hasAnyRevocableDevice = nonMobileDevices.length + qaNodes.length + mobileDevices.length > 0;

  return (
    <div data-testid="network-settings">
      <TailscaleMobileSection
        canManageTailscale={canManageTailscale}
        canRevokeDevices={canRevokeDevices}
        devices={mobileDevices}
        revoking={signOut.isPending}
        onRevokeDevice={(id) => signOut.mutate(id)}
      />
      <QaNodes nodes={qaNodes} />

      {!remote && !signOut.isPending && <PersonalStyleDevices status={status} />}
      {!remote && !signOut.isPending && <DeviceQuerySupport status={status} />}

      <SettingsSection title={t("settings.network.title")} description={t("settings.network.desc")}>
        <SettingRow label={t("settings.network.allow")} help={t("settings.network.allowOffHelp")}>
          <Switch
            aria-label={t("settings.network.allow")}
            data-testid="network-toggle"
            checked={false}
            disabled
            onCheckedChange={(enabled) => toggle.mutate(enabled)}
          />
        </SettingRow>
        <MobileSecretRequestsRow ownerDevice={canManageTailscale} />
        {!remote && (
          <SettingRow
            label={t("settings.network.password")}
            stacked
            help={t(
              status.passwordSet
                ? "settings.network.passwordSetHelp"
                : "settings.network.passwordUnsetHelp",
            )}
          >
            <NetworkPassword passwordSet={status.passwordSet} off />
            {status.passwordSet && (
              <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-line pt-3">
                <p className="min-w-0 flex-1 text-2xs text-muted-foreground">
                  {t("settings.network.pw.unprotected")}
                </p>
                <Button
                  type="button"
                  size="sm"
                  variant="destructive"
                  className="pointer-coarse:min-h-11"
                  data-testid="network-password-delete-btn"
                  disabled={deletePassword.isPending}
                  onClick={() => {
                    setDeletePwError(null);
                    setConfirmDeletePw(true);
                  }}
                >
                  <Trash2 /> {t("settings.network.pw.delete")}
                </Button>
              </div>
            )}
            <AlertDialog
              open={confirmDeletePw && status.passwordSet}
              onOpenChange={(open) => {
                if (deletePassword.isPending) return;
                setConfirmDeletePw(open);
                if (!open) setDeletePwError(null);
              }}
            >
              <AlertDialogContent data-testid="network-password-delete-dialog">
                <AlertDialogHeader>
                  <AlertDialogTitle>{t("settings.network.pw.deleteTitle")}</AlertDialogTitle>
                  <AlertDialogDescription>
                    {t("settings.network.pw.deleteDesc")}
                  </AlertDialogDescription>
                </AlertDialogHeader>
                {deletePwError && (
                  <p
                    role="alert"
                    className="text-sm text-destructive"
                    data-testid="network-password-delete-error"
                  >
                    {deletePwError}
                  </p>
                )}
                <AlertDialogFooter>
                  <AlertDialogCancel
                    className="pointer-coarse:min-h-11"
                    data-testid="network-password-delete-cancel"
                    disabled={deletePassword.isPending}
                  >
                    {t("settings.network.pw.deleteCancel")}
                  </AlertDialogCancel>
                  <AlertDialogAction
                    className="pointer-coarse:min-h-11"
                    data-testid="network-password-delete-confirm"
                    disabled={deletePassword.isPending}
                    onClick={(event) => {
                      event.preventDefault();
                      if (deletePassword.isPending) return;
                      setDeletePwError(null);
                      deletePassword.mutate();
                    }}
                  >
                    {deletePassword.isPending && <Loader2 className="animate-spin" />}
                    {t("settings.network.pw.deleteConfirm")}
                  </AlertDialogAction>
                </AlertDialogFooter>
              </AlertDialogContent>
            </AlertDialog>
          </SettingRow>
        )}
      </SettingsSection>

      <SettingsSection
        title={t("settings.network.addresses")}
        description={
          addresses.some((a) => a.kind === "vpn")
            ? t("settings.network.addressesOnDesc")
            : t("settings.network.addressesOffDesc")
        }
      >
        <div className="grid gap-3 p-4 sm:grid-cols-3">
          {addresses.map((a) => (
            <AddressCard key={a.url} address={a} />
          ))}
        </div>
        <p className="px-4 py-3 text-2xs leading-relaxed text-muted-foreground">
          {t("settings.network.vpnTip")}
        </p>
      </SettingsSection>

      <SettingsSection
        title={t("settings.network.signedInDevices")}
        description={t("settings.network.signedInDevicesDesc")}
      >
        {nonMobileDevices.length === 0 && (
          <p className="px-4 py-3.5 text-[length:var(--t-ui)] text-muted-foreground">
            {t(
              qaNodes.length > 0
                ? "settings.qaNodes.othersAbove"
                : mobileDevices.length > 0
                  ? "settings.network.mobileDevicesAbove"
                  : "settings.network.noDevices",
            )}
          </p>
        )}
        {hasAnyRevocableDevice && (
          <>
            {sshAttachDevices.map((d) => (
              <DeviceRow
                key={d.id}
                device={d}
                testId="ssh-attach-device"
                pending={signOut.isPending || !canRevokeDevices}
                onSignOut={() => signOut.mutate(d.id)}
              />
            ))}
            {lanDevices.map((d) => (
              <DeviceRow
                key={d.id}
                device={d}
                pending={signOut.isPending || !canRevokeDevices}
                onSignOut={() => signOut.mutate(d.id)}
              />
            ))}
            <div className="flex flex-wrap items-center justify-end gap-2 px-4 py-3">
              {!canRevokeDevices && (
                <span
                  role="status"
                  data-testid="network-revoke-readonly-notice"
                  className="mr-auto text-2xs text-muted-foreground"
                >
                  {t("settings.network.revokeLocalOnly")}
                </span>
              )}
              <Button
                size="sm"
                variant="destructive"
                onClick={() => signOut.mutate(null)}
                disabled={signOut.isPending || !canRevokeDevices}
                title={!canRevokeDevices ? t("settings.network.revokeLocalOnly") : undefined}
              >
                <LogOut /> {t("settings.network.signOutAll")}
              </Button>
            </div>
          </>
        )}
      </SettingsSection>
    </div>
  );
}
