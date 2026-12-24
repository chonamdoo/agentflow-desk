import { useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { serverOrigin } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { shellMetrics } from "@/lib/shell-metrics";
import {
  type ChannelConnectorEvent,
  type ChannelProvider,
  type InboundSimulationResponse,
  isMessengerProvider,
  MESSENGER_PROVIDER_LABELS,
  MESSENGER_PROVIDERS,
  type MessengerAdapterStatus,
  type MessengerProvider,
} from "./channels-api";

export interface InboundInspectorPanelProps {
  readonly connectors: readonly MessengerAdapterStatus[];
  readonly recentEvents: readonly ChannelConnectorEvent[];
  readonly onFindConnections: () => void;
  readonly onEmailPreview: () => void;
  readonly onSimulateInbound: (input: {
    provider: ChannelProvider;
    senderId: string;
    channelId: string;
    text: string;
  }) => Promise<InboundSimulationResponse>;
}

const metrics = shellMetrics.channelInbound;
const buttonClass = "h-9 px-[var(--s3u)]";
const fieldClass = "flex min-w-0 flex-col";
const fieldStyle = { gap: metrics.labelGap };
const inputStyle = { height: metrics.inputHeight };
const inputClass =
  "w-full min-w-0 pointer-coarse:min-h-[var(--sz-control-lg)] rounded-[var(--r-md)] border border-line bg-bg px-[var(--s3u)] text-fg md:text-[length:var(--t-body)]";
const hintClass = "break-words text-xs text-fg3 leading-[var(--lh-ui)]";
const resultClass =
  "min-w-0 rounded-[var(--r-md)] bg-s2 px-[var(--s4u)] py-[var(--s3u)] text-fg2 text-[length:var(--t-ui)] leading-[var(--lh-body)]";
const titleClass = "font-semibold text-base text-fg";

export function InboundInspectorPanel({
  connectors,
  recentEvents,
  onFindConnections,
  onEmailPreview,
  onSimulateInbound,
}: InboundInspectorPanelProps) {
  const { t } = useI18n();
  const [provider, setProvider] = useState<MessengerProvider | "email">("telegram");
  const [senderId, setSenderId] = useState("operator");
  const [channelId, setChannelId] = useState("chat-1");
  const [text, setText] = useState("");
  const [preview, setPreview] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const [result, setResult] = useState<InboundSimulationResponse | null>(null);
  const parsedCommand = useMemo(
    () => result && JSON.stringify(result.parsedCommand, null, 2),
    [result],
  );
  const events = recentEvents.filter((event) => event.direction === "inbound");
  const configured = connectors.some((item) => item.configured && item.mode === "webhook");
  const ready = Boolean(senderId.trim() && channelId.trim() && text.trim());

  function clearResult() {
    setPreview(false);
    setError(false);
    setResult(null);
  }

  async function checkPermission() {
    if (busy || !ready || provider === "email") return;
    clearResult();
    setBusy(true);
    try {
      const response = await onSimulateInbound({
        provider,
        senderId: senderId.trim(),
        channelId: channelId.trim(),
        text,
      });
      if (
        response?.taggedMessage?.provider !== provider ||
        response.taggedMessage.senderId !== senderId.trim() ||
        response.taggedMessage.channelId !== channelId.trim() ||
        response.taggedMessage.rawText !== text ||
        typeof response.wouldAllow !== "boolean" ||
        typeof response.senderPaired !== "boolean" ||
        (response.wouldAllow && !response.senderPaired)
      ) {
        setError(true);
      } else setResult(response);
    } catch {
      setError(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section
      className="mx-auto flex w-full min-w-0 flex-col gap-[var(--s3_5u)]"
      style={{ maxWidth: metrics.maxWidth }}
      data-testid="channels-inbound-section"
    >
      <div
        className="flex min-w-0 flex-col gap-[var(--s3_5u)] rounded-[var(--r-xl)] border border-line bg-s1 px-[var(--s5u)]"
        style={{ paddingBlock: metrics.verticalInset }}
      >
        <h2 className={titleClass}>{t("channels.inbound.title")}</h2>
        <div className="flex items-center justify-between gap-[var(--s3u)] border-line border-b py-[var(--s3u)]">
          <details className="min-w-0 flex-1" open={configured}>
            <summary className="cursor-pointer list-none rounded-[var(--r-sm)] focus-visible:outline-ring">
              <strong className="t-body block">{t("channels.inbound.endpoints")}</strong>
              {!configured && (
                <span
                  className="block text-xs text-fg3"
                  style={{ lineHeight: shellMetrics.settings.hintLeading }}
                >
                  {t("channels.inbound.none")}
                </span>
              )}
            </summary>
            {connectors.map((item) => (
              <div
                key={item.connectorId ?? item.provider}
                data-testid={`webhook-status-row-${item.provider}`}
                className="mt-[var(--s2u)] flex min-w-0 flex-col gap-[var(--s1u)] text-xs text-fg2 [overflow-wrap:anywhere]"
              >
                <strong>
                  {MESSENGER_PROVIDER_LABELS[item.provider]} · {item.mode} ·{" "}
                  {item.configured
                    ? item.signatureVerified
                      ? t("channels.inbound.verified")
                      : t("channels.inbound.unverified")
                    : t("channels.inbound.notConfigured")}
                </strong>
                <code>
                  {serverOrigin}
                  {item.webhookPath}
                </code>
                <code>{item.signatureHeader}</code>
              </div>
            ))}
          </details>
          <Button
            type="button"
            variant="outline"
            className={buttonClass}
            onClick={onFindConnections}
          >
            {t("channels.inbound.find")}
          </Button>
        </div>
        <fieldset
          disabled={busy}
          className="grid min-w-0 grid-cols-1 gap-[var(--s3_5u)] sm:grid-cols-2 [&_label]:leading-[var(--s5u)]"
        >
          <div className={fieldClass} style={fieldStyle}>
            <Label htmlFor="sim-provider">{t("channels.inbound.provider")}</Label>
            <select
              id="sim-provider"
              data-testid="inbound-test-provider"
              value={provider}
              onChange={(e) => {
                const value = e.target.value;
                if (value === "email" || isMessengerProvider(value)) {
                  clearResult();
                  setProvider(value);
                }
              }}
              style={inputStyle}
              className={inputClass}
            >
              {MESSENGER_PROVIDERS.map((id) => (
                <option key={id} value={id}>
                  {MESSENGER_PROVIDER_LABELS[id]}
                </option>
              ))}
              <option value="email">{t("channels.inbound.email")}</option>
            </select>
          </div>
          {provider === "email" ? (
            <div className="flex items-end">
              <Button
                variant="outline"
                type="button"
                data-testid="inbound-open-email"
                onClick={onEmailPreview}
              >
                {t("channels.inbound.openEmail")}
              </Button>
            </div>
          ) : (
            <>
              <div className={fieldClass} style={fieldStyle}>
                <Label htmlFor="sim-sender">{t("channels.inbound.sender")}</Label>
                <Input
                  id="sim-sender"
                  data-testid="inbound-test-sender"
                  value={senderId}
                  onChange={(e) => {
                    clearResult();
                    setSenderId(e.target.value);
                  }}
                  className={inputClass}
                  style={inputStyle}
                />
              </div>
              <div className="flex min-w-0 flex-col sm:col-span-2" style={fieldStyle}>
                <Label htmlFor="sim-channel">{t("channels.inbound.channelId")}</Label>
                <Input
                  id="sim-channel"
                  data-testid="inbound-test-channel"
                  value={channelId}
                  onChange={(e) => {
                    clearResult();
                    setChannelId(e.target.value);
                  }}
                  className={inputClass}
                  style={inputStyle}
                />
              </div>
              <div className="flex min-w-0 flex-col sm:col-span-2" style={fieldStyle}>
                <Label htmlFor="sim-text">{t("channels.inbound.message")}</Label>
                <Textarea
                  id="sim-text"
                  data-testid="inbound-test-text"
                  value={text}
                  onChange={(e) => {
                    clearResult();
                    setText(e.target.value);
                  }}
                  placeholder={t("channels.inbound.placeholder")}
                  className={inputClass}
                  style={{ minHeight: metrics.textareaHeight }}
                />
              </div>
            </>
          )}
        </fieldset>
        {provider !== "email" && (
          <div className="flex flex-wrap justify-between gap-[var(--s2u)]">
            <Button
              type="button"
              variant="outline"
              data-testid="inbound-preview"
              className={buttonClass}
              disabled={busy || !text.trim()}
              onClick={() => {
                clearResult();
                setPreview(true);
              }}
            >
              {t("channels.inbound.preview")}
            </Button>
            <Button
              type="button"
              data-testid="inbound-test-run-btn"
              onClick={() => void checkPermission()}
              disabled={busy || !ready}
              className={buttonClass}
            >
              {t("channels.inbound.check")}
            </Button>
          </div>
        )}
        <div
          aria-live="polite"
          className={hintClass}
          style={{ lineHeight: shellMetrics.settings.hintLeading }}
        >
          {error ? (
            <p data-testid="inbound-test-error" className="text-failed">
              {t("channels.inbound.failure")}
            </p>
          ) : preview ? (
            <p
              data-testid="inbound-preview-text"
              className={`${resultClass} whitespace-pre-wrap [overflow-wrap:anywhere]`}
            >
              {text}
            </p>
          ) : result ? (
            <details data-testid="inbound-test-result" className={resultClass}>
              <summary className="cursor-pointer list-none">
                <span data-testid="inbound-test-verdict">
                  {result.wouldAllow ? t("channels.inbound.allow") : t("channels.inbound.deny")}
                </span>
                {!result.senderPaired && ` · ${t("channels.inbound.unpaired")}`}
              </summary>
              <p>{t("channels.inbound.source", { source: result.taggedMessage.source })}</p>
              <pre className="whitespace-pre-wrap [overflow-wrap:anywhere]">{parsedCommand}</pre>
            </details>
          ) : (
            t("channels.inbound.note")
          )}
        </div>
      </div>
      <h2 className={titleClass}>{t("channels.inbound.history")}</h2>
      {events.length === 0 ? (
        <p
          className={resultClass}
          style={{ paddingBlock: metrics.emptyInset }}
          data-testid="connector-events-empty"
        >
          {t("channels.inbound.empty")}
        </p>
      ) : (
        events.slice(0, 15).map((event) => (
          <div
            key={event.id}
            data-testid={`connector-event-${event.id}`}
            className={
              resultClass +
              " flex flex-wrap items-center justify-between gap-[var(--s2u)] [overflow-wrap:anywhere]"
            }
          >
            <strong>
              {event.provider} · {event.outcome}
            </strong>
            <span>{event.detail}</span>
            <time className="text-xs text-fg3">{event.at}</time>
          </div>
        ))
      )}
    </section>
  );
}
