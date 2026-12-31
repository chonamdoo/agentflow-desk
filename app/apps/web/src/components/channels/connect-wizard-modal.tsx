import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  Lock,
  ShieldCheck,
  Upload,
  X,
} from "lucide-react";
import { type ChangeEvent, useEffect, useId, useRef, useState } from "react";
import { useDialogBehavior } from "@/components/nara/nara-sheet";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useI18n } from "@/lib/i18n";
import {
  type ConnectorTransportMode,
  completeConnectorOAuth,
  type ExternalConnectorKind,
  fetchUnifiedConnectors,
  startConnectorOAuth,
  testUnifiedConnector,
  upsertUnifiedConnector,
} from "./channels-api";

export interface ConnectWizardModalProps {
  readonly open: boolean;
  readonly initialKind?: ExternalConnectorKind;
  readonly connectorId?: string | null;
  readonly initialLabel?: string | null;
  readonly initialAccountLabel?: string | null;
  readonly existingAllowlist?: {
    readonly allowlistedSenders?: readonly string[];
    readonly allowlistedChannels?: readonly string[];
    readonly ownerOnlyChat?: boolean;
  } | null;
  readonly gateBlocked?: boolean;
  readonly oauthConfiguredProviders?: readonly string[];
  readonly onClose: () => void;
  readonly onConnected: (connectedKind: ExternalConnectorKind) => Promise<void>;
}

export interface ParsedGoogleCredentials {
  readonly clientId: string;
  readonly clientSecret?: string;
}

export function parseGoogleOAuthCredentialsJson(rawJson: string): ParsedGoogleCredentials {
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawJson);
  } catch {
    throw new Error("올바른 JSON 형식의 credentials.json 파일이 아닙니다.");
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("credentials.json 형식이 올바르지 않습니다.");
  }
  const root = parsed as Record<string, unknown>;
  const section =
    root.installed && typeof root.installed === "object" && !Array.isArray(root.installed)
      ? (root.installed as Record<string, unknown>)
      : root.web && typeof root.web === "object" && !Array.isArray(root.web)
        ? (root.web as Record<string, unknown>)
        : root;

  const clientId = typeof section.client_id === "string" ? section.client_id.trim() : "";
  if (clientId.length < 4) {
    throw new Error("credentials.json에서 유효한 client_id를 찾을 수 없습니다.");
  }
  const clientSecret =
    typeof section.client_secret === "string" ? section.client_secret.trim() : "";
  return {
    clientId,
    ...(clientSecret.length > 0 ? { clientSecret } : {}),
  };
}

type OAuthKind = Extract<ExternalConnectorKind, "gmail" | "x" | "threads" | "linkedin">;

function isOAuthKind(kind: ExternalConnectorKind): kind is OAuthKind {
  return kind === "gmail" || kind === "x" || kind === "threads" || kind === "linkedin";
}

const OAUTH_CONNECT_LABELS: Readonly<Record<OAuthKind, string>> = {
  gmail: "Google로 연결",
  x: "X로 연결",
  threads: "Threads로 연결",
  linkedin: "LinkedIn으로 연결",
};

interface WizardPreset {
  readonly kind: ExternalConnectorKind;
  readonly title: string;
  readonly transportMode: ConnectorTransportMode;
  readonly transportBadge: string;
  readonly guide: string;
}

const WIZARD_PRESETS: readonly WizardPreset[] = [
  {
    kind: "gmail",
    title: "Gmail",
    transportMode: "oauth_polling",
    transportBadge: "읽기 · 검색 · 초안 · 승인 후 답장 발송",
    guide: "브라우저에서 Google 계정에 로그인하면 메일을 안전하게 연결합니다.",
  },
  {
    kind: "x",
    title: "X (Twitter)",
    transportMode: "oauth_rest",
    transportBadge: "브라우저 간편 연결 · 게시 전 승인",
    guide: "브라우저에서 X 계정에 로그인해 연결합니다. 모든 게시는 승인 후 실행합니다.",
  },
  {
    kind: "threads",
    title: "Threads",
    transportMode: "oauth_rest",
    transportBadge: "브라우저 간편 연결 · 게시 전 승인",
    guide: "브라우저에서 Threads 계정에 로그인해 연결합니다. 모든 게시는 승인 후 실행합니다.",
  },
  {
    kind: "linkedin",
    title: "LinkedIn",
    transportMode: "oauth_rest",
    transportBadge: "브라우저 간편 연결 · 게시 전 승인",
    guide: "브라우저에서 LinkedIn 계정에 로그인해 연결합니다. 모든 게시는 승인 후 실행합니다.",
  },
  {
    kind: "slack",
    title: "Slack",
    transportMode: "socket",
    transportBadge: "아웃바운드 소켓 · 포트 개방 불필요",
    guide:
      "Slack 앱 설정에서 Socket Mode를 켜고 App-Level Token(xapp-)과 Bot Token(xoxb-)을 입력하세요.",
  },
  {
    kind: "telegram",
    title: "Telegram",
    transportMode: "polling",
    transportBadge: "롱폴링 · 포트 개방 불필요",
    guide:
      "@BotFather에서 발급받은 Bot Token을 입력하면 아웃바운드 롱폴링으로 안전하게 연결됩니다.",
  },
  {
    kind: "discord",
    title: "Discord",
    transportMode: "socket",
    transportBadge: "Gateway WSS · 포트 개방 불필요",
    guide:
      "Discord Developer Portal에서 Bot Token을 발급받아 입력하세요. 공개 인바운드 URL이 필요 없습니다.",
  },
  {
    kind: "imap_smtp",
    title: "IMAP 읽기 전용",
    transportMode: "imap_smtp",
    transportBadge: "읽기·검색 전용 · SMTP 발송 미지원",
    guide: "Naver, Daum, iCloud, Fastmail 등의 앱 비밀번호와 IMAP 호스트를 입력하세요. SMTP 발송은 지원하지 않습니다.",
  },
];

