import { CheckCircle2, Lock, ShieldCheck, X } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  type ConnectorTransportMode,
  completeConnectorOAuth,
  type ExternalConnectorKind,
  startConnectorOAuth,
  testUnifiedConnector,
  upsertUnifiedConnector,
} from "./channels-api";

export interface ConnectWizardModalProps {
  readonly open: boolean;
  readonly initialKind?: ExternalConnectorKind;
  readonly gateBlocked?: boolean;
  readonly onClose: () => void;
  readonly onConnected: () => Promise<void>;
}

interface WizardPreset {
  readonly kind: ExternalConnectorKind;
  readonly title: string;
  readonly transportMode: ConnectorTransportMode;
  readonly transportBadge: string;
  readonly guide: string;
}

const WIZARD_PRESETS: readonly WizardPreset[] = [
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
    kind: "gmail",
    title: "Gmail",
    transportMode: "oauth_polling",
    transportBadge: "OAuth · 읽기/초안 기본",
    guide:
      "로컬 맥북에서는 127.0.0.1 루프백으로, 클라우드 VM에서는 인증 코드 붙여넣기로 연결합니다.",
  },
  {
    kind: "imap_smtp",
    title: "IMAP / SMTP",
    transportMode: "imap_smtp",
    transportBadge: "앱 비밀번호 · TLS",
    guide: "Naver, Daum, iCloud, Fastmail 등의 앱 비밀번호와 IMAP/SMTP 호스트를 입력하세요.",
  },
  {
    kind: "x",
    title: "X (Twitter)",
    transportMode: "oauth_rest",
    transportBadge: "OAuth · 게시 전 승인 필수",
    guide: "X OAuth 액세스 토큰으로 연결합니다. 모든 게시는 내용 보고 승인하기를 거칩니다.",
  },
  {
    kind: "threads",
    title: "Threads",
    transportMode: "oauth_rest",
    transportBadge: "OAuth · 게시 전 승인 필수",
    guide: "Meta Threads 액세스 토큰으로 연결합니다. 모든 게시는 내용 보고 승인하기를 거칩니다.",
  },
  {
    kind: "linkedin",
    title: "LinkedIn",
    transportMode: "oauth_rest",
    transportBadge: "OAuth · 게시 전 승인 필수",
    guide: "LinkedIn OAuth 토큰으로 연결합니다. 모든 게시는 내용 보고 승인하기를 거칩니다.",
  },
];

