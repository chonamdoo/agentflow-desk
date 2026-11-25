import { KeyRound, Plus, ShieldCheck, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";
import {
  CHANNEL_SCOPES,
  type ChannelProvider,
  type ChannelScope,
  type PairedChannelRecord,
  type PendingPairingRequest,
} from "./channels-api";

export interface PairingsPanelProps {
  readonly pairings: readonly PairedChannelRecord[];
  readonly pending: readonly PendingPairingRequest[];
  readonly onRequestPairing: (input: {
    provider: ChannelProvider;
    senderId: string;
    displayName: string;
    requestedScopes: ChannelScope[];
    allowedProjects?: string[];
  }) => Promise<void>;
  readonly onConfirmPairing: (input: {
    pairingId: string;
    confirmationCode: string;
    confirmedHuman: true;
  }) => Promise<{ token: string; record: PairedChannelRecord }>;
  readonly onRevokePairing: (id: string) => Promise<void>;
}

const PROVIDERS: readonly ChannelProvider[] = [
  "telegram",
  "slack",
  "discord",
  "whatsapp",
  "matrix",
  "webhook",
];

export function PairingsPanel({
  pairings,
  pending,
  onRequestPairing,
  onConfirmPairing,
  onRevokePairing,
}: PairingsPanelProps) {
  const [provider, setProvider] = useState<ChannelProvider>("telegram");
  const [senderId, setSenderId] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [selectedScopes, setSelectedScopes] = useState<ChannelScope[]>(["board:read"]);
  const [projectsCsv, setProjectsCsv] = useState("");
  const [confirmCodes, setConfirmCodes] = useState<Record<string, string>>({});
  const [issuedToken, setIssuedToken] = useState<{ token: string; displayName: string } | null>(
    null,
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const toggleScope = (scope: ChannelScope) => {
    setSelectedScopes((prev) =>
      prev.includes(scope) ? prev.filter((item) => item !== scope) : [...prev, scope],
    );
  };

  const handleRequest = async () => {
    if (!senderId.trim() || !displayName.trim() || selectedScopes.length === 0) {
      setError("Provider, sender ID, display name, and at least one scope are required");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const allowedProjects = projectsCsv
        .split(",")
        .map((item) => item.trim())
        .filter(Boolean);
      await onRequestPairing({
        provider,
        senderId: senderId.trim(),
        displayName: displayName.trim(),
        requestedScopes: selectedScopes,
        ...(allowedProjects.length > 0 ? { allowedProjects } : {}),
      });
      setSenderId("");
      setDisplayName("");
      setProjectsCsv("");
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to create pairing request");
    } finally {
      setBusy(false);
    }
  };

  const handleConfirm = async (pairingId: string) => {
    const code = (confirmCodes[pairingId] ?? "").trim();
    if (!code) {
      setError("Enter the 8-character out-of-band confirmation code");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const result = await onConfirmPairing({
        pairingId,
        confirmationCode: code,
        confirmedHuman: true,
      });
      setIssuedToken({ token: result.token, displayName: result.record.displayName });
      setConfirmCodes((prev) => {
        const next = { ...prev };
        delete next[pairingId];
        return next;
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : "Pairing confirmation failed");
    } finally {
      setBusy(false);
    }
  };

  const handleRevoke = async (id: string) => {
    setError(null);
    setBusy(true);
    try {
      await onRevokePairing(id);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to revoke pairing");
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="flex flex-col gap-4" data-testid="channels-pairings-section">
      {error ? (
        <div
          className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
          data-testid="pairings-error-banner"
        >
          {error}
        </div>
      ) : null}

      {issuedToken ? (
        <div
          className="flex flex-col gap-2 rounded-md border border-emerald-500/40 bg-emerald-500/10 p-3 text-xs"
          data-testid="pairing-issued-token-banner"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="font-medium text-emerald-700 dark:text-emerald-300">
              Channel paired for {issuedToken.displayName} — copy this token now (shown once)
            </span>
            <Button type="button" size="xs" variant="ghost" onClick={() => setIssuedToken(null)}>
              Dismiss
            </Button>
          </div>
          <code
            className="break-all rounded bg-background/80 px-2 py-1 font-mono text-[11px]"
            data-testid="pairing-issued-token-value"
          >
            {issuedToken.token}
          </code>
        </div>
      ) : null}

      <div className="rounded-lg border border-border bg-card p-4">
        <div className="mb-3 flex items-center gap-2">
          <Plus className="size-4 text-muted-foreground" />
          <h2 className="text-sm font-semibold">Request Channel Pairing</h2>
        </div>
        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          <div className="flex flex-col gap-1">
            <Label htmlFor="pair-provider" className="text-xs">
              Provider
            </Label>
            <select
              id="pair-provider"
              data-testid="pairing-provider-select"
              value={provider}
              onChange={(e) => setProvider(e.target.value as ChannelProvider)}
              className="h-9 rounded-md border border-input bg-background px-2.5 text-xs"
            >
              {PROVIDERS.map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="pair-sender" className="text-xs">
              Sender ID
            </Label>
            <Input
              id="pair-sender"
              data-testid="pairing-sender-input"
              value={senderId}
              onChange={(e) => setSenderId(e.target.value)}
              placeholder="tg_user_42 / U012345 / 15551234567"
            />
          </div>
          <div className="flex flex-col gap-1">
            <Label htmlFor="pair-display-name" className="text-xs">
              Display Name
            </Label>
            <Input
              id="pair-display-name"
              data-testid="pairing-display-name-input"
              value={displayName}
              onChange={(e) => setDisplayName(e.target.value)}
              placeholder="Operator Phone"
            />
          </div>
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <span className="text-xs text-muted-foreground">Allowed scopes:</span>
          {CHANNEL_SCOPES.map((scope) => {
            const active = selectedScopes.includes(scope);
            return (
              <button
                key={scope}
                type="button"
                data-testid={`pairing-scope-${scope}`}
                onClick={() => toggleScope(scope)}
                className={cn(
                  "rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors",
                  active
                    ? "border-primary bg-primary/15 text-primary"
                    : "border-border text-muted-foreground hover:text-foreground",
                )}
              >
                {scope}
              </button>
            );
          })}
        </div>

        <div className="mt-3 flex flex-col gap-2 sm:flex-row sm:items-end">
          <div className="flex flex-1 flex-col gap-1">
            <Label htmlFor="pair-projects" className="text-xs">
              Allowed Projects (optional, comma-separated)
            </Label>
            <Input
              id="pair-projects"
              data-testid="pairing-projects-input"
              value={projectsCsv}
              onChange={(e) => setProjectsCsv(e.target.value)}
              placeholder="proj-core, proj-web"
            />
          </div>
          <Button
            type="button"
            size="sm"
            data-testid="pairing-request-submit"
            onClick={() => void handleRequest()}
            disabled={busy}
          >
            Create Pairing Request
          </Button>
        </div>
      </div>

      {pending.length > 0 ? (
        <div className="rounded-lg border border-amber-500/30 bg-amber-500/[0.04] p-4">
          <div className="mb-2 flex items-center gap-2">
            <KeyRound className="size-4 text-amber-500" />
            <h3 className="text-sm font-semibold">
              Pending Local Confirmations ({pending.length})
            </h3>
          </div>
          <div className="flex flex-col gap-2">
            {pending.map((item) => (
              <div
                key={item.pairingId}
                data-testid={`pending-pairing-${item.pairingId}`}
                className="flex flex-col gap-2 rounded-md border border-border bg-card p-3 sm:flex-row sm:items-center sm:justify-between"
              >
                <div className="flex flex-col gap-0.5 text-xs">
                  <span className="font-medium">
                    {item.displayName} ({item.provider}:{item.senderId})
                  </span>
                  <span className="text-muted-foreground">
                    Scopes: {item.requestedScopes.join(", ")} · Expires {item.expiresAt}
                  </span>
                </div>
                <div className="flex items-center gap-2">
                  <Input
                    data-testid={`confirm-code-input-${item.pairingId}`}
                    value={confirmCodes[item.pairingId] ?? ""}
                    onChange={(e) =>
                      setConfirmCodes((prev) => ({ ...prev, [item.pairingId]: e.target.value }))
                    }
                    placeholder="8-char code"
                    className="w-32 font-mono text-xs"
                  />
                  <Button
                    type="button"
                    size="sm"
                    data-testid={`confirm-pairing-btn-${item.pairingId}`}
                    onClick={() => void handleConfirm(item.pairingId)}
                    disabled={busy}
                  >
                    <ShieldCheck className="mr-1 size-3.5" />
                    Confirm Locally
                  </Button>
                </div>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      <div className="rounded-lg border border-border bg-card p-4">
        <h3 className="mb-3 text-sm font-semibold">Paired Channels ({pairings.length})</h3>
        {pairings.length === 0 ? (
          <p className="text-xs text-muted-foreground" data-testid="pairings-empty">
            No paired channels yet. Create a pairing request above and confirm it locally.
          </p>
        ) : (
          <div className="flex flex-col gap-2">
            {pairings.map((record) => {
              const isRevoked = record.revokedAt !== null;
              return (
                <div
                  key={record.id}
                  data-testid={`paired-record-${record.id}`}
                  className="flex flex-col gap-2 rounded-md border border-border p-3 sm:flex-row sm:items-center sm:justify-between"
                >
                  <div className="flex flex-col gap-0.5 text-xs">
                    <div className="flex items-center gap-2">
                      <span className="font-medium">{record.displayName}</span>
                      <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-[11px]">
                        {record.provider}:{record.senderId}
                      </span>
                      <span
                        className={cn(
                          "rounded-full px-2 py-0.5 text-[10px] font-medium",
                          isRevoked
                            ? "bg-destructive/15 text-destructive"
                            : "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400",
                        )}
                      >
                        {isRevoked ? "Revoked" : "Active"}
                      </span>
                    </div>
                    <span className="text-muted-foreground">
                      Scopes: {record.scopes.join(", ")}
                      {record.allowedProjects
                        ? ` · Projects: ${record.allowedProjects.join(", ")}`
                        : " · All projects"}
                    </span>
                    <span className="text-[11px] text-muted-foreground">
                      Expires {record.expiresAt}
                    </span>
                  </div>
                  {!isRevoked ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`revoke-pairing-btn-${record.id}`}
                      onClick={() => void handleRevoke(record.id)}
                      disabled={busy}
                    >
                      <Trash2 className="mr-1 size-3.5 text-destructive" />
                      Revoke
                    </Button>
                  ) : null}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </section>
  );
}
