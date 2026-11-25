import { Activity, Play, ShieldCheck, ShieldOff } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Badge, Chip } from "@/components/ui/design-system";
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
      <div className="card p-4">
        <h2 className="t-ui mb-3 font-semibold text-fg">
          Webhook Endpoints & Signature Verification
        </h2>
        <div className="well overflow-x-auto">
          <table className="dt">
            <thead>
              <tr>
                <th>Provider</th>
                <th>Webhook URL</th>
                <th>Signature Header</th>
                <th>Status</th>
              </tr>
            </thead>
            <tbody>
              {connectors.map((item) => (
                <tr key={item.provider} data-testid={`webhook-status-row-${item.provider}`}>
                  <td className="font-semibold text-fg">
                    {MESSENGER_PROVIDER_LABELS[item.provider]}
                  </td>
                  <td className="font-mono text-2xs text-fg3">
                    {`${serverOrigin}${item.webhookPath}`}
                  </td>
                  <td className="font-mono text-2xs text-fg2">{item.signatureHeader}</td>
                  <td>
                    <span className="inline-flex items-center gap-1.5 text-fg2">
                      {item.signatureVerified ? (
                        <ShieldCheck className="size-3.5 text-[var(--done)]" />
                      ) : (
                        <ShieldOff className="size-3.5 text-[var(--refusal)]" />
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

      <div className="card p-4">
        <h3 className="t-ui mb-3 font-semibold text-fg">Offline Inbound Command Gate Tester</h3>
        {error ? (
          <div
            className="mb-3 rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-xs text-[var(--failed)]"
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
              className="in h-9 px-2.5 text-xs"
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
            className="border-0 bg-action text-action-ink hover:opacity-90"
          >
            <Play className="mr-1 size-3.5" />
            Evaluate Command Gate
          </Button>
        </div>

        {result ? (
          <div className="well mt-3 p-3.5 text-xs" data-testid="inbound-test-result">
            <div className="mb-2.5 flex flex-wrap items-center gap-2">
              <Badge
                tone={result.wouldAllow ? "done" : "failed"}
                icon={result.wouldAllow ? "check" : "blocked"}
                data-testid="inbound-test-verdict"
              >
                {result.wouldAllow ? "Would Allow" : "Blocked / Untrusted"}
              </Badge>
              <span className="font-mono text-2xs text-fg2">Kind: {result.parsedCommand.kind}</span>
              <span className="font-mono text-2xs text-fg2">
                Sender paired: {result.senderPaired ? "yes" : "no"}
              </span>
              <Badge tone="taint" icon="warn">
                Provenance: {result.taggedMessage.source} (untrusted)
              </Badge>
            </div>
            <pre className="term max-h-48 overflow-auto p-2.5 text-2xs">{formattedCommandJson}</pre>
          </div>
        ) : null}
      </div>

      <div className="card p-4">
        <div className="mb-2.5 flex items-center gap-2">
          <Activity className="size-4 text-fg4" />
          <h3 className="t-ui font-semibold text-fg">
            Recent Connector Events ({recentEvents.length})
          </h3>
        </div>
        {recentEvents.length === 0 ? (
          <p className="text-xs text-fg3" data-testid="connector-events-empty">
            No connector events recorded yet.
          </p>
        ) : (
          <div className="lst text-xs">
            {recentEvents.slice(0, 15).map((event) => (
              <div
                key={event.id}
                data-testid={`connector-event-${event.id}`}
                style={{ gridTemplateColumns: "minmax(0, 1fr) auto" }}
                className="lrow py-2.5"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-mono text-2xs font-semibold text-fg">{event.provider}</span>
                  <Chip className="px-2 py-0.5 font-mono text-3xs">{event.direction}</Chip>
                  <span
                    className={cn(
                      "text-2xs",
                      event.outcome === "rejected"
                        ? "font-medium text-[var(--failed)]"
                        : "text-fg3",
                    )}
                  >
                    {event.detail}
                  </span>
                </div>
                <span className="shrink-0 font-mono text-3xs text-fg4">{event.at}</span>
              </div>
            ))}
          </div>
        )}
      </div>
    </section>
  );
}