export function ConnectWizardModal({
  open,
  initialKind = "slack",
  connectorId: existingConnectorId = null,
  initialLabel = null,
  initialAccountLabel = null,
  existingAllowlist = null,
  gateBlocked = false,
  oauthConfiguredProviders,
  onClose,
  onConnected,
}: ConnectWizardModalProps) {
  const { t } = useI18n();
  const dialogId = useId();
  const dialogRef = useDialogBehavior(dialogId, onClose);
  const [step, setStep] = useState<1 | 2 | 3>(1);
  const [kind, setKind] = useState<ExternalConnectorKind>(initialKind);
  const [label, setLabel] = useState(() => initialLabel ?? "");
  const [botToken, setBotToken] = useState("");
  const [appToken, setAppToken] = useState("");
  const [accessToken, setAccessToken] = useState("");
  const [accountLabel, setAccountLabel] = useState(() => initialAccountLabel ?? "");
  const [oauthMode, setOauthMode] = useState<"loopback" | "paste_code">("loopback");
  const [oauthClientId, setOauthClientId] = useState("");
  const [oauthClientSecret, setOauthClientSecret] = useState("");
  const [loadedCredentialsName, setLoadedCredentialsName] = useState<string | null>(null);
  const [oauthState, setOauthState] = useState("");
  const [oauthAuthUrl, setOauthAuthUrl] = useState("");
  const [oauthCode, setOauthCode] = useState("");
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [discoveredOAuthProviders, setDiscoveredOAuthProviders] = useState<readonly string[]>([]);
  const [imapHost, setImapHost] = useState("imap.gmail.com");
  const [appPassword, setAppPassword] = useState("");
  const [allowSend, setAllowSend] = useState(false);
  const [allowlistedSenders, setAllowlistedSenders] = useState(
    () => existingAllowlist?.allowlistedSenders?.join(", ") ?? "",
  );
  const [confirmedApprovalPolicy, setConfirmedApprovalPolicy] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [infoMessage, setInfoMessage] = useState<string | null>(null);
  const [testOutcome, setTestOutcome] = useState<{
    readonly ok: boolean;
    readonly accountLabel: string | null;
    readonly error: string | null;
  } | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const prevUpdatedAtRef = useRef<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setKind(initialKind);
    setStep(1);
    setShowAdvanced(false);
    setError(null);
    setInfoMessage(null);
    setTestOutcome(null);
    setOauthState("");
    setOauthAuthUrl("");
    setOauthCode("");
  }, [open, initialKind]);

  useEffect(() => {
    if (!open || oauthConfiguredProviders !== undefined) return;
    const controller = new AbortController();
    void fetchUnifiedConnectors(controller.signal)
      .then((res) => {
        if (Array.isArray(res.oauthConfiguredProviders)) {
          setDiscoveredOAuthProviders(res.oauthConfiguredProviders);
        }
      })
      .catch(() => {});
    return () => controller.abort();
  }, [open, oauthConfiguredProviders]);

  const connectorId =
    existingConnectorId && kind === initialKind ? existingConnectorId : `${kind}-primary`;
  const preserveExistingAllowlist = Boolean(existingAllowlist && kind === initialKind);
  const effectiveOAuthProviders = oauthConfiguredProviders ?? discoveredOAuthProviders;
  const oauthKind = isOAuthKind(kind);
  const isProviderPreconfigured = oauthKind && effectiveOAuthProviders.includes(kind);

  useEffect(() => {
    if (!open || !oauthKind || oauthMode !== "loopback" || !oauthState) return;
    let active = true;
    let timer: number | undefined;
    let controller: AbortController | undefined;

    const scheduleNext = () => {
      if (!active) return;
      timer = window.setTimeout(poll, 2000);
    };

    const poll = () => {
      if (!active) return;
      const currentController = new AbortController();
      controller = currentController;
      void fetchUnifiedConnectors(currentController.signal)
        .then(async (res) => {
          if (!active) return;
          const found = res.connectors.find((c) => c.id === connectorId);
          if (
            found?.hasCredentials &&
            (found.state === "connected" || found.state === "paused") &&
            found.updatedAt !== prevUpdatedAtRef.current
          ) {
            active = false;
            setOauthState("");
            setOauthAuthUrl("");
            setInfoMessage(`${found.label} 연결이 완료되었습니다.`);
            await onConnected(found.kind);
          }
        })
        .catch(() => {})
        .finally(() => {
          if (controller === currentController) {
            controller = undefined;
          }
          scheduleNext();
        });
    };

    scheduleNext();

    return () => {
      active = false;
      if (timer !== undefined) {
        window.clearTimeout(timer);
      }
      controller?.abort();
    };
  }, [open, oauthKind, oauthMode, oauthState, connectorId, onConnected]);

  if (!open) return null;

  const preset = WIZARD_PRESETS.find((p) => p.kind === kind) ?? WIZARD_PRESETS[0];
  if (!preset) return null;

  const handleSelectKind = (nextKind: ExternalConnectorKind) => {
    if (nextKind === kind) return;
    setKind(nextKind);
    const sameAsInitial = nextKind === initialKind;
    setLabel(sameAsInitial ? (initialLabel ?? "") : "");
    setAccountLabel(sameAsInitial ? (initialAccountLabel ?? "") : "");
    setAllowlistedSenders(
      sameAsInitial ? (existingAllowlist?.allowlistedSenders?.join(", ") ?? "") : "",
    );
    setBotToken("");
    setAppToken("");
    setAccessToken("");
    setAppPassword("");
    setAllowSend(false);
    setConfirmedApprovalPolicy(false);
    setStep(1);
    setShowAdvanced(false);
    setError(null);
    setInfoMessage(null);
    setTestOutcome(null);
    setOauthClientId("");
    setOauthClientSecret("");
    setOauthState("");
    setOauthAuthUrl("");
    setOauthCode("");
    setLoadedCredentialsName(null);
  };

  const handleCredentialsFileChange = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    setError(null);
    try {
      const text = await file.text();
      const parsed = parseGoogleOAuthCredentialsJson(text);
      setOauthClientId(parsed.clientId);
      setOauthClientSecret(parsed.clientSecret ?? "");
      setLoadedCredentialsName(file.name || "credentials.json");
      setInfoMessage(
        `${file.name || "credentials.json"} 불러옴 — 이제 브라우저로 인증하기를 눌러 주세요.`,
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "credentials.json을 읽을 수 없습니다.");
    }
  };

  const handleStartOAuth = async () => {
    if (!isOAuthKind(kind)) return;
    if (gateBlocked) {
      setError("안전 잠금 상태에서는 연결을 시작할 수 없습니다.");
      return;
    }
    setError(null);
    setInfoMessage(null);
    const trimmedClientId = oauthClientId.trim();
    if (!isProviderPreconfigured && trimmedClientId.length < 4) {
      setError("먼저 credentials.json을 불러오거나 고급 설정에서 Client ID를 입력해 주세요.");
      return;
    }
    setBusy(true);
    try {
      let current: Awaited<ReturnType<typeof fetchUnifiedConnectors>> | null = null;
      try {
        current = await fetchUnifiedConnectors();
      } catch {
        setError("연결 가능 상태를 확인하지 못했어요. 잠시 후 다시 시도해 주세요.");
        return;
      }
      if (
        !current ||
        !Array.isArray(current.connectors) ||
        !current.gate ||
        typeof current.gate.blocked !== "boolean"
      ) {
        setError("연결 가능 상태를 확인하지 못했어요. 잠시 후 다시 시도해 주세요.");
        return;
      }
      if (current.gate.blocked !== false) {
        setError(
          current.gate.code === "estop_active"
            ? "전체 봇 멈춤 상태에서는 연결을 시작할 수 없습니다."
            : current.gate.code === "host_boot_hold"
              ? "재개 대기 상태에서는 연결을 시작할 수 없습니다."
              : "안전 잠금 상태에서는 연결을 시작할 수 없습니다.",
        );
        return;
      }
      if (Array.isArray(current.oauthConfiguredProviders)) {
        setDiscoveredOAuthProviders(current.oauthConfiguredProviders);
        if (trimmedClientId.length < 4 && !current.oauthConfiguredProviders.includes(kind)) {
          setError(
            "이 서비스의 브라우저 연결 설정이 준비되지 않았어요. credentials.json을 불러오거나 Client ID를 입력해 주세요.",
          );
          return;
        }
      } else if (trimmedClientId.length < 4) {
        setError("브라우저 연결 설정 상태를 확인하지 못했어요. 잠시 후 다시 시도해 주세요.");
        return;
      }
      prevUpdatedAtRef.current =
        current.connectors.find((c) => c.id === connectorId)?.updatedAt ?? null;

      const res = await startConnectorOAuth(connectorId, {
        kind,
        label: label.trim() || `${preset.title} 연결`,
        ...(trimmedClientId.length >= 4 ? { clientId: trimmedClientId } : {}),
        ...(oauthClientSecret.trim() ? { clientSecret: oauthClientSecret.trim() } : {}),
        mode: oauthMode,
        includeSendScope: allowSend,
      });
      setOauthState(res.state);
      setOauthAuthUrl(res.authorizeUrl);
      if (typeof window !== "undefined" && typeof window.open === "function") {
        window.open(res.authorizeUrl, "_blank", "noopener,noreferrer");
      }
      setInfoMessage(
        res.mode === "loopback"
          ? "브라우저에서 로그인을 완료하면 자동으로 연결됩니다."
          : "브라우저에서 로그인한 뒤 표시된 코드나 주소를 붙여넣어 주세요.",
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "브라우저 인증 시작에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleCompleteOAuthCode = async () => {
    if (gateBlocked) {
      setError("안전 잠금 상태에서는 연결을 완료할 수 없습니다.");
      return;
    }
    if (!oauthState || !oauthCode.trim()) {
      setError("인증 코드 또는 리디렉션 주소를 붙여넣어 주세요.");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const trimmed = oauthCode.trim();
      const isUrl = trimmed.startsWith("http://") || trimmed.startsWith("https://");
      await completeConnectorOAuth(connectorId, {
        state: oauthState,
        ...(isUrl ? { redirectUrl: trimmed } : { code: trimmed }),
        accountLabel: accountLabel.trim() || undefined,
      });
      setOauthState("");
      setOauthAuthUrl("");
      setOauthCode("");
      setInfoMessage(`${label.trim() || preset.title} 연결이 완료되었습니다.`);
      await onConnected(kind);
    } catch (err) {
      setError(err instanceof Error ? err.message : "인증 완료 처리에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleSaveManualOAuthToken = async () => {
    if (gateBlocked) {
      setError("안전 잠금 상태에서는 연결을 저장할 수 없습니다.");
      return;
    }
    if (!accessToken.trim()) {
      setError("Access Token을 입력해 주세요.");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const senders = allowlistedSenders
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
      await upsertUnifiedConnector({
        id: connectorId,
        kind,
        label: label.trim() || `${preset.title} 연결`,
        transportMode: preset.transportMode,
        ...(accountLabel.trim() ? { accountLabel: accountLabel.trim() } : {}),
        allowlist: {
          allowlistedSenders: senders,
          allowlistedChannels: preserveExistingAllowlist
            ? [...(existingAllowlist?.allowlistedChannels ?? [])]
            : [],
          ownerOnlyChat: preserveExistingAllowlist
            ? (existingAllowlist?.ownerOnlyChat ?? true)
            : true,
        },
        secrets: { accessToken: accessToken.trim() },
      });
      const res = await testUnifiedConnector(connectorId);
      setTestOutcome(res);
      setAccessToken("");
      if (res.ok) {
        await onConnected(kind);
      } else {
        setError(res.error ?? "연결 확인에 실패했습니다.");
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "연결 확인에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleSaveAndTest = async () => {
    if (gateBlocked) {
      setError("안전 잠금 상태에서는 연결을 저장할 수 없습니다.");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const secrets: Record<string, unknown> = {};
      if (kind === "slack") {
        secrets.botToken = botToken.trim();
        secrets.appToken = appToken.trim();
      } else if (kind === "telegram" || kind === "discord") {
        secrets.botToken = botToken.trim();
      } else if (kind === "imap_smtp") {
        secrets.username = accountLabel.trim();
        secrets.password = appPassword;
        secrets.imapHost = imapHost.trim();
      } else {
        secrets.accessToken = accessToken.trim();
      }

      const senders = allowlistedSenders
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);

      await upsertUnifiedConnector({
        id: connectorId,
        kind,
        label: label.trim() || `${preset.title} 연결`,
        transportMode: preset.transportMode,
        ...(accountLabel.trim() ? { accountLabel: accountLabel.trim() } : {}),
        allowlist: {
          allowlistedSenders: senders,
          allowlistedChannels: preserveExistingAllowlist
            ? [...(existingAllowlist?.allowlistedChannels ?? [])]
            : [],
          ownerOnlyChat: preserveExistingAllowlist
            ? (existingAllowlist?.ownerOnlyChat ?? true)
            : true,
        },
        secrets,
      });
      const res = await testUnifiedConnector(connectorId);
      setTestOutcome(res);
      if (res.ok) {
        await onConnected(kind);
      } else {
        setError(res.error ?? "연결 확인에 실패했습니다.");
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "연결 확인에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const hasClientId = oauthClientId.trim().length >= 4;

  return (
    <div
      data-testid="connect-wizard-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-xs"
    >
      <div
        ref={dialogRef}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label="외부 채널 연결"
        className="flex max-h-[88dvh] w-full max-w-xl flex-col gap-4 overflow-y-auto rounded-[var(--r-xl)] bg-popover p-5 pb-[var(--s7u)] outline-none scroll-pb-[var(--s7u)] scroll-thin"
        style={{ boxShadow: "var(--lift-3)" }}
      >
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-foreground">
              {oauthKind ? "외부 채널 연결" : `외부 채널 연결 (${step}/3)`}
            </h2>
            <p className="mt-0.5 text-xs text-muted-foreground">
              인증 정보는 기기 내 암호화 금고에만 보관되며 안전하게 연결됩니다.
            </p>
          </div>
          <Button
            type="button"
            size="icon-xs"
            variant="ghost"
            aria-label={t("common.close")}
            onClick={onClose}
          >
            <X className="size-4" />
          </Button>
        </div>

        {gateBlocked ? (
          <div
            data-testid="wizard-gate-banner"
            className="rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--ember)_45%,transparent)] bg-[color-mix(in_oklch,var(--ember)_10%,transparent)] px-3 py-2 text-xs font-medium text-foreground"
          >
            전체 봇 멈춤 또는 재개 대기 상태에서는 연결이 일시 멈춤 상태로 저장됩니다.
          </div>
        ) : null}

        {error ? (
          <div
            data-testid="wizard-error-banner"
            className="rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-xs text-[var(--failed)]"
          >
            {error}
          </div>
        ) : null}

        {infoMessage ? (
          <div
            data-testid="wizard-info-banner"
            className="rounded-[var(--r-md)] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] px-3 py-2 text-xs text-foreground"
          >
            {infoMessage}
          </div>
        ) : null}

        {oauthKind ? (
          <div className="flex flex-col gap-3">
            <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-4">
              {WIZARD_PRESETS.map((item) => (
                <button
                  key={item.kind}
                  type="button"
                  data-testid={`wizard-kind-${item.kind}`}
                  onClick={() => handleSelectKind(item.kind)}
                  className={`rounded-[var(--r-md)] border px-2.5 py-2 text-left text-xs font-medium transition ${
                    kind === item.kind
                      ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] text-foreground"
                      : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] text-muted-foreground hover:text-foreground"
                  }`}
                >
                  {item.title}
                </button>
              ))}
            </div>

            <div className="flex flex-col gap-3 rounded-[var(--r-lg)] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] p-4">
              <div className="flex items-start justify-between gap-2">
                <div>
                  <p className="text-sm font-semibold text-foreground">{preset.title} 연결</p>
                  <p className="mt-0.5 text-xs text-muted-foreground">
                    {isProviderPreconfigured
                      ? "버튼 한 번으로 브라우저에서 로그인하면 바로 연결됩니다."
                      : kind === "gmail"
                        ? "Google Cloud에서 받은 credentials.json을 불러온 뒤 브라우저에서 로그인하세요."
                        : "credentials.json을 불러오거나 고급 설정에서 Client ID를 입력한 뒤 브라우저에서 로그인하세요."}
                  </p>
                </div>
                <span className="shrink-0 rounded-full border border-[var(--line,var(--border))] px-2 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                  {preset.transportBadge}
                </span>
              </div>

              <input
                ref={fileInputRef}
                type="file"
                accept=".json,application/json"
                data-testid="wizard-credentials-file-input"
                className="hidden"
                onChange={(e) => void handleCredentialsFileChange(e)}
              />

              {isProviderPreconfigured ? (
                <div className="flex flex-col gap-2">
                  <Button
                    type="button"
                    data-testid="wizard-oauth-connect-btn"
                    disabled={busy || gateBlocked}
                    onClick={() => void handleStartOAuth()}
                    className={
                      kind === "gmail"
                        ? "w-full border-0 bg-[var(--ember)] font-semibold text-[var(--ember-ink)] shadow-[var(--lift-1)] hover:opacity-92"
                        : "w-full border-0 bg-[var(--s3,var(--action))] text-foreground shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2),var(--lift-1)] hover:bg-[var(--action)] hover:text-[var(--action-ink)]"
                    }
                  >
                    {busy ? "브라우저 여는 중…" : OAUTH_CONNECT_LABELS[kind]}
                  </Button>
                  <p className="text-[length:var(--t-2xs)] leading-relaxed text-muted-foreground">
                    버튼을 누르면 시스템 브라우저가 열립니다. 비밀번호를 이 화면에 입력하지 않으며,
                    로그인 후 돌아오면 자동으로 연결됩니다.
                  </p>
                </div>
              ) : (
                <div className="flex flex-col gap-2">
                  <div className="flex flex-wrap items-center gap-2">
                    <Button
                      type="button"
                      variant="outline"
                      data-testid="wizard-load-credentials-btn"
                      disabled={busy}
                      onClick={() => fileInputRef.current?.click()}
                    >
                      <Upload className="mr-1.5 size-3.5" />
                      credentials.json 불러오기
                    </Button>
                    <Button
                      type="button"
                      data-testid="wizard-oauth-connect-btn"
                      disabled={busy || gateBlocked}
                      onClick={() => void handleStartOAuth()}
                      className={
                        kind === "gmail"
                          ? "flex-1 border-0 bg-[var(--ember)] font-semibold text-[var(--ember-ink)] shadow-[var(--lift-1)] hover:opacity-92"
                          : "flex-1 border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                      }
                    >
                      {busy
                        ? "브라우저 여는 중…"
                        : hasClientId
                          ? OAUTH_CONNECT_LABELS[kind]
                          : "브라우저로 인증하기"}
                    </Button>
                  </div>
                  <p className="text-[length:var(--t-2xs)] leading-relaxed text-muted-foreground">
                    버튼을 누르면 시스템 브라우저가 열립니다. 비밀번호를 이 화면에 입력하지 않으며,
                    로그인 후 돌아오면 자동으로 연결됩니다.
                  </p>
                  {loadedCredentialsName ? (
                    <div
                      data-testid="wizard-credentials-loaded-badge"
                      className="flex items-center gap-1.5 rounded-[var(--r-md)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] px-2.5 py-1.5 text-xs text-foreground"
                    >
                      <CheckCircle2 className="size-3.5 shrink-0" />
                      <span>{loadedCredentialsName} 불러옴</span>
                    </div>
                  ) : null}
                </div>
              )}

              {oauthAuthUrl ? (
                <div
                  data-testid="wizard-oauth-pending-banner"
                  className="flex flex-col gap-2 rounded-[var(--r-md)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-3 text-xs"
                >
                  <p className="font-medium text-foreground">
                    {oauthMode === "loopback"
                      ? "브라우저에서 로그인을 완료하면 자동으로 연결됩니다."
                      : "브라우저에서 로그인한 뒤 표시된 코드나 주소를 아래에 붙여넣어 주세요."}
                  </p>
                  <div className="flex flex-wrap items-center gap-2">
                    <a
                      href={oauthAuthUrl}
                      target="_blank"
                      rel="noopener noreferrer"
                      className="inline-flex items-center gap-1 rounded-[var(--r-md)] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-1 text-xs font-medium text-foreground hover:opacity-90"
                    >
                      <ExternalLink className="size-3" />
                      브라우저 다시 열기
                    </a>
                    <button
                      type="button"
                      onClick={() => {
                        void navigator.clipboard?.writeText(oauthAuthUrl).then(() => {
                          setInfoMessage("인증 주소를 클립보드에 복사했습니다.");
                        });
                      }}
                      className="inline-flex items-center gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] px-2.5 py-1 text-xs text-muted-foreground hover:text-foreground"
                    >
                      <Copy className="size-3" />
                      인증 주소 복사
                    </button>
                  </div>
                  {oauthMode === "paste_code" ? (
                    <div className="mt-1 flex flex-col gap-2">
                      <Input
                        type="password"
                        data-testid="wizard-oauth-code"
                        value={oauthCode}
                        onChange={(e) => setOauthCode(e.target.value)}
                        placeholder="리디렉션 주소 또는 인증 코드 붙여넣기"
                      />
                      <Button
                        type="button"
                        size="sm"
                        data-testid="wizard-oauth-complete-btn"
                        disabled={busy || gateBlocked || !oauthCode.trim()}
                        onClick={() => void handleCompleteOAuthCode()}
                        className="border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                      >
                        인증 완료
                      </Button>
                    </div>
                  ) : null}
                </div>
              ) : null}
            </div>

            <div
              data-testid="wizard-safety-authority"
              className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3 text-xs text-muted-foreground"
            >
              <p className="mb-1.5 flex items-center gap-1.5 text-[length:var(--t-2xs)] font-semibold text-foreground">
                <ShieldCheck className="size-3.5" />
                안전한 연결 원칙
              </p>
              <ul className="flex flex-col gap-1">
                <li>
                  • 외부에서 들어온 메시지는 안전하게 격리해서 읽으며, 봇의 장기 기억을 임의로
                  바꾸지 않습니다.
                </li>
                <li>• 메일 발송·게시글 작성은 항상 사용자 승인 후에만 실행합니다.</li>
              </ul>
            </div>

            <button
              type="button"
              data-testid="wizard-advanced-toggle"
              onClick={() => setShowAdvanced((v) => !v)}
              className="flex items-center gap-1 self-start text-xs font-medium text-muted-foreground hover:text-foreground"
            >
              {showAdvanced ? (
                <ChevronDown className="size-3.5" />
              ) : (
                <ChevronRight className="size-3.5" />
              )}
              고급 / 수동 설정
            </button>

            {showAdvanced ? (
              <div
                data-testid="wizard-advanced-panel"
                className="flex flex-col gap-2.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3.5"
              >
                <div className="flex gap-2">
                  <button
                    type="button"
                    data-testid="wizard-oauth-mode-auto"
                    onClick={() => setOauthMode("loopback")}
                    className={`flex-1 rounded-[var(--r-md)] border px-2.5 py-1.5 text-xs ${
                      oauthMode === "loopback"
                        ? "border-foreground bg-[var(--s2)] font-semibold text-foreground"
                        : "border-[var(--line)] text-muted-foreground"
                    }`}
                  >
                    로컬 브라우저 자동 연결
                  </button>
                  <button
                    type="button"
                    data-testid="wizard-oauth-mode-paste"
                    onClick={() => setOauthMode("paste_code")}
                    className={`flex-1 rounded-[var(--r-md)] border px-2.5 py-1.5 text-xs ${
                      oauthMode === "paste_code"
                        ? "border-foreground bg-[var(--s2)] font-semibold text-foreground"
                        : "border-[var(--line)] text-muted-foreground"
                    }`}
                  >
                    원격 환경 · 코드 붙여넣기
                  </button>
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">연결 이름 (선택)</Label>
                    <Input
                      data-testid="wizard-label-input"
                      value={label}
                      onChange={(e) => setLabel(e.target.value)}
                      placeholder={`${preset.title} 연결`}
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">계정 표시명 (선택)</Label>
                    <Input
                      data-testid="wizard-account-label"
                      value={accountLabel}
                      onChange={(e) => setAccountLabel(e.target.value)}
                      placeholder={kind === "gmail" ? "owner@gmail.com" : "@handle"}
                    />
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">Client ID 직접 입력</Label>
                    <Input
                      data-testid="wizard-oauth-client-id"
                      value={oauthClientId}
                      onChange={(e) => setOauthClientId(e.target.value)}
                      placeholder="OAuth Client ID"
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">Client Secret (선택)</Label>
                    <Input
                      type="password"
                      data-testid="wizard-oauth-client-secret"
                      value={oauthClientSecret}
                      onChange={(e) => setOauthClientSecret(e.target.value)}
                      placeholder="선택 입력"
                    />
                  </div>
                </div>

                <label className="flex cursor-pointer items-center gap-2 text-xs text-foreground">
                  <input
                    type="checkbox"
                    data-testid="wizard-allow-send-toggle"
                    checked={allowSend}
                    onChange={(e) => setAllowSend(e.target.checked)}
                  />
                  <span>승인 후 외부 전송 권한 포함 (기본: 읽기·초안 전용)</span>
                </label>

                <div className="flex flex-col gap-1">
                  <Label className="text-xs">허용 발신자 (쉼표 구분 · 선택)</Label>
                  <Input
                    data-testid="wizard-allowlist-input"
                    value={allowlistedSenders}
                    onChange={(e) => setAllowlistedSenders(e.target.value)}
                    placeholder="owner@example.com"
                  />
                </div>

                {oauthState && oauthMode === "loopback" ? (
                  <div className="flex flex-col gap-1.5 border-t border-[var(--line,var(--border))] pt-2.5">
                    <Label className="text-xs">원격 코드 / 리디렉션 주소 수동 붙여넣기</Label>
                    <div className="flex gap-2">
                      <Input
                        type="password"
                        data-testid="wizard-oauth-code"
                        value={oauthCode}
                        onChange={(e) => setOauthCode(e.target.value)}
                        placeholder="자동 연결이 안 될 때만 붙여넣기"
                      />
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        disabled={busy || gateBlocked || !oauthCode.trim()}
                        onClick={() => void handleCompleteOAuthCode()}
                      >
                        완료
                      </Button>
                    </div>
                  </div>
                ) : null}

                <div className="flex flex-col gap-1.5 border-t border-[var(--line,var(--border))] pt-2.5">
                  <Label className="text-xs">Access Token 수동 입력 (고급)</Label>
                  <div className="flex gap-2">
                    <Input
                      type="password"
                      data-testid="wizard-social-token"
                      value={accessToken}
                      onChange={(e) => setAccessToken(e.target.value)}
                      placeholder="OAuth Bearer Access Token"
                    />
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid="wizard-manual-token-save-btn"
                      disabled={busy || gateBlocked || !accessToken.trim()}
                      onClick={() => void handleSaveManualOAuthToken()}
                    >
                      직접 연결
                    </Button>
                  </div>
                </div>
              </div>
            ) : null}

            {testOutcome ? (
              <div
                data-testid="wizard-test-outcome"
                className={`flex items-center gap-2 rounded-[var(--r-md)] border p-3 text-xs ${
                  testOutcome.ok
                    ? "border-[color-mix(in_oklch,var(--done)_40%,transparent)] bg-[color-mix(in_oklch,var(--done)_10%,transparent)] text-foreground"
                    : "border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] text-[var(--failed)]"
                }`}
              >
                <CheckCircle2 className="size-4 shrink-0" />
                <span>
                  {testOutcome.ok
                    ? `연결됨 (${testOutcome.accountLabel ?? preset.title})`
                    : `연결 실패: ${testOutcome.error ?? "확인 필요"}`}
                </span>
              </div>
            ) : null}
          </div>
        ) : (
          <>
            {step === 1 ? (
              <div className="flex flex-col gap-3">
                <div className="grid grid-cols-2 gap-1.5 sm:grid-cols-4">
                  {WIZARD_PRESETS.map((item) => (
                    <button
                      key={item.kind}
                      type="button"
                      data-testid={`wizard-kind-${item.kind}`}
                      onClick={() => handleSelectKind(item.kind)}
                      className={`rounded-[var(--r-md)] border px-2.5 py-2 text-left text-xs font-medium transition ${
                        kind === item.kind
                          ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] text-foreground"
                          : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] text-muted-foreground hover:text-foreground"
                      }`}
                    >
                      {item.title}
                    </button>
                  ))}
                </div>

                <div className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3 text-xs text-muted-foreground">
                  <div className="mb-1 flex items-center justify-between gap-2">
                    <span className="font-semibold text-foreground">{preset.title}</span>
                    <span className="rounded-full border border-[var(--line,var(--border))] px-2 py-0.5 font-mono text-[length:var(--t-2xs)]">
                      {preset.transportBadge}
                    </span>
                  </div>
                  <p>{preset.guide}</p>
                </div>

                <div className="grid grid-cols-1 gap-2.5">
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">표시 이름 (비우면 자동 입력)</Label>
                    <Input
                      data-testid="wizard-label-input"
                      value={label}
                      onChange={(e) => setLabel(e.target.value)}
                      placeholder={`${preset.title} 연결`}
                    />
                  </div>

                  {kind === "slack" ? (
                    <>
                      <div className="flex flex-col gap-1">
                        <Label className="text-xs">App-Level Token (xapp-)</Label>
                        <Input
                          type="password"
                          data-testid="wizard-slack-app-token"
                          value={appToken}
                          onChange={(e) => setAppToken(e.target.value)}
                          placeholder="xapp-1-..."
                        />
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label className="text-xs">Bot User OAuth Token (xoxb-)</Label>
                        <Input
                          type="password"
                          data-testid="wizard-slack-bot-token"
                          value={botToken}
                          onChange={(e) => setBotToken(e.target.value)}
                          placeholder="xoxb-..."
                        />
                      </div>
                    </>
                  ) : null}

                  {kind === "telegram" || kind === "discord" ? (
                    <div className="flex flex-col gap-1">
                      <Label className="text-xs">Bot Token</Label>
                      <Input
                        type="password"
                        data-testid="wizard-bot-token"
                        value={botToken}
                        onChange={(e) => setBotToken(e.target.value)}
                        placeholder={
                          kind === "telegram" ? "123456789:AABB..." : "Discord Bot Token"
                        }
                      />
                    </div>
                  ) : null}

                  {kind === "imap_smtp" ? (
                    <div className="grid grid-cols-2 gap-2">
                      <div className="col-span-2 flex flex-col gap-1">
                        <Label className="text-xs">이메일 주소</Label>
                        <Input
                          data-testid="wizard-account-label"
                          value={accountLabel}
                          onChange={(e) => setAccountLabel(e.target.value)}
                          placeholder="user@naver.com"
                        />
                      </div>
                      <div className="col-span-2 flex flex-col gap-1">
                        <Label className="text-xs">IMAP 호스트</Label>
                        <Input value={imapHost} onChange={(e) => setImapHost(e.target.value)} />
                      </div>
                      <p className="col-span-2 text-2xs text-fg3">
                        읽기·검색 전용입니다. SMTP 발송은 지원하지 않습니다.
                      </p>
                      <div className="col-span-2 flex flex-col gap-1">
                        <Label className="text-xs">앱 비밀번호</Label>
                        <Input
                          type="password"
                          data-testid="wizard-imap-password"
                          value={appPassword}
                          onChange={(e) => setAppPassword(e.target.value)}
                          placeholder="앱 전용 비밀번호"
                        />
                      </div>
                    </div>
                  ) : null}
                </div>
              </div>
            ) : null}

            {step === 2 ? (
              <div className="flex flex-col gap-3">
                <div
                  data-testid="wizard-safety-authority"
                  className="authority rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--fg,var(--foreground))_20%,transparent)] bg-[var(--s2,var(--secondary))] p-3.5 text-xs"
                >
                  <p className="mb-2 flex items-center gap-1.5 text-[length:var(--t-2xs)] font-bold tracking-[0.08em] uppercase">
                    <ShieldCheck className="size-3.5" />
                    안전 기본값 확인
                  </p>
                  <ul className="flex flex-col gap-1.5 text-muted-foreground">
                    <li>
                      • 외부에서 들어온 메시지와 이메일은 안전하게 격리해서 읽으며, 봇의 장기 기억을
                      임의로 바꾸지 않습니다.
                    </li>
                    <li>
                      {kind === "imap_smtp"
                        ? "• IMAP 계정은 읽기·검색 전용이며 SMTP 발송을 지원하지 않습니다."
                        : "• 모든 외부 이메일 발송·소셜 게시·채널 전송은 항상 사용자 승인 후에만 실행합니다."}
                    </li>
                  </ul>
                </div>

                {kind !== "imap_smtp" ? (
                  <label className="flex cursor-pointer items-center gap-2 text-xs text-foreground">
                    <input
                      type="checkbox"
                      data-testid="wizard-allow-send-toggle"
                      checked={allowSend}
                      onChange={(e) => setAllowSend(e.target.checked)}
                    />
                    <span>승인 후 외부 전송 허용 (기본값: 읽기·초안 전용)</span>
                  </label>
                ) : null}

                <div className="flex flex-col gap-1">
                  <Label className="text-xs">
                    허용 발신자 ID (쉼표 구분, 소유자 페어링에 추가 제한)
                  </Label>
                  <Input
                    data-testid="wizard-allowlist-input"
                    value={allowlistedSenders}
                    onChange={(e) => setAllowlistedSenders(e.target.value)}
                    placeholder="U_OWNER_1, 777"
                  />
                </div>

                <label className="flex cursor-pointer items-center gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-xs font-medium text-foreground">
                  <input
                    type="checkbox"
                    data-testid="wizard-confirm-policy-checkbox"
                    checked={confirmedApprovalPolicy}
                    onChange={(e) => setConfirmedApprovalPolicy(e.target.checked)}
                  />
                  <span>
                    {kind === "imap_smtp"
                      ? "읽기·검색 전용이며 SMTP 발송을 지원하지 않음을 확인합니다."
                      : "외부 발송·게시는 항상 승인/거절 확인을 거침을 확인합니다."}
                  </span>
                </label>
              </div>
            ) : null}

            {step === 3 ? (
              <div className="flex flex-col gap-3">
                <div className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3.5 text-xs">
                  <p className="font-semibold text-foreground">암호화 금고 저장 및 연결 확인</p>
                  <p className="mt-1 text-muted-foreground">
                    인증 정보는 기기 내 암호화 금고에만 저장되며 외부 메시지를 발송하지 않는 읽기
                    전용 테스트를 실행합니다.
                  </p>
                </div>
                {testOutcome ? (
                  <div
                    data-testid="wizard-test-outcome"
                    className={`flex items-center gap-2 rounded-[var(--r-md)] border p-3 text-xs ${
                      testOutcome.ok
                        ? "border-[color-mix(in_oklch,var(--done)_40%,transparent)] bg-[color-mix(in_oklch,var(--done)_10%,transparent)] text-foreground"
                        : "border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] text-[var(--failed)]"
                    }`}
                  >
                    <CheckCircle2 className="size-4 shrink-0" />
                    <span>
                      {testOutcome.ok
                        ? `연결됨 (${testOutcome.accountLabel ?? preset.title})`
                        : `연결 실패: ${testOutcome.error ?? "확인 필요"}`}
                    </span>
                  </div>
                ) : null}
              </div>
            ) : null}
          </>
        )}

        <div className="flex items-center justify-between pt-3">
          <div className="flex items-center gap-1.5 text-[length:var(--t-2xs)] text-muted-foreground">
            <Lock className="size-3.5" />
            <span>암호화 금고 보호</span>
          </div>
          {oauthKind ? (
            <Button type="button" size="sm" variant="ghost" onClick={onClose}>
              닫기
            </Button>
          ) : (
            <div className="flex items-center gap-2">
              {step > 1 ? (
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  onClick={() => setStep((s) => (s === 3 ? 2 : 1))}
                >
                  이전
                </Button>
              ) : null}
              {step < 3 ? (
                <Button
                  type="button"
                  size="sm"
                  data-testid="wizard-next-btn"
                  disabled={step === 2 && !confirmedApprovalPolicy}
                  onClick={() => setStep((s) => (s === 1 ? 2 : 3))}
                  className="border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                >
                  다음
                </Button>
              ) : (
                <Button
                  type="button"
                  size="sm"
                  data-testid="wizard-save-test-btn"
                  disabled={busy || gateBlocked}
                  onClick={() => void handleSaveAndTest()}
                  className="border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                >
                  {busy ? "확인 중…" : "연결 확인 및 저장"}
                </Button>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
