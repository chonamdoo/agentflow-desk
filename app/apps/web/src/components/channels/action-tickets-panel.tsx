import { Send, Ticket, Trash2 } from "lucide-react";
import { useState } from "react";
import {
  AF_SURFACE_CARD,
  StatusGlyph,
  TONE_VARS,
  tonePillStyle,
  toneSurfaceStyle,
} from "@/components/bots/bot-design-tokens";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";
import type {
  ChannelActionTicket,
  ChannelProvider,
  MessengerAdapterStatus,
  MessengerProvider,
  PairedChannelRecord,
} from "./channels-api";

export interface ActionTicketsPanelProps {
  readonly tickets: readonly ChannelActionTicket[];
  readonly pairings: readonly PairedChannelRecord[];
  readonly connectors: readonly MessengerAdapterStatus[];
  readonly onIssueTicket: (input: {
    recordId: string;
    provider: ChannelProvider;
    channelId: string;
    project: string;
    run: string;
    actionKey: string;
    op: "approve" | "decide";
    choiceIndex?: number;
  }) => Promise<void>;
  readonly onRevokeTicket: (actionId: string) => Promise<void>;
  readonly onDeliverTicketCard: (
    provider: MessengerProvider,
    ticketId: string,
    channelId: string,
  ) => Promise<void>;
}

const MESSENGER_SET = new Set<string>(["telegram", "slack", "discord", "whatsapp"]);

