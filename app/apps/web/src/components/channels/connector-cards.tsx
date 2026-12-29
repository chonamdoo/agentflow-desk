import { CheckCircle2, Copy, Plug, Send, ShieldCheck, ShieldOff } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { serverOrigin } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import {
  type ConnectorTestResponse,
  MESSENGER_PROVIDER_LABELS,
  type MessengerAdapterStatus,
  type MessengerProvider,
} from "./channels-api";

import { DisconnectButton } from "./disconnect-button";

export interface ConnectorCardsProps {
  readonly disconnectLocked: boolean;
  readonly gateBlocked?: boolean;
  readonly connectors: readonly MessengerAdapterStatus[];
  readonly initialEditingProvider?: MessengerProvider | null;
  readonly onConfigure: (
    provider: MessengerProvider,
    config: Record<string, unknown>,
    connectorId: string | null,
  ) => Promise<void>;
  readonly onDisconnect: (provider: MessengerProvider, connectorId: string | null) => Promise<void>;
  readonly onTestDelivery: (
    provider: MessengerProvider,
    input: { channelId: string; text?: string; dryRun: boolean },
  ) => Promise<ConnectorTestResponse>;
}

interface ProviderDraft {
  botToken: string;
  webhookSecretToken: string;
  signingSecret: string;
  appToken: string;
  publicKeyHex: string;
  accessToken: string;
  phoneNumberId: string;
  appSecret: string;
  verifyToken: string;
  mode: "webhook" | "polling" | "socket";
}

function defaultModeForProvider(provider: MessengerProvider): "webhook" | "polling" | "socket" {
  if (provider === "slack" || provider === "discord") return "socket";
  if (provider === "telegram") return "polling";
  return "webhook";
}

function emptyDraft(provider: MessengerProvider = "telegram"): ProviderDraft {
  return {
    botToken: "",
    webhookSecretToken: "",
    signingSecret: "",
    appToken: "",
    publicKeyHex: "",
    accessToken: "",
    phoneNumberId: "",
    appSecret: "",
    verifyToken: "",
    mode: defaultModeForProvider(provider),
  };
}

function transportBadgeLabel(
  provider: MessengerProvider,
  mode: "webhook" | "polling" | "socket",
): string {
  if (provider === "whatsapp") return "클라우드 웹훅 전용";
  if (mode === "socket") return "아웃바운드 소켓 · 포트 개방 불필요";
  if (mode === "polling") return "롱폴링 · 포트 개방 불필요";
  return "웹훅 수신";
}

function buildConfigPayload(
  provider: MessengerProvider,
  draft: ProviderDraft,
): Record<string, unknown> {
  if (provider === "telegram") {
    return {
      botToken: draft.botToken.trim(),
      mode: draft.mode === "polling" ? "polling" : "webhook",
      ...(draft.webhookSecretToken.trim()
        ? { webhookSecretToken: draft.webhookSecretToken.trim() }
        : {}),
    };
  }
  if (provider === "slack") {
    return {
      botToken: draft.botToken.trim(),
      mode: draft.mode === "socket" ? "socket" : "webhook",
      ...(draft.signingSecret.trim() ? { signingSecret: draft.signingSecret.trim() } : {}),
      ...(draft.appToken.trim() ? { appToken: draft.appToken.trim() } : {}),
    };
  }
  if (provider === "discord") {
    return {
      botToken: draft.botToken.trim(),
      mode: draft.mode === "socket" ? "socket" : "webhook",
      ...(draft.publicKeyHex.trim() ? { publicKeyHex: draft.publicKeyHex.trim() } : {}),
    };
  }
  return {
    accessToken: draft.accessToken.trim(),
    phoneNumberId: draft.phoneNumberId.trim(),
    appSecret: draft.appSecret.trim(),
    ...(draft.verifyToken.trim() ? { verifyToken: draft.verifyToken.trim() } : {}),
  };
}

