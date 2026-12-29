import { Send, Ticket, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { AuthoritySummary, Badge, KeyValueList } from "@/components/ui/design-system";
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
  readonly gateBlocked?: boolean;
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
  gateBlocked = false,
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
    if (gateBlocked) return;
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
    if (gateBlocked) return;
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
    if (gateBlocked) return;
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
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3.5 py-2.5 text-xs font-medium text-[var(--failed)]"
          data-testid="tickets-error-banner"
        >
          {error}
        </div>
      ) : null}
      {notice ? (
        <div
          className="rounded-lg border border-[color-mix(in_oklch,var(--done)_40%,transparent)] bg-[color-mix(in_oklch,var(--done)_10%,transparent)] px-3.5 py-2.5 text-xs font-medium text-[var(--done)]"
          data-testid="tickets-notice-banner"
        >
          {notice}
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
        <div className="card flex flex-col gap-3 p-4">
          <div className="flex items-center gap-2">
            <Ticket className="size-4 text-fg4" />
            <h2 className="t-ui font-semibold text-fg">ActionTicket Queue ({tickets.length})</h2>
          </div>
          {tickets.length === 0 ? (
            <p className="text-xs text-fg3" data-testid="tickets-empty">
              No active channel ActionTickets in the queue.
            </p>
          ) : (
            <div className="lst">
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
                    style={{ gridTemplateColumns: "minmax(0, 1fr)" }}
                    className={cn(
                      "lrow w-full border-0 text-left text-xs transition-colors",
                      isSelected ? "bg-s2" : "bg-transparent hover:bg-s2/65",
                    )}
                  >
                    <div className="flex flex-col gap-1">
                      <div className="flex items-center justify-between gap-2">
                        <code className="font-mono text-2xs font-semibold text-fg">
                          {ticket.actionId}
                        </code>
                        <Badge
                          tone={isConsumed ? "idle" : "needs"}
                          icon={isConsumed ? "check" : "needs"}
                        >
                          {isConsumed ? "Consumed" : "Pending"}
                        </Badge>
                      </div>
                      <span className="font-mono text-2xs text-fg3">
                        {ticket.provider} · {ticket.project}/{ticket.run} · {ticket.op}
                      </span>
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <div className="card flex flex-col gap-3 p-4">
          <h3 className="t-ui font-semibold text-fg">Ticket Inspection</h3>
          {selectedTicket ? (
            <div className="flex flex-col gap-3 text-xs" data-testid="ticket-detail-panel">
              <AuthoritySummary heading="Nara verified ticket · CAS single-use">
                <KeyValueList
                  items={[
                    { label: "Action ID", value: selectedTicket.actionId },
                    { label: "Operation", value: selectedTicket.op },
                    {
                      label: "Provider / Channel",
                      value: `${selectedTicket.provider}:${selectedTicket.channelId}`,
                    },
                    {
                      label: "Project / Run",
                      value: `${selectedTicket.project} / ${selectedTicket.run}`,
                    },
                    { label: "Action Key", value: selectedTicket.actionKey },
                    {
                      label: "Channel Command",
                      value: (
                        <code
                          className="cmd inline-block"
                          data-testid="ticket-detail-command"
                        >{`/approve ${selectedTicket.actionId}`}</code>
                      ),
                    },
                    { label: "Expires", value: selectedTicket.expiresAt },
                    {
                      label: "Consumed",
                      value: selectedTicket.consumedAt ?? "Not yet consumed",
                    },
                  ]}
                />
              </AuthoritySummary>

              {selectedTicket.consumedAt === null ? (
                <div className="flex flex-wrap gap-2">
                  {MESSENGER_SET.has(selectedTicket.provider) &&
                  configuredProviders.has(selectedTicket.provider as MessengerProvider) ? (
                    <Button
                      type="button"
                      size="sm"
                      data-testid="ticket-deliver-card-btn"
                      onClick={() => void handleDeliver(selectedTicket)}
                      disabled={busy || gateBlocked}
                      className="border-0 bg-action text-action-ink hover:opacity-90"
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
                    disabled={busy || gateBlocked}
                  >
                    <Trash2 className="mr-1 size-3.5 text-[var(--failed)]" />
                    Revoke Ticket
                  </Button>
                </div>
              ) : null}
            </div>
          ) : (
            <p className="text-xs text-fg3">
              Select a ticket from the queue to inspect its binding and approval command.
            </p>
          )}
        </div>
      </div>

      <div className="card p-4">
        <h3 className="t-ui mb-3 font-semibold text-fg">Issue Channel ActionTicket</h3>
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
            disabled={busy || gateBlocked || activePairings.length === 0}
          >
            Issue ActionTicket
          </Button>
        </div>
      </div>
    </section>
  );
}
