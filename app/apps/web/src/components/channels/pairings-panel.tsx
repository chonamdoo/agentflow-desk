import { KeyRound, Plus, ShieldCheck, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Badge, Chip, FilterChip } from "@/components/ui/design-system";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useI18n } from "@/lib/i18n";
import {
  CHANNEL_SCOPES,
  type ChannelProvider,
  type ChannelScope,
  type PairedChannelRecord,
  type PendingPairingRequest,
} from "./channels-api";

export interface PairingsPanelProps {
  readonly gateBlocked?: boolean;
  readonly pairings: readonly PairedChannelRecord[];
  readonly pending: readonly PendingPairingRequest[];
  readonly onRequestPairing: (input: {
    provider: ChannelProvider;
    senderId: string;
    displayName: string;
    requestedScopes: ChannelScope[];
    allowedProjects?: string[];
  }) => Promise<{ pending: PendingPairingRequest; confirmationCode?: string }>;
  readonly onConfirmPairing: (input: {
    pairingId: string;
    confirmationCode: string;
    confirmedHuman: true;
    isOwner?: boolean;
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
  gateBlocked = false,
  pairings,
  pending,
  onRequestPairing,
  onConfirmPairing,
  onRevokePairing,
}: PairingsPanelProps) {
  const { t } = useI18n();
  const [provider, setProvider] = useState<ChannelProvider>("telegram");
  const [senderId, setSenderId] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [selectedScopes, setSelectedScopes] = useState<ChannelScope[]>(["board:read"]);
  const [projectsCsv, setProjectsCsv] = useState("");
  const [confirmCodes, setConfirmCodes] = useState<Record<string, string>>({});
  const [confirmOwners, setConfirmOwners] = useState<Record<string, boolean>>({});
  const [issuedCodes, setIssuedCodes] = useState<
    Record<string, { displayName: string; code: string }>
  >({});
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
    if (gateBlocked) return;
    if (!senderId.trim() || !displayName.trim() || selectedScopes.length === 0) {
      setError(t("channels.pairings.errorRequired"));
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const allowedProjects = projectsCsv
        .split(",")
        .map((item) => item.trim())
        .filter(Boolean);
      const created = await onRequestPairing({
        provider,
        senderId: senderId.trim(),
        displayName: displayName.trim(),
        requestedScopes: selectedScopes,
        ...(allowedProjects.length > 0 ? { allowedProjects } : {}),
      });
      const confirmationCode = created.confirmationCode;
      if (confirmationCode) {
        setIssuedCodes((prev) => ({
          ...prev,
          [created.pending.pairingId]: {
            displayName: created.pending.displayName,
            code: confirmationCode,
          },
        }));
      }
      setSenderId("");
      setDisplayName("");
      setProjectsCsv("");
    } catch (err) {
      setError(err instanceof Error ? err.message : t("channels.pairings.errorCreate"));
    } finally {
      setBusy(false);
    }
  };

  const handleConfirm = async (pairingId: string) => {
    if (gateBlocked) return;
    const code = (confirmCodes[pairingId] ?? "").trim();
    if (!code) {
      setError(t("channels.pairings.errorCodeRequired"));
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const result = await onConfirmPairing({
        pairingId,
        confirmationCode: code,
        confirmedHuman: true,
        isOwner: confirmOwners[pairingId] === true,
      });
      setIssuedToken({ token: result.token, displayName: result.record.displayName });
      setConfirmCodes((prev) => {
        const next = { ...prev };
        delete next[pairingId];
        return next;
      });
      setConfirmOwners((prev) => {
        const next = { ...prev };
        delete next[pairingId];
        return next;
      });
      setIssuedCodes((prev) => {
        if (!(pairingId in prev)) return prev;
        const next = { ...prev };
        delete next[pairingId];
        return next;
      });
    } catch (err) {
      setError(err instanceof Error ? err.message : t("channels.pairings.errorConfirm"));
    } finally {
      setBusy(false);
    }
  };

  const handleRevoke = async (id: string) => {
    if (gateBlocked) return;
    setError(null);
    setBusy(true);
    try {
      await onRevokePairing(id);
    } catch (err) {
      setError(err instanceof Error ? err.message : t("channels.pairings.errorRevoke"));
    } finally {
      setBusy(false);
    }
  };

  const visibleIssuedCodes = Object.entries(issuedCodes).filter(([pairingId]) =>
    pending.some((item) => item.pairingId === pairingId),
  );

