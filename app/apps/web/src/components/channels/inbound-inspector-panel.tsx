import { Activity, Play, ShieldCheck, ShieldOff } from "lucide-react";
import { useState } from "react";
import {
  AF_SURFACE_CARD,
  AF_SURFACE_WELL,
  TONE_VARS,
  tonePillStyle,
  toneSurfaceStyle,
} from "@/components/bots/bot-design-tokens";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { serverOrigin } from "@/lib/api";
import { cn } from "@/lib/utils";
import {
  type ChannelConnectorEvent,
  type ChannelProvider,
  type InboundSimulationResponse,
  MESSENGER_PROVIDER_LABELS,
  type MessengerAdapterStatus,
} from "./channels-api";

export interface InboundInspectorPanelProps {
  readonly connectors: readonly MessengerAdapterStatus[];
  readonly recentEvents: readonly ChannelConnectorEvent[];
  readonly onSimulateInbound: (input: {
    provider: ChannelProvider;
    senderId: string;
    channelId: string;
    text: string;
  }) => Promise<InboundSimulationResponse>;
}

export function InboundInspectorPanel({
  connectors,
  recentEvents,
  onSimulateInbound,
}: InboundInspectorPanelProps) {
  const [provider, setProvider] = useState<ChannelProvider>("telegram");
  const [senderId, setSenderId] = useState("tg_operator");
  const [channelId, setChannelId] = useState("chat-1");
  const [text, setText] = useState("/board");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<InboundSimulationResponse | null>(null);
  const [formattedCommandJson, setFormattedCommandJson] = useState("");

  const handleSimulate = async () => {
    if (!senderId.trim() || !channelId.trim()) {
      setError("Sender ID and Channel ID are required");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const response = await onSimulateInbound({
        provider,
        senderId: senderId.trim(),
        channelId: channelId.trim(),
        text,
      });
      setResult(response);
      setFormattedCommandJson(JSON.stringify(response.parsedCommand, null, 2));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Inbound test failed");
      setResult(null);
      setFormattedCommandJson("");
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="flex flex-col gap-4" data-testid="channels-inbound-section">
      <div className={`p-4 ${AF_SURFACE_CARD}`}>
        <h2 className="mb-3 text-[14px] font-semibold tracking-tight">
          Webhook Endpoints & Signature Verification
        </h2>
        <div className="overflow-x-auto rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]">
          <table className="w-full text-left text-xs">
            <thead>
              <tr className="border-b border-[var(--line-2,var(--border))] text-[10px] tracking-[0.07em] text-muted-foreground uppercase">
                <th className="px-3.5 py-2.5 font-bold">Provider</th>
                <th className="px-3.5 py-2.5 font-bold">Webhook URL</th>
                <th className="px-3.5 py-2.5 font-bold">Signature Header</th>
                <th className="px-3.5 py-2.5 font-bold">Status</th>
              </tr>
            </thead>
            <tbody>
              {connectors.map((item) => (
                <tr
                  key={item.provider}
                  className="border-b border-[var(--line,var(--border))] last:border-0"
                  data-testid={`webhook-status-row-${item.provider}`}
                >
                  <td className="px-3.5 py-2.5 font-semibold">
                    {MESSENGER_PROVIDER_LABELS[item.provider]}
                  </td>
                  <td className="px-3.5 py-2.5 font-mono text-[11px] text-muted-foreground">
                    {`${serverOrigin}${item.webhookPath}`}
                  </td>
                  <td className="px-3.5 py-2.5 font-mono text-[11px]">{item.signatureHeader}</td>
                  <td className="px-3.5 py-2.5">
                    <span className="inline-flex items-center gap-1.5">
                      {item.signatureVerified ? (
                        <ShieldCheck className="size-3.5" style={{ color: TONE_VARS.done }} />
                      ) : (
                        <ShieldOff className="size-3.5" style={{ color: TONE_VARS.refusal }} />
                      )}
                      {item.configured
                        ? item.signatureVerified
                          ? "Verified"
                          : "Configured (unverified)"
                        : "Unconfigured"}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>

      <div className={`p-4 ${AF_SURFACE_CARD}`}>
        <h3 className="mb-3 text-[14px] font-semibold tracking-tight">
          Offline Inbound Command Gate Tester
        </h3>
        {error ? (
          <div
            style={toneSurfaceStyle("failed")}
            className="mb-3 rounded-[12px] px-3 py-2 text-xs text-[var(--failed,var(--status-failed))]"
            data-testid="inbound-test-error"
          >
            {error}
          </div>
        ) : null}
        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          <div className="flex flex-col gap-1">
            <Label htmlFor="sim-provider" className="text-xs">
              Provider
            </Label>
            <select
              id="sim-provider"
              data-testid="inbound-test-provider"
              value={provider}
              onChange={(e) => setProvider(e.target.value as ChannelProvider)}
              className="h-9 rounded-[9px] border border-[var(--line-2,var(--input))] bg-[var(--sunk,var(--panel))] px-2.5 text-xs"
            >
              <option value="telegram">telegram</option>
              <option value="slack">slack</option>
              <option value="discord">discord</option>
              <option value="whatsapp">whatsapp</option>
            </select>
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="sim-sender" className="text-xs">
              Sender ID
            </Label>
            <Input
              id="sim-sender"
              data-testid="inbound-test-sender"
              value={senderId}
              onChange={(e) => setSenderId(e.target.value)}
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="sim-channel" className="text-xs">
              Channel ID
            </Label>
            <Input
              id="sim-channel"
              data-testid="inbound-test-channel"
              value={channelId}
              onChange={(e) => setChannelId(e.target.value)}
            />
          </div>
        </div>
        <div className="mt-3 flex flex-col gap-1">
          <Label htmlFor="sim-text" className="text-xs">
            Inbound Message Text
          </Label>
          <Textarea
            id="sim-text"
            data-testid="inbound-test-text"
            rows={2}
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="/board, /start proj-core Check build, /approve act_..."
          />
        </div>
        <div className="mt-3 flex justify-end">
          <Button
            type="button"
            size="sm"
            data-testid="inbound-test-run-btn"
            onClick={() => void handleSimulate()}
            disabled={busy}
            className="border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:opacity-90"
          >
            <Play className="mr-1 size-3.5" />
            Evaluate Command Gate
          </Button>
        </div>

        {result ? (
          <div
            className={`${AF_SURFACE_WELL} mt-3 p-3.5 text-xs`}
            data-testid="inbound-test-result"
          >
            <div className="mb-2.5 flex flex-wrap items-center gap-2">
              <span
                style={tonePillStyle(result.wouldAllow ? "done" : "failed")}
                className="rounded-full px-2.5 py-0.5 font-semibold"
                data-testid="inbound-test-verdict"
              >
                {result.wouldAllow ? "Would Allow" : "Blocked / Untrusted"}
              </span>
              <span className="font-mono text-[11px]">Kind: {result.parsedCommand.kind}</span>
              <span className="font-mono text-[11px]">
                Sender paired: {result.senderPaired ? "yes" : "no"}
              </span>
              <span
                style={tonePillStyle("taint")}
                className="rounded-full px-2 py-0.5 font-mono text-[10.5px] font-semibold"
              >
                Provenance: {result.taggedMessage.source} (untrusted)
              </span>
            </div>
            <pre className="max-h-48 overflow-auto rounded-[8px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-2.5 font-mono text-[11px]">
              {formattedCommandJson}
            </pre>
          </div>
        ) : null}
      </div>

      <div className={`p-4 ${AF_SURFACE_CARD}`}>
        <div className="mb-2.5 flex items-center gap-2">
          <Activity className="size-4 text-muted-foreground" />
          <h3 className="text-[14px] font-semibold tracking-tight">
            Recent Connector Events ({recentEvents.length})
          </h3>
        </div>
        {recentEvents.length === 0 ? (
          <p className="text-xs text-muted-foreground" data-testid="connector-events-empty">
            No connector events recorded yet.
          </p>
        ) : (
          <div className="flex flex-col gap-1.5 text-xs">
            {recentEvents.slice(0, 15).map((event) => (
              <div
                key={event.id}
                data-testid={`connector-event-${event.id}`}
                className={`${AF_SURFACE_WELL} flex items-center justify-between gap-2 px-3 py-2`}
              >
                <div className="flex items-center gap-2">
                  <span className="font-mono text-[11px] font-semibold">{event.provider}</span>
                  <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 font-mono text-[10px]">
                    {event.direction}
                  </span>
                  <span
                    className={cn(
                      "text-[11px]",
                      event.outcome === "rejected"
                        ? "font-medium text-[var(--failed,var(--status-failed))]"
                        : "text-muted-foreground",
                    )}
                  >
                    {event.detail}
                  </span>
                </div>
                <span className="shrink-0 font-mono text-[10.5px] text-muted-foreground">
                  {event.at}
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    </section>
  );
}