export function ActionTicketsPanel({
  tickets,
  pairings,
  connectors,
  onIssueTicket,
  onRevokeTicket,
  onDeliverTicketCard,
}: ActionTicketsPanelProps) {
  const activePairings = pairings.filter((item) => item.revokedAt === null);
  const [selectedTicketId, setSelectedTicketId] = useState<string | null>(
    tickets[0]?.actionId ?? null,
  );
  const [recordId, setRecordId] = useState(activePairings[0]?.id ?? "");
  const [channelId, setChannelId] = useState("");
  const [project, setProject] = useState("");
  const [run, setRun] = useState("");
  const [actionKey, setActionKey] = useState("");
  const [op, setOp] = useState<"approve" | "decide">("approve");
  const [choiceIndex, setChoiceIndex] = useState("0");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const selectedTicket =
    tickets.find((item) => item.actionId === selectedTicketId) ?? tickets[0] ?? null;

  const configuredProviders = new Set(
    connectors.filter((c) => c.configured).map((c) => c.provider),
  );

  const handleIssue = async () => {
    const targetRecord = activePairings.find(
      (item) => item.id === (recordId || activePairings[0]?.id),
    );
    if (!targetRecord) {
      setError("Pair an active channel sender before issuing an ActionTicket");
      return;
    }
    if (!channelId.trim() || !project.trim() || !run.trim() || !actionKey.trim()) {
      setError("Channel ID, project, run, and actionKey are required");
      return;
    }
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      await onIssueTicket({
        recordId: targetRecord.id,
        provider: targetRecord.provider,
        channelId: channelId.trim(),
        project: project.trim(),
        run: run.trim(),
        actionKey: actionKey.trim(),
        op,
        ...(op === "decide" ? { choiceIndex: Number.parseInt(choiceIndex, 10) || 0 } : {}),
      });
      setActionKey("");
      setNotice("ActionTicket issued");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to issue ActionTicket");
    } finally {
      setBusy(false);
    }
  };

  const handleDeliver = async (ticket: ChannelActionTicket) => {
    if (!MESSENGER_SET.has(ticket.provider)) return;
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      await onDeliverTicketCard(
        ticket.provider as MessengerProvider,
        ticket.actionId,
        ticket.channelId,
      );
      setNotice(`Delivered card for ${ticket.actionId} via ${ticket.provider}`);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to deliver ticket card");
    } finally {
      setBusy(false);
    }
  };

  const handleRevoke = async (actionId: string) => {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      await onRevokeTicket(actionId);
      setNotice(`Revoked ${actionId}`);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to revoke ticket");
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="flex flex-col gap-4" data-testid="channels-tickets-section">
      {error ? (
        <div
          style={toneSurfaceStyle("failed")}
          className="rounded-[12px] px-3.5 py-2.5 text-xs font-medium text-[var(--failed,var(--status-failed))]"
          data-testid="tickets-error-banner"
        >
          {error}
        </div>
      ) : null}
      {notice ? (
        <div
          style={toneSurfaceStyle("done")}
          className="rounded-[12px] px-3.5 py-2.5 text-xs font-medium"
          data-testid="tickets-notice-banner"
        >
          <span style={{ color: TONE_VARS.done }}>{notice}</span>
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <div className={`flex flex-col gap-2.5 p-4 ${AF_SURFACE_CARD}`}>
          <div className="flex items-center gap-2">
            <Ticket className="size-4 text-muted-foreground" />
            <h2 className="text-[14px] font-semibold tracking-tight">
              ActionTicket Queue ({tickets.length})
            </h2>
          </div>
          {tickets.length === 0 ? (
            <p className="text-xs text-muted-foreground" data-testid="tickets-empty">
              No active channel ActionTickets in the queue.
            </p>
          ) : (
            <div className="flex flex-col gap-2">
              {tickets.map((ticket) => {
                const isSelected = selectedTicket?.actionId === ticket.actionId;
                const isConsumed = ticket.consumedAt !== null;
                return (
                  <button
                    key={ticket.actionId}
                    type="button"
                    aria-current={isSelected ? "true" : undefined}
                    data-testid={`ticket-row-${ticket.actionId}`}
                    onClick={() => setSelectedTicketId(ticket.actionId)}
                    className={cn(
                      "flex flex-col gap-1 rounded-[12px] border p-3 text-left text-xs transition-colors",
                      isSelected
                        ? "border-foreground/30 bg-[var(--s2,var(--secondary))] shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%))]"
                        : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] hover:bg-[var(--s2,var(--secondary))]/70",
                    )}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <code className="font-mono text-[11px] font-semibold">{ticket.actionId}</code>
                      <span
                        style={tonePillStyle(isConsumed ? "idle" : "needs")}
                        className="rounded-full px-2 py-0.5 text-[10px] font-semibold"
                      >
                        {isConsumed ? "Consumed" : "Pending"}
                      </span>
                    </div>
                    <span className="font-mono text-[11px] text-muted-foreground">
                      {ticket.provider} · {ticket.project}/{ticket.run} · {ticket.op}
                    </span>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <div className={`flex flex-col gap-3 p-4 ${AF_SURFACE_CARD}`}>
          <h3 className="text-[14px] font-semibold tracking-tight">Ticket Inspection</h3>
          {selectedTicket ? (
            <div className="flex flex-col gap-3 text-xs" data-testid="ticket-detail-panel">
              <div
                className="rounded-[12px] bg-[var(--s2,var(--secondary))] p-3.5"
                style={{
                  boxShadow:
                    "inset 0 1px 0 var(--hl, oklch(1 0 0 / 7%)), inset 0 0 0 1px color-mix(in oklch, var(--fg, var(--foreground)) 20%, transparent)",
                }}
              >
                <p className="mb-2.5 flex items-center gap-1.5 text-[10px] font-bold tracking-[0.1em] text-foreground/80 uppercase">
                  <StatusGlyph kind="shield" className="size-3.5" />
                  <span>AgentFlow 검증 티켓 · CAS single-use</span>
                </p>
                <div className="grid grid-cols-2 gap-2.5">
                  <div>
                    <div className="text-[10.5px] font-semibold text-muted-foreground">
                      Action ID
                    </div>
                    <code className="font-mono text-[11px] text-foreground">
                      {selectedTicket.actionId}
                    </code>
                  </div>
                  <div>
                    <div className="text-[10.5px] font-semibold text-muted-foreground">
                      Operation
                    </div>
                    <div className="font-mono text-[11px] font-semibold text-foreground">
                      {selectedTicket.op}
                    </div>
                  </div>
                  <div>
                    <div className="text-[10.5px] font-semibold text-muted-foreground">
                      Provider / Channel
                    </div>
                    <div className="font-mono text-[11px] text-foreground">
                      {selectedTicket.provider}:{selectedTicket.channelId}
                    </div>
                  </div>
                  <div>
                    <div className="text-[10.5px] font-semibold text-muted-foreground">
                      Project / Run
                    </div>
                    <div className="font-mono text-[11px] text-foreground">
                      {selectedTicket.project} / {selectedTicket.run}
                    </div>
                  </div>
                  <div className="col-span-2">
                    <div className="text-[10.5px] font-semibold text-muted-foreground">
                      Action Key
                    </div>
                    <code className="break-all font-mono text-[11px] text-foreground">
                      {selectedTicket.actionKey}
                    </code>
                  </div>
                  <div className="col-span-2">
                    <div className="text-[10.5px] font-semibold text-muted-foreground">
                      Channel Command
                    </div>
                    <code
                      className="mt-1 inline-block rounded-[7px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2 py-1 font-mono text-[11px] text-foreground"
                      data-testid="ticket-detail-command"
                    >{`/approve ${selectedTicket.actionId}`}</code>
                  </div>
                  <div>
                    <div className="text-[10.5px] font-semibold text-muted-foreground">Expires</div>
                    <div className="font-mono text-[11px] text-foreground">
                      {selectedTicket.expiresAt}
                    </div>
                  </div>
                  <div>
                    <div className="text-[10.5px] font-semibold text-muted-foreground">
                      Consumed
                    </div>
                    <div className="font-mono text-[11px] text-foreground">
                      {selectedTicket.consumedAt ?? "Not yet consumed"}
                    </div>
                  </div>
                </div>
              </div>

              {selectedTicket.consumedAt === null ? (
                <div className="flex flex-wrap gap-2">
                  {MESSENGER_SET.has(selectedTicket.provider) &&
                  configuredProviders.has(selectedTicket.provider as MessengerProvider) ? (
                    <Button
                      type="button"
                      size="sm"
                      data-testid="ticket-deliver-card-btn"
                      onClick={() => void handleDeliver(selectedTicket)}
                      disabled={busy}
                      className="border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:opacity-90"
                    >
                      <Send className="mr-1 size-3.5" />
                      Deliver Card to {selectedTicket.provider}
                    </Button>
                  ) : null}
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid="ticket-revoke-btn"
                    onClick={() => void handleRevoke(selectedTicket.actionId)}
                    disabled={busy}
                  >
                    <Trash2 className="mr-1 size-3.5 text-destructive" />
                    Revoke Ticket
                  </Button>
                </div>
              ) : null}
            </div>
          ) : (
            <p className="text-xs text-muted-foreground">
              Select a ticket from the queue to inspect its binding and approval command.
            </p>
          )}
        </div>
      </div>

      <div className={`p-4 ${AF_SURFACE_CARD}`}>
        <h3 className="mb-3 text-sm font-semibold">Issue Channel ActionTicket</h3>
        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          <div className="flex flex-col gap-1">
            <Label htmlFor="ticket-record" className="text-xs">
              Paired Sender
            </Label>
            <select
              id="ticket-record"
              data-testid="ticket-record-select"
              value={recordId || activePairings[0]?.id || ""}
              onChange={(e) => setRecordId(e.target.value)}
              className="h-9 rounded-md border border-input bg-background px-2.5 text-xs"
            >
              {activePairings.length === 0 ? (
                <option value="">No active paired senders</option>
              ) : (
                activePairings.map((item) => (
                  <option key={item.id} value={item.id}>
                    {item.displayName} ({item.provider}:{item.senderId})
                  </option>
                ))
              )}
            </select>
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="ticket-channel" className="text-xs">
              Channel / Chat ID
            </Label>
            <Input
              id="ticket-channel"
              data-testid="ticket-channel-input"
              value={channelId}
              onChange={(e) => setChannelId(e.target.value)}
              placeholder="chat-1 / C01234"
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="ticket-op" className="text-xs">
              Operation
            </Label>
            <select
              id="ticket-op"
              data-testid="ticket-op-select"
              value={op}
              onChange={(e) => setOp(e.target.value as "approve" | "decide")}
              className="h-9 rounded-md border border-input bg-background px-2.5 text-xs"
            >
              <option value="approve">approve</option>
              <option value="decide">decide</option>
            </select>
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="ticket-project" className="text-xs">
              Project ID
            </Label>
            <Input
              id="ticket-project"
              data-testid="ticket-project-input"
              value={project}
              onChange={(e) => setProject(e.target.value)}
              placeholder="proj-core"
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="ticket-run" className="text-xs">
              Run ID
            </Label>
            <Input
              id="ticket-run"
              data-testid="ticket-run-input"
              value={run}
              onChange={(e) => setRun(e.target.value)}
              placeholder="run-101"
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="ticket-action-key" className="text-xs">
              Action Key
            </Label>
            <Input
              id="ticket-action-key"
              data-testid="ticket-action-key-input"
              value={actionKey}
              onChange={(e) => setActionKey(e.target.value)}
              placeholder="ak-approve-1"
            />
          </div>
        </div>

        <div className="mt-3 flex flex-wrap items-center justify-between gap-2">
          {op === "decide" ? (
            <div className="flex items-center gap-2">
              <Label htmlFor="ticket-choice-index" className="text-xs">
                Choice Index
              </Label>
              <Input
                id="ticket-choice-index"
                type="number"
                min={0}
                value={choiceIndex}
                onChange={(e) => setChoiceIndex(e.target.value)}
                className="w-24"
              />
            </div>
          ) : (
            <span className="text-xs text-muted-foreground">
              Issued tickets are single-use, sender-bound, and fail-closed on expiry.
            </span>
          )}
          <Button
            type="button"
            size="sm"
            data-testid="ticket-issue-submit"
            onClick={() => void handleIssue()}
            disabled={busy || activePairings.length === 0}
          >
            Issue ActionTicket
          </Button>
        </div>
      </div>
    </section>
  );
}