export function ConnectorCards({
  disconnectLocked,
  gateBlocked = false,
  connectors,
  initialEditingProvider = null,
  onConfigure,
  onDisconnect,
  onTestDelivery,
}: ConnectorCardsProps) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const actionsLocked = disconnectLocked || gateBlocked;
  const [editingProvider, setEditingProvider] = useState<MessengerProvider | null>(
    initialEditingProvider,
  );
  const [draft, setDraft] = useState<ProviderDraft>(() =>
    emptyDraft(initialEditingProvider ?? "telegram"),
  );
  const [testingProvider, setTestingProvider] = useState<MessengerProvider | null>(null);
  const [testChannelId, setTestChannelId] = useState("");
  const [testResult, setTestResult] = useState<{
    readonly provider: MessengerProvider;
    readonly formattedJson: string;
  } | null>(null);
  const [busyProvider, setBusyProvider] = useState<MessengerProvider | null>(null);
  const [copiedProvider, setCopiedProvider] = useState<MessengerProvider | null>(null);
  const [cardError, setCardError] = useState<string | null>(null);

  const openEditor = (provider: MessengerProvider) => {
    setCardError(null);
    setEditingProvider(provider);
    setDraft(emptyDraft(provider));
  };

  const handleSave = async (provider: MessengerProvider, connectorId: string | null) => {
    if (actionsLocked) return;
    if (provider === "whatsapp") {
      if (!draft.accessToken.trim() || !draft.phoneNumberId.trim() || !draft.appSecret.trim()) {
        setCardError(
          isKo
            ? "Access Token, Phone Number ID, App Secret를 모두 입력하세요"
            : "Access Token, Phone Number ID, and App Secret are required",
        );
        return;
      }
    } else if (!draft.botToken.trim()) {
      setCardError(isKo ? "Bot Token을 입력하세요" : "Bot Token is required");
      return;
    }
    setCardError(null);
    setBusyProvider(provider);
    try {
      await onConfigure(provider, buildConfigPayload(provider, draft), connectorId);
      setDraft(emptyDraft());
      setEditingProvider(null);
    } catch (error) {
      setCardError(error instanceof Error ? error.message : "Failed to save connector");
    } finally {
      setBusyProvider(null);
    }
  };

  const handleDisconnect = async (provider: MessengerProvider, connectorId: string) => {
    if (actionsLocked) return;
    setCardError(null);
    setBusyProvider(provider);
    try {
      await onDisconnect(provider, connectorId);
      if (editingProvider === provider) setEditingProvider(null);
      if (testingProvider === provider) setTestingProvider(null);
    } catch (error) {
      setCardError(error instanceof Error ? error.message : "Failed to disconnect connector");
    } finally {
      setBusyProvider(null);
    }
  };

  const handleTest = async (provider: MessengerProvider) => {
    if (actionsLocked) return;
    const channelId = testChannelId.trim();
    if (!channelId) {
      setCardError("Enter a target channel ID to run a delivery check");
      return;
    }
    setCardError(null);
    setBusyProvider(provider);
    try {
      const result = await onTestDelivery(provider, { channelId, dryRun: true });
      setTestResult({ provider: result.provider, formattedJson: JSON.stringify(result, null, 2) });
    } catch (error) {
      setCardError(error instanceof Error ? error.message : "Connector test failed");
    } finally {
      setBusyProvider(null);
    }
  };

  const copyWebhookUrl = async (provider: MessengerProvider, path: string) => {
    const url = `${serverOrigin}${path}`;
    try {
      await navigator.clipboard?.writeText(url);
      setCopiedProvider(provider);
    } catch {
      setCopiedProvider(null);
    }
  };

  return (
    <section className="flex flex-col gap-3" data-testid="channels-connectors-section">
      {cardError ? (
        <div
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3.5 py-2.5 text-xs font-medium text-[var(--failed)]"
          data-testid="connector-error-banner"
        >
          {cardError}
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-3.5 lg:grid-cols-2">
        {connectors.map((connector) => {
          const isEditing = editingProvider === connector.provider;
          const isTesting = testingProvider === connector.provider;
          const isBusy = busyProvider === connector.provider;
          const webhookUrl = `${serverOrigin}${connector.webhookPath}`;
          return (
            <div
              key={connector.provider}
              data-testid={`connector-card-${connector.provider}`}
              className="card flex flex-col gap-3 p-4"
            >
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="flex min-w-0 flex-col gap-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <h2 className="t-ui font-semibold text-fg">
                      {MESSENGER_PROVIDER_LABELS[connector.provider]}
                    </h2>
                    <Badge
                      data-testid={`connector-status-${connector.provider}`}
                      tone={connector.configured ? (connector.enabled ? "done" : "needs") : "idle"}
                      icon={connector.configured && connector.enabled ? "check" : "idle"}
                    >
                      {isKo
                        ? connector.configured
                          ? connector.enabled
                            ? `연결됨 (${connector.mode})`
                            : "일시 멈춤"
                          : "미연결"
                        : connector.configured
                          ? connector.enabled
                            ? `Connected (${connector.mode})`
                            : "Paused"
                          : "Not configured"}
                    </Badge>
                    <span className="rounded-full border border-line px-2 py-0.5 font-mono text-[length:var(--t-2xs)] text-fg3">
                      {transportBadgeLabel(connector.provider, connector.mode)}
                    </span>
                  </div>
                  <p className="font-mono text-2xs text-fg4">{connector.signatureAlgorithm}</p>
                </div>

                <div className="flex items-center gap-1.5">
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid={`connector-configure-btn-${connector.provider}`}
                    onClick={() =>
                      isEditing ? setEditingProvider(null) : openEditor(connector.provider)
                    }
                    disabled={isBusy || actionsLocked}
                  >
                    <Plug className="mr-1 size-3.5" />
                    {isEditing
                      ? t("common.close")
                      : isKo
                        ? connector.configured
                          ? "다시 설정"
                          : "연결 설정"
                        : connector.configured
                          ? "Reconfigure"
                          : "Configure"}
                  </Button>
                  {connector.configured ? (
                    <DisconnectButton
                      external={false}
                      connector={connector}
                      title={MESSENGER_PROVIDER_LABELS[connector.provider]}
                      Icon={Plug}
                      disabled={actionsLocked || busyProvider !== null}
                      onManage={() => openEditor(connector.provider)}
                      onDisconnect={(id) => handleDisconnect(connector.provider, id)}
                    />
                  ) : null}
                </div>
              </div>

              <div className="well grid grid-cols-2 gap-2 p-3 text-xs">
                <div className="flex items-center gap-1.5 text-fg2">
                  {connector.signatureVerified ? (
                    <ShieldCheck className="size-3.5 text-[var(--done)]" />
                  ) : (
                    <ShieldOff className="size-3.5 text-[var(--refusal)]" />
                  )}
                  <span data-testid={`connector-sig-status-${connector.provider}`}>
                    {isKo
                      ? connector.signatureVerified
                        ? "서명 확인됨"
                        : "서명된 이벤트 대기 중"
                      : connector.signatureVerified
                        ? "Signature verified"
                        : "Awaiting signed webhook"}
                  </span>
                </div>
                <div className="truncate text-right font-mono text-2xs text-fg4">
                  {isKo
                    ? connector.credentialFingerprint
                      ? `키 ${connector.credentialFingerprint}`
                      : "등록된 인증 정보 없음"
                    : connector.credentialFingerprint
                      ? `Key ${connector.credentialFingerprint}`
                      : "No credentials bound"}
                </div>
                <div className="col-span-2 flex items-center justify-between gap-2 border-t border-line pt-2">
                  <code
                    className="truncate font-mono text-2xs text-fg3"
                    data-testid={`connector-webhook-url-${connector.provider}`}
                  >
                    {webhookUrl}
                  </code>
                  <Button
                    type="button"
                    size="xs"
                    variant="ghost"
                    aria-label={`${MESSENGER_PROVIDER_LABELS[connector.provider]} ${isKo ? "웹훅 주소 복사" : "Copy webhook URL"}`}
                    onClick={() => void copyWebhookUrl(connector.provider, connector.webhookPath)}
                  >
                    {copiedProvider === connector.provider ? (
                      <CheckCircle2 className="size-3 text-[var(--done)]" />
                    ) : (
                      <Copy className="size-3" />
                    )}
                  </Button>
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2 font-mono text-3xs text-fg4">
                <span>
                  {isKo
                    ? `최근 수신: ${connector.lastInboundAt ?? "없음"}`
                    : `Last inbound: ${connector.lastInboundAt ?? "never"}`}
                </span>
                <span>
                  {isKo
                    ? `최근 발신: ${connector.lastOutboundAt ?? "없음"}`
                    : `Last outbound: ${connector.lastOutboundAt ?? "never"}`}
                </span>
              </div>

              {connector.lastError ? (
                <div
                  className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-2xs text-[var(--failed)]"
                  data-testid={`connector-last-error-${connector.provider}`}
                >
                  Last error: {connector.lastError}
                </div>
              ) : null}

              {connector.configured ? (
                <div className="flex items-center gap-2">
                  <Button
                    type="button"
                    size="xs"
                    variant="secondary"
                    data-testid={`connector-test-toggle-${connector.provider}`}
                    disabled={actionsLocked}
                    onClick={() => {
                      setTestingProvider(isTesting ? null : connector.provider);
                      setTestResult(null);
                    }}
                  >
                    <Send className="mr-1 size-3" />
                    {isTesting ? "Hide Test" : "Test Outbound Card"}
                  </Button>
                </div>
              ) : null}

              {isTesting ? (
                <div
                  className="well flex flex-col gap-2 p-3"
                  data-testid={`connector-test-panel-${connector.provider}`}
                >
                  <Label htmlFor={`test-channel-${connector.provider}`} className="text-xs">
                    Target Channel / Chat ID
                  </Label>
                  <div className="flex gap-2">
                    <Input
                      id={`test-channel-${connector.provider}`}
                      data-testid={`connector-test-channel-${connector.provider}`}
                      value={testChannelId}
                      onChange={(event) => setTestChannelId(event.target.value)}
                      placeholder="chat-123 / C01234 / 15551234567"
                    />
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`connector-dryrun-btn-${connector.provider}`}
                      onClick={() => void handleTest(connector.provider)}
                      disabled={isBusy || actionsLocked}
                    >
                      Dry-Run
                    </Button>
                  </div>
                  <p
                    className="text-2xs text-fg3"
                    data-testid={`connector-sendtest-note-${connector.provider}`}
                  >
                    {isKo
                      ? "실제 테스트 발송은 소유자 승인이 필요해 여기서 보낼 수 없어요. 형식만 미리 확인하고(Dry-Run), 실제 카드는 티켓 탭에서 보내 주세요."
                      : "Live test sends require owner approval and are blocked here. Use Dry-Run to preview the payload, or deliver an approved card from the Tickets tab."}
                  </p>
                  {testResult && testResult.provider === connector.provider ? (
                    <pre
                      className="term max-h-40 overflow-auto p-2.5 text-2xs"
                      data-testid={`connector-test-output-${connector.provider}`}
                    >
                      {testResult.formattedJson}
                    </pre>
                  ) : null}
                </div>
              ) : null}

              {isEditing ? (
                <div
                  className="well flex flex-col gap-2.5 p-3"
                  data-testid={`connector-form-${connector.provider}`}
                >
                  {connector.provider === "telegram" ? (
                    <>
                      <div className="flex gap-1.5">
                        <button
                          type="button"
                          onClick={() => setDraft({ ...draft, mode: "polling" })}
                          className={`rounded-md border px-2 py-1 text-2xs ${draft.mode === "polling" ? "border-fg bg-[var(--s2)] font-semibold text-fg" : "border-line text-fg3"}`}
                        >
                          롱폴링 (기본)
                        </button>
                        <button
                          type="button"
                          onClick={() => setDraft({ ...draft, mode: "webhook" })}
                          className={`rounded-md border px-2 py-1 text-2xs ${draft.mode === "webhook" ? "border-fg bg-[var(--s2)] font-semibold text-fg" : "border-line text-fg3"}`}
                        >
                          Webhook
                        </button>
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="tg-bot-token" className="text-xs">
                          Bot Token
                        </Label>
                        <Input
                          id="tg-bot-token"
                          type="password"
                          data-testid="telegram-bot-token-input"
                          value={draft.botToken}
                          onChange={(e) => setDraft({ ...draft, botToken: e.target.value })}
                          placeholder="123456789:AABBccDD..."
                        />
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="tg-webhook-secret" className="text-xs">
                          Webhook Secret Token (웹훅 모드 시 필수)
                        </Label>
                        <Input
                          id="tg-webhook-secret"
                          type="password"
                          data-testid="telegram-webhook-secret-input"
                          value={draft.webhookSecretToken}
                          onChange={(e) =>
                            setDraft({ ...draft, webhookSecretToken: e.target.value })
                          }
                          placeholder="whsec_telegram_secret_token"
                        />
                      </div>
                    </>
                  ) : null}

                  {connector.provider === "slack" ? (
                    <>
                      <div className="flex gap-1.5">
                        <button
                          type="button"
                          onClick={() => setDraft({ ...draft, mode: "socket" })}
                          className={`rounded-md border px-2 py-1 text-2xs ${draft.mode === "socket" ? "border-fg bg-[var(--s2)] font-semibold text-fg" : "border-line text-fg3"}`}
                        >
                          Socket Mode (기본)
                        </button>
                        <button
                          type="button"
                          onClick={() => setDraft({ ...draft, mode: "webhook" })}
                          className={`rounded-md border px-2 py-1 text-2xs ${draft.mode === "webhook" ? "border-fg bg-[var(--s2)] font-semibold text-fg" : "border-line text-fg3"}`}
                        >
                          Webhook
                        </button>
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="slack-app-token" className="text-xs">
                          App-Level Token (xapp-, Socket Mode)
                        </Label>
                        <Input
                          id="slack-app-token"
                          type="password"
                          data-testid="slack-app-token-input"
                          value={draft.appToken}
                          onChange={(e) => setDraft({ ...draft, appToken: e.target.value })}
                          placeholder="xapp-1-..."
                        />
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="slack-bot-token" className="text-xs">
                          Bot OAuth Token
                        </Label>
                        <Input
                          id="slack-bot-token"
                          type="password"
                          data-testid="slack-bot-token-input"
                          value={draft.botToken}
                          onChange={(e) => setDraft({ ...draft, botToken: e.target.value })}
                          placeholder="xoxb-..."
                        />
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="slack-signing-secret" className="text-xs">
                          Signing Secret (웹훅 모드 시 필수)
                        </Label>
                        <Input
                          id="slack-signing-secret"
                          type="password"
                          data-testid="slack-signing-secret-input"
                          value={draft.signingSecret}
                          onChange={(e) => setDraft({ ...draft, signingSecret: e.target.value })}
                          placeholder="Slack app signing secret"
                        />
                      </div>
                    </>
                  ) : null}

                  {connector.provider === "discord" ? (
                    <>
                      <div className="flex gap-1.5">
                        <button
                          type="button"
                          onClick={() => setDraft({ ...draft, mode: "socket" })}
                          className={`rounded-md border px-2 py-1 text-2xs ${draft.mode === "socket" ? "border-fg bg-[var(--s2)] font-semibold text-fg" : "border-line text-fg3"}`}
                        >
                          Gateway WSS (기본)
                        </button>
                        <button
                          type="button"
                          onClick={() => setDraft({ ...draft, mode: "webhook" })}
                          className={`rounded-md border px-2 py-1 text-2xs ${draft.mode === "webhook" ? "border-fg bg-[var(--s2)] font-semibold text-fg" : "border-line text-fg3"}`}
                        >
                          Webhook
                        </button>
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="discord-bot-token" className="text-xs">
                          Bot Token
                        </Label>
                        <Input
                          id="discord-bot-token"
                          type="password"
                          data-testid="discord-bot-token-input"
                          value={draft.botToken}
                          onChange={(e) => setDraft({ ...draft, botToken: e.target.value })}
                          placeholder="Discord bot token"
                        />
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="discord-pubkey" className="text-xs">
                          Ed25519 Public Key (웹훅 모드 시 필수)
                        </Label>
                        <Input
                          id="discord-pubkey"
                          data-testid="discord-public-key-input"
                          value={draft.publicKeyHex}
                          onChange={(e) => setDraft({ ...draft, publicKeyHex: e.target.value })}
                          placeholder="64-char hex Ed25519 public key"
                        />
                      </div>
                    </>
                  ) : null}

                  {connector.provider === "whatsapp" ? (
                    <>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="wa-access-token" className="text-xs">
                          Cloud API Access Token
                        </Label>
                        <Input
                          id="wa-access-token"
                          type="password"
                          data-testid="whatsapp-access-token-input"
                          value={draft.accessToken}
                          onChange={(e) => setDraft({ ...draft, accessToken: e.target.value })}
                          placeholder="Meta permanent system token"
                        />
                      </div>
                      <div className="grid grid-cols-2 gap-2">
                        <div className="flex flex-col gap-1">
                          <Label htmlFor="wa-phone-id" className="text-xs">
                            Phone Number ID
                          </Label>
                          <Input
                            id="wa-phone-id"
                            data-testid="whatsapp-phone-id-input"
                            value={draft.phoneNumberId}
                            onChange={(e) => setDraft({ ...draft, phoneNumberId: e.target.value })}
                            placeholder="109876543210"
                          />
                        </div>
                        <div className="flex flex-col gap-1">
                          <Label htmlFor="wa-verify-token" className="text-xs">
                            Verify Token
                          </Label>
                          <Input
                            id="wa-verify-token"
                            type="password"
                            data-testid="whatsapp-verify-token-input"
                            value={draft.verifyToken}
                            onChange={(e) => setDraft({ ...draft, verifyToken: e.target.value })}
                            placeholder="Webhook verify token"
                          />
                        </div>
                      </div>
                      <div className="flex flex-col gap-1">
                        <Label htmlFor="wa-app-secret" className="text-xs">
                          App Secret (HMAC-SHA256)
                        </Label>
                        <Input
                          id="wa-app-secret"
                          type="password"
                          data-testid="whatsapp-app-secret-input"
                          value={draft.appSecret}
                          onChange={(e) => setDraft({ ...draft, appSecret: e.target.value })}
                          placeholder="Meta App Secret"
                        />
                      </div>
                    </>
                  ) : null}

                  <div className="flex justify-end gap-2 pt-1">
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      onClick={() => setEditingProvider(null)}
                    >
                      {t("ambient.cancel")}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      data-testid={`connector-save-btn-${connector.provider}`}
                      onClick={() => void handleSave(connector.provider, connector.connectorId)}
                      disabled={isBusy || actionsLocked}
                    >
                      Save Credentials
                    </Button>
                  </div>
                </div>
              ) : null}
            </div>
          );
        })}
      </div>
    </section>
  );
}
