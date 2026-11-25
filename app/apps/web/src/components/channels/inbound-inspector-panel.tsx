import { Activity, Play, ShieldCheck, ShieldOff } from "lucide-react";
import { useState } from "react";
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
      <div className="rounded-lg border border-border bg-card p-4">
        <h2 className="mb-3 text-sm font-semibold">Webhook Endpoints & Signature Verification</h2>
        <div className="overflow-x-auto">
          <table className="w-full text-left text-xs">
            <thead>
              <tr className="border-b border-border text-muted-foreground">
                <th className="py-2 pr-3 font-medium">Provider</th>
                <th className="py-2 pr-3 font-medium">Webhook URL</th>
                <th className="py-2 pr-3 font-medium">Signature Header</th>
                <th className="py-2 font-medium">Status</th>
              </tr>
            </thead>
            <tbody>
              {connectors.map((item) => (
                <tr
                  key={item.provider}
                  className="border-b border-border/50 last:border-0"
                  data-testid={`webhook-status-row-${item.provider}`}
                >
                  <td className="py-2 pr-3 font-medium">
                    {MESSENGER_PROVIDER_LABELS[item.provider]}
                  </td>
                  <td className="py-2 pr-3 font-mono text-[11px] text-muted-foreground">
                    {`${serverOrigin}${item.webhookPath}`}
                  </td>
                  <td className="py-2 pr-3 font-mono text-[11px]">{item.signatureHeader}</td>
                  <td className="py-2">
                    <span className="inline-flex items-center gap-1">
                      {item.signatureVerified ? (
                        <ShieldCheck className="size-3.5 text-emerald-500" />
                      ) : (
                        <ShieldOff className="size-3.5 text-muted-foreground" />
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

      <div className="rounded-lg border border-border bg-card p-4">
        <h3 className="mb-3 text-sm font-semibold">Offline Inbound Command Gate Tester</h3>
        {error ? (
          <div
            className="mb-3 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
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
              className="h-9 rounded-md border border-input bg-background px-2.5 text-xs"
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
          >
            <Play className="mr-1 size-3.5" />
            Evaluate Command Gate
          </Button>
        </div>

        {result ? (
          <div
            className="mt-3 rounded-md border border-border bg-muted/40 p-3 text-xs"
            data-testid="inbound-test-result"
          >
            <div className="mb-2 flex flex-wrap items-center gap-2">
              <span
                className={cn(
                  "rounded-full px-2 py-0.5 font-medium",
                  result.wouldAllow
                    ? "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400"
                    : "bg-destructive/15 text-destructive",
                )}
                data-testid="inbound-test-verdict"
              >
                {result.wouldAllow ? "Would Allow" : "Blocked / Untrusted"}
              </span>
              <span>Kind: {result.parsedCommand.kind}</span>
              <span>Sender paired: {result.senderPaired ? "yes" : "no"}</span>
              <span>Provenance: {result.taggedMessage.source} (untrusted)</span>
            </div>
            <pre className="max-h-48 overflow-auto rounded bg-background p-2 text-[11px]">
              {formattedCommandJson}
            </pre>
          </div>
        ) : null}
      </div>

      <div className="rounded-lg border border-border bg-card p-4">
        <div className="mb-2 flex items-center gap-2">
          <Activity className="size-4 text-muted-foreground" />
          <h3 className="text-sm font-semibold">Recent Connector Events ({recentEvents.length})</h3>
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
                className="flex items-center justify-between gap-2 rounded border border-border/60 px-2.5 py-1.5"
              >
                <div className="flex items-center gap-2">
                  <span className="font-mono text-[11px] font-medium">{event.provider}</span>
                  <span className="rounded bg-muted px-1.5 py-0.5 text-[10px]">
                    {event.direction}
                  </span>
                  <span
                    className={cn(
                      "text-[11px]",
                      event.outcome === "rejected" ? "text-destructive" : "text-muted-foreground",
                    )}
                  >
                    {event.detail}
                  </span>
                </div>
                <span className="shrink-0 text-[11px] text-muted-foreground">{event.at}</span>
              </div>
            ))}
          </div>
        )}
      </div>
    </section>
  );
}
