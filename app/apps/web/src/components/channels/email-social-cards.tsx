import { Mail, RefreshCw, Share2, ShieldAlert, Wrench } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import {
  type ConnectorGateState,
  deleteUnifiedConnector,
  type ExternalConnectorKind,
  type ExternalConnectorState,
  type ExternalConnectorStatus,
  type McpConnectorSummary,
  syncConnector,
  testUnifiedConnector,
} from "./channels-api";
import { DisconnectButton } from "./disconnect-button";
import { linkImapAccount, PersonalFailure } from "./personal-api";

export interface EmailSocialCardsProps {
  readonly disconnectLocked?: boolean;
  readonly connectors: readonly ExternalConnectorStatus[];
  readonly mcpConnectors: readonly McpConnectorSummary[];
  readonly gate: ConnectorGateState | null;
  readonly onOpenWizard: (kind: ExternalConnectorKind) => void;
  readonly onReload: () => Promise<void>;
}

const EMAIL_SOCIAL_KINDS: ReadonlyArray<{
  readonly kind: ExternalConnectorKind;
  readonly title: string;
  readonly category: "email" | "social";
  readonly transportLabel: string;
}> = [
  {
    kind: "gmail",
    title: "Gmail",
    category: "email",
    transportLabel: "읽기 · 검색 · 초안 · 승인 후 답장 발송",
  },
  {
    kind: "imap_smtp",
    title: "IMAP 읽기 전용",
    category: "email",
    transportLabel: "읽기·검색 전용 · SMTP 발송 미지원",
  },
  { kind: "x", title: "X (Twitter)", category: "social", transportLabel: "OAuth · 승인 후 게시" },
  { kind: "threads", title: "Threads", category: "social", transportLabel: "OAuth · 승인 후 게시" },
  {
    kind: "linkedin",
    title: "LinkedIn",
    category: "social",
    transportLabel: "OAuth · 승인 후 게시",
  },
];

function statePill(state: ExternalConnectorState | "unconnected"): {
  readonly label: string;
  readonly tone: "done" | "needs" | "failed" | "idle";
} {
  if (state === "connected") return { label: "연결됨", tone: "done" };
  if (state === "reconnecting") return { label: "다시 연결 중…", tone: "needs" };
  if (state === "paused") return { label: "일시 멈춤", tone: "needs" };
  if (state === "error") return { label: "확인 필요", tone: "failed" };
  return { label: "미연결", tone: "idle" };
}