  return (
    <section className="flex flex-col gap-4" data-testid="channels-pairings-section">
      {error ? (
        <div
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3.5 py-2.5 text-xs font-medium text-[var(--failed)]"
          data-testid="pairings-error-banner"
        >
          {error}
        </div>
      ) : null}

      {visibleIssuedCodes.map(([pairingId, entry]) => (
        <div
          key={pairingId}
          role="status"
          className="flex flex-col gap-2 rounded-lg border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,transparent)] p-3.5 text-xs"
          data-testid="pairing-confirmation-code-banner"
        >
          <div className="flex items-start justify-between gap-2">
            <span className="min-w-0 flex-1 font-semibold text-[var(--needs)]">
              {t("channels.pairing.codeOnce", { name: entry.displayName })}
            </span>
            <Button
              type="button"
              size="xs"
              variant="ghost"
              data-testid={`pairing-confirmation-code-dismiss-${pairingId}`}
              onClick={() =>
                setIssuedCodes((prev) => {
                  const next = { ...prev };
                  delete next[pairingId];
                  return next;
                })
              }
            >
              {t("channels.pairing.dismissCode")}
            </Button>
          </div>
          <code
            className="term break-all px-2.5 py-1.5 text-2xs"
            data-testid={`pairing-confirmation-code-value-${pairingId}`}
          >
            {entry.code}
          </code>
        </div>
      ))}

      {issuedToken ? (
        <div
          className="flex flex-col gap-2 rounded-lg border border-[color-mix(in_oklch,var(--done)_40%,transparent)] bg-[color-mix(in_oklch,var(--done)_10%,transparent)] p-3.5 text-xs"
          data-testid="pairing-issued-token-banner"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="font-semibold text-[var(--done)]">
              {t("channels.pairings.issuedBanner", { name: issuedToken.displayName })}
            </span>
            <Button type="button" size="xs" variant="ghost" onClick={() => setIssuedToken(null)}>
              {t("update.dismiss")}
            </Button>
          </div>
          <code
            className="term break-all px-2.5 py-1.5 text-2xs"
            data-testid="pairing-issued-token-value"
          >
            {issuedToken.token}
          </code>
        </div>
      ) : null}

      <div className="card p-4">
        <div className="mb-3 flex items-center gap-2">
          <Plus className="size-4 text-fg4" />
          <h2 className="t-ui font-semibold text-fg">{t("channels.pairings.requestTitle")}</h2>
        </div>
        <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
          <div className="flex flex-col gap-1">
            <Label htmlFor="pair-provider" className="text-xs">
              {t("channels.pairings.provider")}
            </Label>
            <select
              id="pair-provider"
              data-testid="pairing-provider-select"
              value={provider}
              onChange={(e) => setProvider(e.target.value as ChannelProvider)}
              className="in h-9 px-2.5 text-xs"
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
              {t("channels.pairings.senderId")}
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
              {t("channels.pairings.displayName")}
            </Label>
            <Input
              id="pair-display-name"
              data-testid="pairing-display-name-input"
              value={displayName}
              onChange={(e) => setDisplayName(e.target.value)}
              placeholder={t("channels.pairings.displayNamePlaceholder")}
            />
          </div>
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <span className="text-xs text-fg3">{t("channels.pairings.allowedScopes")}</span>
          {CHANNEL_SCOPES.map((scope) => {
            const active = selectedScopes.includes(scope);
            return (
              <FilterChip
                key={scope}
                pressed={active}
                data-testid={`pairing-scope-${scope}`}
                onClick={() => toggleScope(scope)}
              >
                {scope}
              </FilterChip>
            );
          })}
        </div>

        <div className="mt-3 flex flex-col gap-2 sm:flex-row sm:items-end">
          <div className="flex flex-1 flex-col gap-1">
            <Label htmlFor="pair-projects" className="text-xs">
              {t("channels.pairings.allowedProjects")}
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
            disabled={busy || gateBlocked}
            className="border-0 bg-action text-action-ink hover:opacity-90"
          >
            {t("channels.pairings.createRequest")}
          </Button>
        </div>
      </div>

      {pending.length > 0 ? (
        <div className="card border-[color-mix(in_oklch,var(--needs)_38%,transparent)] bg-[color-mix(in_oklch,var(--needs)_8%,var(--s1))] p-4">
          <div className="mb-2.5 flex items-center gap-2">
            <KeyRound className="size-4 text-[var(--needs)]" />
            <h3 className="t-ui font-semibold text-fg">
              {t("channels.pairings.pendingTitle", { count: pending.length })}
            </h3>
          </div>
          <div className="lst">
            {pending.map((item) => (
              <div
                key={item.pairingId}
                data-testid={`pending-pairing-${item.pairingId}`}
                className="lrow flex flex-col items-stretch gap-3 text-xs sm:flex-row sm:items-center sm:justify-between"
              >
                <div className="flex min-w-0 flex-col gap-0.5">
                  <span className="font-semibold text-fg">
                    {item.displayName} ({item.provider}:{item.senderId})
                  </span>
                  <span className="font-mono text-2xs text-fg3">
                    {t("channels.pairings.pendingMeta", {
                      scopes: item.requestedScopes.join(", "),
                      expiresAt: item.expiresAt,
                    })}
                  </span>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <Input
                    data-testid={`confirm-code-input-${item.pairingId}`}
                    value={confirmCodes[item.pairingId] ?? ""}
                    onChange={(e) =>
                      setConfirmCodes((prev) => ({ ...prev, [item.pairingId]: e.target.value }))
                    }
                    placeholder={t("channels.pairings.codePlaceholder")}
                    className="w-32 font-mono text-xs"
                  />
                  <label className="flex cursor-pointer items-center gap-1.5 text-xs text-fg">
                    <input
                      type="checkbox"
                      data-testid={`confirm-owner-toggle-${item.pairingId}`}
                      checked={confirmOwners[item.pairingId] === true}
                      onChange={(e) =>
                        setConfirmOwners((prev) => ({
                          ...prev,
                          [item.pairingId]: e.target.checked,
                        }))
                      }
                    />
                    <span>{t("channels.pairings.approveAsOwner")}</span>
                  </label>
                  <Button
                    type="button"
                    size="sm"
                    data-testid={`confirm-pairing-btn-${item.pairingId}`}
                    onClick={() => void handleConfirm(item.pairingId)}
                    disabled={busy || gateBlocked}
                    className="border-0 bg-action text-action-ink hover:opacity-90"
                  >
                    <ShieldCheck className="mr-1 size-3.5" />
                    {t("channels.pairings.confirmLocally")}
                  </Button>
                </div>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      <div className="card p-4">
        <h3 className="t-ui mb-3 font-semibold text-fg">
          {t("channels.pairings.pairedTitle", { count: pairings.length })}
        </h3>
        {pairings.length === 0 ? (
          <p className="text-xs text-fg3" data-testid="pairings-empty">
            {t("channels.pairings.empty")}
          </p>
        ) : (
          <div className="lst">
            {pairings.map((record) => {
              const isRevoked = record.revokedAt !== null;
              return (
                <div
                  key={record.id}
                  data-testid={`paired-record-${record.id}`}
                  style={{ gridTemplateColumns: "minmax(0, 1fr) auto" }}
                  className="lrow text-xs"
                >
                  <div className="flex min-w-0 flex-col gap-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-semibold text-fg">{record.displayName}</span>
                      <Chip className="px-2 py-0.5 font-mono text-3xs">
                        {record.provider}:{record.senderId}
                      </Chip>
                      <Badge
                        tone={isRevoked ? "failed" : "done"}
                        icon={isRevoked ? "blocked" : "check"}
                      >
                        {t(
                          isRevoked
                            ? "channels.pairings.statusRevoked"
                            : "channels.pairings.statusActive",
                        )}
                      </Badge>
                      {record.isOwner === true ? (
                        <Badge tone="done" icon="check">
                          {t("channels.pairings.ownerBadge")}
                        </Badge>
                      ) : null}
                    </div>
                    <span className="text-fg3">
                      {t("channels.pairings.scopesLabel", { scopes: record.scopes.join(", ") })}
                      {record.allowedProjects
                        ? t("channels.pairings.projectsLabel", {
                            projects: record.allowedProjects.join(", "),
                          })
                        : t("channels.pairings.allProjects")}
                    </span>
                    <span className="font-mono text-3xs text-fg4">
                      {t("channels.pairings.expires", { expiresAt: record.expiresAt })}
                    </span>
                  </div>
                  {!isRevoked ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid={`revoke-pairing-btn-${record.id}`}
                      onClick={() => void handleRevoke(record.id)}
                      disabled={busy || gateBlocked}
                    >
                      <Trash2 className="mr-1 size-3.5 text-[var(--failed)]" />
                      {t("channels.pairings.revoke")}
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
