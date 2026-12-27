import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link2, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { type MessageKey, useI18n } from "@/lib/i18n";
import {
  type BotChannelBinding,
  type BotChannelBindingMode,
  ConnectorApiError,
  deleteBotChannelBinding,
  type ExternalConnectorStatus,
  fetchBotChannelBindings,
  upsertBotChannelBinding,
} from "./channels-api";

export interface BotConnectorBindingsProps {
  readonly botId: string;
  readonly connectors: readonly ExternalConnectorStatus[];
}

const MODE_LABELS: Readonly<Record<BotChannelBindingMode, MessageKey>> = {
  read_only: "channels.binding.mode.readOnly",
  draft_only: "channels.binding.mode.draftOnly",
  owner_chat: "channels.binding.mode.ownerChat",
  send_with_approval: "channels.binding.mode.sendWithApproval",
};

function talkerKey(ownerOnlyChat: unknown): MessageKey {
  if (typeof ownerOnlyChat !== "boolean") return "channels.binding.unknown";
  return ownerOnlyChat ? "channels.binding.onlyMe" : "channels.binding.others";
}

export function BotConnectorBindings({ botId, connectors }: BotConnectorBindingsProps) {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const trimmedBotId = botId.trim();
  const [selectedConnectorId, setSelectedConnectorId] = useState("");
  const [mode, setMode] = useState<BotChannelBindingMode>("read_only");
  const [ownerOnlyChat, setOwnerOnlyChat] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ key: MessageKey } | { text: string } | null>(null);

  const queryKey = ["bot-channel-bindings", trimmedBotId];
  const bindingsQuery = useQuery({
    queryKey,
    queryFn: async ({ signal }) => {
      const res = await fetchBotChannelBindings(trimmedBotId, signal);
      return Array.isArray(res?.bindings) ? res.bindings : [];
    },
    enabled: trimmedBotId.length > 0,
    retry: false,
  });
  const bindings: readonly BotChannelBinding[] = bindingsQuery.data ?? [];
  const reload = async () => {
    await queryClient.cancelQueries({ queryKey });
    await queryClient.invalidateQueries({ queryKey });
  };

  if (selectedConnectorId === "" && connectors[0]) setSelectedConnectorId(connectors[0].id);
  const targetId = connectors.some((c) => c.id === selectedConnectorId) ? selectedConnectorId : "";

  const handleSave = async () => {
    if (!targetId) return;
    setError(null);
    setBusy(true);
    try {
      await upsertBotChannelBinding(trimmedBotId, targetId, {
        mode,
        ownerOnlyChat,
      });
      await reload();
    } catch (err) {
      if (err instanceof ConnectorApiError && err.code === "direct_api_owner_only_chat_required") {
        setError({ key: "channels.binding.error.directApi" });
      } else if (
        err instanceof ConnectorApiError &&
        err.code === "subscription_owner_only_required"
      ) {
        setError({ key: "channels.binding.error.subscription" });
      } else {
        setError(
          err instanceof Error ? { text: err.message } : { key: "channels.binding.error.save" },
        );
      }
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (connectorId: string) => {
    setError(null);
    setBusy(true);
    try {
      await deleteBotChannelBinding(trimmedBotId, connectorId);
      await reload();
    } catch {
      setError({ key: "channels.binding.error.delete" });
      await reload();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-testid="bot-connector-bindings"
      className="flex flex-col gap-3 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-4"
    >
      <div className="flex items-center gap-2">
        <Link2 className="size-4 text-muted-foreground" />
        <h3 className="text-sm font-semibold text-foreground">{t("channels.binding.title")}</h3>
      </div>

      {error ? (
        <p data-testid="binding-error-banner" className="text-xs text-[var(--failed)]">
          {"key" in error ? t(error.key) : error.text}
        </p>
      ) : null}

      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <div className="flex flex-col gap-1">
          <Label className="text-xs">{t("channels.binding.connector")}</Label>
          <select
            data-testid="binding-connector-select"
            value={targetId}
            onChange={(e) => setSelectedConnectorId(e.target.value)}
            className="h-8 rounded-md border border-[var(--line)] bg-[var(--sunk)] px-2 text-xs text-foreground"
          >
            {targetId === "" ? (
              <option value="">
                {t(
                  connectors.length === 0
                    ? "channels.binding.noConnector"
                    : "channels.binding.chooseConnector",
                )}
              </option>
            ) : null}
            {connectors.map((c) => (
              <option key={c.id} value={c.id}>
                {c.label} ({c.kind})
              </option>
            ))}
          </select>
        </div>
        <div className="flex flex-col gap-1">
          <Label className="text-xs">{t("channels.binding.scope")}</Label>
          <select
            data-testid="binding-mode-select"
            value={mode}
            onChange={(e) => setMode(e.target.value as BotChannelBindingMode)}
            className="h-8 rounded-md border border-[var(--line)] bg-[var(--sunk)] px-2 text-xs text-foreground"
          >
            {Object.entries(MODE_LABELS).map(([val, key]) => (
              <option key={val} value={val}>
                {t(key)}
              </option>
            ))}
          </select>
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2 sm:col-span-2">
          <label className="flex cursor-pointer items-center gap-1.5 text-xs text-foreground">
            <input
              type="checkbox"
              data-testid="binding-owner-only-toggle"
              checked={ownerOnlyChat}
              onChange={(e) => setOwnerOnlyChat(e.target.checked)}
            />
            <span>{t("channels.binding.ownerOnly")}</span>
          </label>
          <Button
            type="button"
            size="sm"
            data-testid="binding-save-btn"
            disabled={busy || targetId === ""}
            onClick={() => void handleSave()}
          >
            {t("channels.binding.connect")}
          </Button>
        </div>
      </div>

      {bindings.length > 0 ? (
        <div className="flex flex-col gap-1.5">
          {bindings.map((b) => (
            <div
              key={`${b.botId}:${b.connectorId}`}
              className="flex items-center justify-between rounded-[var(--r-md)] bg-[var(--sunk,var(--panel))] px-3 py-2 text-xs"
            >
              <span>
                <strong className="font-mono text-foreground">{b.connectorId}</strong> ·{" "}
                {t(MODE_LABELS[b.mode])} · {t(talkerKey(b.ownerOnlyChat))}
              </span>
              <Button
                type="button"
                size="icon-xs"
                variant="ghost"
                disabled={busy}
                onClick={() => void handleDelete(b.connectorId)}
              >
                <Trash2 className="size-3.5" />
              </Button>
            </div>
          ))}
        </div>
      ) : (
        <Input
          readOnly
          value={t("channels.binding.empty")}
          className="border-dashed text-xs text-muted-foreground"
        />
      )}
    </div>
  );
}