export function EmailSocialCards({
  disconnectLocked = false,
  connectors,
  mcpConnectors,
  gate,
  onOpenWizard,
  onReload,
}: EmailSocialCardsProps) {
  const { t } = useI18n();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [banner, setBanner] = useState<string | null>(null);

  const byKind = new Map<ExternalConnectorKind, ExternalConnectorStatus>();
  for (const c of connectors) {
    byKind.set(c.kind, c);
  }

  const handleTest = async (id: string) => {
    setBanner(null);
    setBusyId(id);
    try {
      const res = await testUnifiedConnector(id);
      setBanner(
        res.ok ? `연결 확인됨 (${res.accountLabel ?? id})` : `연결 실패: ${res.error ?? "오류"}`,
      );
      await onReload();
    } catch (err) {
      setBanner(err instanceof Error ? err.message : "연결 확인 실패");
    } finally {
      setBusyId(null);
    }
  };

  const handleSync = async (id: string) => {
    setBanner(null);
    setBusyId(id);
    try {
      const res = await syncConnector(id);
      setBanner(`동기화 완료: 새 메시지 ${res.fetchedCount}건 (격리 차단 ${res.rejectedCount}건)`);
      await onReload();
    } catch (err) {
      setBanner(err instanceof Error ? err.message : "동기화 실패");
    } finally {
      setBusyId(null);
    }
  };

  const handleLink = async (id: string) => {
    setBanner(null);
    setBusyId(id);
    try {
      await linkImapAccount(new AbortController().signal, id);
      setBanner(t("channels.imapLink.done"));
    } catch (err) {
      const reason = err instanceof PersonalFailure ? err.message : "unavailable";
      setBanner(
        reason === "already_linked"
          ? t("channels.imapLink.already")
          : t("channels.imapLink.failed", { reason }),
      );
    } finally {
      setBusyId(null);
    }
  };

  const handleDisconnect = async (id: string) => {
    setBanner(null);
    setBusyId(id);
    try {
      const result = await deleteUnifiedConnector(id);
      if (!result.ok) setBanner(t("channels.disconnect.changed"));
      await onReload();
    } catch (err) {
      setBanner(err instanceof Error ? err.message : "연결 해제 실패");
    } finally {
      setBusyId(null);
    }
  };

  return (
    <div className="flex flex-col gap-5" data-testid="email-social-section">
      {gate?.blocked ? (
        <div
          data-testid="connectors-gate-banner"
          className="flex items-center gap-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--ember)_45%,transparent)] bg-[color-mix(in_oklch,var(--ember)_10%,transparent)] px-3.5 py-2.5 text-xs font-medium text-foreground"
        >
          <ShieldAlert className="size-4 shrink-0 text-[var(--ember)]" />
          <span>
            {gate.code === "estop_active"
              ? "전체 봇 멈춤이 켜져 있어 모든 커넥터 수신·발신이 일시 멈춤 상태입니다."
              : "재개 대기(boot-hold) 모드에서는 커넥터 실행과 외부 전송이 잠겨 있습니다."}
          </span>
        </div>
      ) : null}

      {banner ? (
        <div className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-3.5 py-2 text-xs text-foreground">
          {banner}
        </div>
      ) : null}

      <section className="flex flex-col gap-2.5">
        <div className="flex items-center gap-2">
          <Mail className="size-4 text-muted-foreground" />
          <h3 className="text-sm font-semibold text-foreground">이메일 · 소셜</h3>
        </div>
        <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
          {EMAIL_SOCIAL_KINDS.map((item) => {
            const existing = byKind.get(item.kind);
            const pill = statePill(existing ? existing.state : "unconnected");
            const isBusy = existing ? busyId === existing.id : false;
            return (
              <div
                key={item.kind}
                data-testid={`unified-card-${item.kind}`}
                className="flex flex-col gap-3 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-4"
                style={{ boxShadow: "inset 0 1px 0 var(--hl), var(--lift-1)" }}
              >
                <div className="flex items-start justify-between gap-2">
                  <div className="flex flex-col gap-1">
                    <div className="flex items-center gap-2">
                      {item.category === "email" ? (
                        <Mail className="size-3.5 text-muted-foreground" />
                      ) : (
                        <Share2 className="size-3.5 text-muted-foreground" />
                      )}
                      <span className="text-sm font-semibold text-foreground">{item.title}</span>
                      <Badge tone={pill.tone}>{pill.label}</Badge>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 text-[length:var(--t-2xs)] text-muted-foreground">
                      <span className="rounded-full border border-[var(--line,var(--border))] px-2 py-0.5 font-mono text-[length:var(--t-2xs)]">
                        {item.transportLabel}
                      </span>
                      {existing?.accountLabel ? (
                        <span className="font-mono text-foreground">{existing.accountLabel}</span>
                      ) : null}
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      type="button"
                      size="sm"
                      data-testid={`unified-connect-btn-${item.kind}`}
                      disabled={Boolean(gate?.blocked) || isBusy}
                      onClick={() => onOpenWizard(item.kind)}
                      className="border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                    >
                      {existing ? "관리" : "연결하기"}
                    </Button>
                    {existing ? (
                      <DisconnectButton
                        external={true}
                        connector={existing}
                        title={item.title}
                        Icon={item.category === "email" ? Mail : Share2}
                        disabled={disconnectLocked || Boolean(gate?.blocked) || busyId !== null}
                        onManage={() => onOpenWizard(item.kind)}
                        onDisconnect={handleDisconnect}
                      />
                    ) : null}
                  </div>
                </div>

                {existing ? (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] bg-[var(--sunk,var(--panel))] px-3 py-2 text-[length:var(--t-2xs)] text-muted-foreground">
                    <span>연결된 봇 {existing.boundBotCount}개</span>
                    <div className="flex items-center gap-1.5">
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        disabled={isBusy}
                        onClick={() => void handleTest(existing.id)}
                      >
                        연결 확인
                      </Button>
                      {item.kind === "imap_smtp" && existing.state === "connected" ? (
                        <Button
                          type="button"
                          size="xs"
                          variant="outline"
                          data-testid="imap-personal-link"
                          disabled={Boolean(gate?.blocked) || isBusy}
                          onClick={() => void handleLink(existing.id)}
                        >
                          {t("channels.imapLink.action")}
                        </Button>
                      ) : null}
                      {item.category === "email" ? (
                        <Button
                          type="button"
                          size="xs"
                          variant="outline"
                          disabled={Boolean(gate?.blocked) || isBusy}
                          onClick={() => void handleSync(existing.id)}
                        >
                          <RefreshCw className="mr-1 size-3" />
                          동기화
                        </Button>
                      ) : null}
                    </div>
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      </section>

      <section className="flex flex-col gap-2.5" data-testid="mcp-connectors-summary">
        <div className="flex items-center gap-2">
          <Wrench className="size-4 text-muted-foreground" />
          <h3 className="text-sm font-semibold text-foreground">
            앱 커넥터 (MCP 마켓플레이스 연동)
          </h3>
        </div>
        <div className="rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-4 text-xs text-muted-foreground">
          {mcpConnectors.length === 0 ? (
            <p>
              GitHub, Linear, Notion, Calendar 등 MCP 앱 커넥터는 봇 설정의 MCP 마켓플레이스에서
              연결하면 Vault에 암호화 저장됩니다.
            </p>
          ) : (
            <div className="flex flex-col gap-2">
              {mcpConnectors.map((item) => (
                <div
                  key={`${item.botId}:${item.connectorId}`}
                  className="flex items-center justify-between rounded-[var(--r-md)] bg-[var(--sunk,var(--panel))] px-3 py-2"
                >
                  <span className="font-mono text-foreground">{item.connectorId}</span>
                  <span>
                    {item.verifiedReadOnly ? "읽기 전용 검증됨" : "표준"} ·{" "}
                    {item.hasVaultRef ? "Vault 암호화" : "미암호화"}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