export function ConnectWizardModal({
  open,
  initialKind = "slack",
  gateBlocked = false,
  onClose,
  onConnected,
}: ConnectWizardModalProps) {
  const [step, setStep] = useState<1 | 2 | 3>(1);
  const [kind, setKind] = useState<ExternalConnectorKind>(initialKind);
  const [label, setLabel] = useState("");
  const [botToken, setBotToken] = useState("");
  const [appToken, setAppToken] = useState("");
  const [accessToken, setAccessToken] = useState("");
  const [accountLabel, setAccountLabel] = useState("");
  const [oauthMode, setOauthMode] = useState<"loopback" | "paste_code">("loopback");
  const [oauthClientId, setOauthClientId] = useState("");
  const [oauthState, setOauthState] = useState("");
  const [oauthAuthUrl, setOauthAuthUrl] = useState("");
  const [oauthCode, setOauthCode] = useState("");
  const [imapHost, setImapHost] = useState("imap.gmail.com");
  const [smtpHost, setSmtpHost] = useState("smtp.gmail.com");
  const [appPassword, setAppPassword] = useState("");
  const [allowSend, setAllowSend] = useState(false);
  const [allowlistedSenders, setAllowlistedSenders] = useState("");
  const [confirmedApprovalPolicy, setConfirmedApprovalPolicy] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [testOutcome, setTestOutcome] = useState<{
    readonly ok: boolean;
    readonly accountLabel: string | null;
    readonly error: string | null;
  } | null>(null);

  if (!open) return null;

  const preset = WIZARD_PRESETS.find((p) => p.kind === kind) ?? WIZARD_PRESETS[0];
  if (!preset) return null;
  const connectorId = `${kind}-primary`;

  const handleStartGmailOAuth = async () => {
    setError(null);
    setBusy(true);
    try {
      const res = await startConnectorOAuth(connectorId, {
        kind: "gmail",
        label: label.trim() || "Gmail",
        clientId: oauthClientId.trim(),
        mode: oauthMode,
        includeSendScope: allowSend,
      });
      setOauthState(res.state);
      setOauthAuthUrl(res.authorizeUrl);
    } catch (err) {
      setError(err instanceof Error ? err.message : "OAuth 시작에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const handleSaveAndTest = async () => {
    setError(null);
    setBusy(true);
    try {
      if (kind === "gmail" && oauthState && oauthCode.trim()) {
        await completeConnectorOAuth(connectorId, {
          state: oauthState,
          code: oauthCode.trim(),
          accountLabel: accountLabel.trim() || undefined,
        });
      } else {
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
          secrets.smtpHost = smtpHost.trim();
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
          label: label.trim() || preset.title,
          transportMode: preset.transportMode,
          ...(accountLabel.trim() ? { accountLabel: accountLabel.trim() } : {}),
          allowlist: {
            allowlistedSenders: senders,
            allowlistedChannels: [],
            ownerOnlyChat: senders.length === 0,
          },
          secrets,
        });
      }
      const res = await testUnifiedConnector(connectorId);
      setTestOutcome(res);
      await onConnected();
    } catch (err) {
      setError(err instanceof Error ? err.message : "연결 확인에 실패했습니다.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-testid="connect-wizard-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-xs"
    >
      <div
        className="flex w-full max-w-xl flex-col gap-4 rounded-[22px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-5"
        style={{ boxShadow: "inset 0 1px 0 var(--hl-2, oklch(1 0 0 / 10%)), var(--lift-3)" }}
      >
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-foreground">연결 마법사 ({step}/3)</h2>
            <p className="mt-0.5 text-xs text-muted-foreground">
              포트 개방 없이 아웃바운드 연결로 안전하게 연동하고 암호화 Vault에 저장합니다.
            </p>
          </div>
          <Button type="button" size="icon-xs" variant="ghost" onClick={onClose}>
            <X className="size-4" />
          </Button>
        </div>

        {gateBlocked ? (
          <div
            data-testid="wizard-gate-banner"
            className="rounded-[12px] border border-[color-mix(in_oklch,var(--ember)_45%,transparent)] bg-[color-mix(in_oklch,var(--ember)_10%,transparent)] px-3 py-2 text-xs font-medium text-foreground"
          >
            재개 대기(boot-hold) 또는 전체 봇 멈춤 상태에서는 연결이 일시 멈춤 상태로 저장됩니다.
          </div>
        ) : null}

        {error ? (
          <div className="rounded-[10px] border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-xs text-[var(--failed)]">
            {error}
          </div>
        ) : null}

        {step === 1 ? (
          <div className="flex flex-col gap-3">
            <div className="grid grid-cols-4 gap-1.5">
              {WIZARD_PRESETS.map((item) => (
                <button
                  key={item.kind}
                  type="button"
                  data-testid={`wizard-kind-${item.kind}`}
                  onClick={() => setKind(item.kind)}
                  className={`rounded-[10px] border px-2.5 py-2 text-left text-xs font-medium transition ${
                    kind === item.kind
                      ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] text-foreground"
                      : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] text-muted-foreground hover:text-foreground"
                  }`}
                >
                  {item.title}
                </button>
              ))}
            </div>

            <div className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3 text-xs text-muted-foreground">
              <div className="mb-1 flex items-center justify-between gap-2">
                <span className="font-semibold text-foreground">{preset.title}</span>
                <span className="rounded-full border border-[var(--line,var(--border))] px-2 py-0.5 font-mono text-[10px]">
                  {preset.transportBadge}
                </span>
              </div>
              <p>{preset.guide}</p>
            </div>

            <div className="grid grid-cols-1 gap-2.5">
              <div className="flex flex-col gap-1">
                <Label className="text-xs">표시 이름</Label>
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
                    placeholder={kind === "telegram" ? "123456789:AABB..." : "Discord Bot Token"}
                  />
                </div>
              ) : null}

              {kind === "gmail" ? (
                <div className="flex flex-col gap-2">
                  <div className="flex gap-2">
                    <button
                      type="button"
                      data-testid="wizard-gmail-mode-loopback"
                      onClick={() => setOauthMode("loopback")}
                      className={`flex-1 rounded-[9px] border px-2.5 py-1.5 text-xs ${
                        oauthMode === "loopback"
                          ? "border-foreground bg-[var(--s2)] font-semibold text-foreground"
                          : "border-[var(--line)] text-muted-foreground"
                      }`}
                    >
                      로컬 맥북 (127.0.0.1 자동)
                    </button>
                    <button
                      type="button"
                      data-testid="wizard-gmail-mode-paste"
                      onClick={() => setOauthMode("paste_code")}
                      className={`flex-1 rounded-[9px] border px-2.5 py-1.5 text-xs ${
                        oauthMode === "paste_code"
                          ? "border-foreground bg-[var(--s2)] font-semibold text-foreground"
                          : "border-[var(--line)] text-muted-foreground"
                      }`}
                    >
                      클라우드 VM (코드 붙여넣기)
                    </button>
                  </div>
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">OAuth Client ID</Label>
                    <Input
                      data-testid="wizard-oauth-client-id"
                      value={oauthClientId}
                      onChange={(e) => setOauthClientId(e.target.value)}
                      placeholder="123456.apps.googleusercontent.com"
                    />
                  </div>
                  <div className="flex items-center gap-2">
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid="wizard-gmail-start-oauth"
                      disabled={busy || oauthClientId.trim().length < 4}
                      onClick={() => void handleStartGmailOAuth()}
                    >
                      OAuth 인증 링크 생성
                    </Button>
                    {oauthAuthUrl ? (
                      <a
                        href={oauthAuthUrl}
                        target="_blank"
                        rel="noreferrer"
                        className="text-xs underline"
                      >
                        브라우저에서 열기
                      </a>
                    ) : null}
                  </div>
                  {oauthAuthUrl ? (
                    <div className="flex flex-col gap-1">
                      <Label className="text-xs">승인 코드 (Authorization Code)</Label>
                      <Input
                        type="password"
                        data-testid="wizard-oauth-code"
                        value={oauthCode}
                        onChange={(e) => setOauthCode(e.target.value)}
                        placeholder="리다이렉트된 code 값 붙여넣기"
                      />
                    </div>
                  ) : null}
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">계정 이메일 (선택)</Label>
                    <Input
                      data-testid="wizard-account-label"
                      value={accountLabel}
                      onChange={(e) => setAccountLabel(e.target.value)}
                      placeholder="owner@gmail.com"
                    />
                  </div>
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
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">IMAP 호스트</Label>
                    <Input value={imapHost} onChange={(e) => setImapHost(e.target.value)} />
                  </div>
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">SMTP 호스트</Label>
                    <Input value={smtpHost} onChange={(e) => setSmtpHost(e.target.value)} />
                  </div>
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

              {kind === "x" || kind === "threads" || kind === "linkedin" ? (
                <div className="flex flex-col gap-2">
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">계정 핸들 / 이름</Label>
                    <Input
                      data-testid="wizard-account-label"
                      value={accountLabel}
                      onChange={(e) => setAccountLabel(e.target.value)}
                      placeholder="@agentflow_handle"
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <Label className="text-xs">OAuth Access Token</Label>
                    <Input
                      type="password"
                      data-testid="wizard-social-token"
                      value={accessToken}
                      onChange={(e) => setAccessToken(e.target.value)}
                      placeholder="OAuth Bearer 토큰"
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
              className="authority rounded-[12px] border border-[color-mix(in_oklch,var(--fg,var(--foreground))_20%,transparent)] bg-[var(--s2,var(--secondary))] p-3.5 text-xs"
            >
              <p className="mb-2 flex items-center gap-1.5 text-[10px] font-bold tracking-[0.08em] uppercase">
                <ShieldCheck className="size-3.5" />
                안전 기본값 확인
              </p>
              <ul className="flex flex-col gap-1.5 text-muted-foreground">
                <li>• 외부 메시지·이메일·소셜 멘션은 taint=1 격리 데이터로만 읽습니다.</li>
                <li>
                  • 봇이 읽은 내용으로 MEMORY.md에 직접 쓰거나 승인 명령을 실행할 수 없습니다.
                </li>
                <li>
                  • 모든 외부 이메일 발송·소셜 게시·채널 전송은 소유자의 내용 보고 승인하기를
                  거칩니다.
                </li>
              </ul>
            </div>

            <label className="flex cursor-pointer items-center gap-2 text-xs text-foreground">
              <input
                type="checkbox"
                data-testid="wizard-allow-send-toggle"
                checked={allowSend}
                onChange={(e) => setAllowSend(e.target.checked)}
              />
              <span>승인 후 외부 전송 허용 (기본값: 읽기·초안 전용)</span>
            </label>

            <div className="flex flex-col gap-1">
              <Label className="text-xs">
                허용 발신자 ID (쉼표 구분, 비우면 소유자 페어링만 허용)
              </Label>
              <Input
                data-testid="wizard-allowlist-input"
                value={allowlistedSenders}
                onChange={(e) => setAllowlistedSenders(e.target.value)}
                placeholder="U_OWNER_1, 777"
              />
            </div>

            <label className="flex cursor-pointer items-center gap-2 rounded-[10px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-xs font-medium text-foreground">
              <input
                type="checkbox"
                data-testid="wizard-confirm-policy-checkbox"
                checked={confirmedApprovalPolicy}
                onChange={(e) => setConfirmedApprovalPolicy(e.target.checked)}
              />
              <span>외부 발송·게시는 항상 승인/거절 확인을 거침을 확인합니다.</span>
            </label>
          </div>
        ) : null}

        {step === 3 ? (
          <div className="flex flex-col gap-3">
            <div className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3.5 text-xs">
              <p className="font-semibold text-foreground">암호화 Vault 저장 및 연결 확인</p>
              <p className="mt-1 text-muted-foreground">
                비밀 키는 AES-256-GCM으로 암호화되어 Vault에만 저장되며 외부 메시지를 발송하지 않는
                읽기 전용 테스트를 실행합니다.
              </p>
            </div>
            {testOutcome ? (
              <div
                data-testid="wizard-test-outcome"
                className={`flex items-center gap-2 rounded-[12px] border p-3 text-xs ${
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

        <div className="flex items-center justify-between border-t border-[var(--line,var(--border))] pt-3">
          <div className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
            <Lock className="size-3.5" />
            <span>AES-256-GCM Vault</span>
          </div>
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
                disabled={busy}
                onClick={() => void handleSaveAndTest()}
                className="border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
              >
                {busy ? "확인 중…" : "연결 확인 및 저장"}
              </Button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
