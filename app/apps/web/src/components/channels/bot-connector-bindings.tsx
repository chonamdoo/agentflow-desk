import { Link2, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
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

const MODE_LABELS: Readonly<Record<BotChannelBindingMode, string>> = {
  read_only: "읽기 전용",
  draft_only: "초안 작성 전용",
  owner_chat: "소유자 전용 대화",
  send_with_approval: "승인 후 외부 전송",
};

export function BotConnectorBindings({ botId, connectors }: BotConnectorBindingsProps) {
  const [bindings, setBindings] = useState<BotChannelBinding[]>([]);
  const [selectedConnectorId, setSelectedConnectorId] = useState("");
  const [mode, setMode] = useState<BotChannelBindingMode>("read_only");
  const [ownerOnlyChat, setOwnerOnlyChat] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    if (!botId.trim()) return;
    try {
      const res = await fetchBotChannelBindings(botId.trim());
      setBindings(Array.isArray(res?.bindings) ? res.bindings : []);
    } catch (err) {
      console.warn("Failed to load bot channel bindings", err);
    }
  }, [botId]);

  useEffect(() => {
    void reload();
  }, [reload]);

  const handleSave = async () => {
    const targetId = selectedConnectorId.trim() || connectors[0]?.id || "";
    if (!targetId) return;
    setError(null);
    setBusy(true);
    try {
      await upsertBotChannelBinding(botId.trim(), targetId, {
        mode,
        ownerOnlyChat,
      });
      await reload();
    } catch (err) {
      if (err instanceof ConnectorApiError && err.code === "direct_api_owner_only_chat_required") {
        setError("직접 API를 쓰는 봇은 소유자 전용 대화를 끌 수 없습니다.");
      } else if (
        err instanceof ConnectorApiError &&
        err.code === "subscription_owner_only_required"
      ) {
        setError("구독 로그인을 쓰는 봇은 소유자 전용 대화를 끌 수 없습니다.");
      } else {
        setError(err instanceof Error ? err.message : "바인딩 저장에 실패했습니다.");
      }
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (connectorId: string) => {
    setBusy(true);
    try {
      await deleteBotChannelBinding(botId.trim(), connectorId);
      await reload();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      data-testid="bot-connector-bindings"
      className="flex flex-col gap-3 rounded-[16px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-4"
    >
      <div className="flex items-center gap-2">
        <Link2 className="size-4 text-muted-foreground" />
        <h3 className="text-sm font-semibold text-foreground">봇별 채널 · 계정 연결</h3>
      </div>

      {error ? (
        <p data-testid="binding-error-banner" className="text-xs text-[var(--failed)]">
          {error}
        </p>
      ) : null}

      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        <div className="flex flex-col gap-1">
          <Label className="text-xs">커넥터</Label>
          <select
            data-testid="binding-connector-select"
            value={selectedConnectorId || connectors[0]?.id || ""}
            onChange={(e) => setSelectedConnectorId(e.target.value)}
            className="h-8 rounded-md border border-[var(--line)] bg-[var(--sunk)] px-2 text-xs text-foreground"
          >
            {connectors.length === 0 ? <option value="">연결된 커넥터 없음</option> : null}
            {connectors.map((c) => (
              <option key={c.id} value={c.id}>
                {c.label} ({c.kind})
              </option>
            ))}
          </select>
        </div>
        <div className="flex flex-col gap-1">
          <Label className="text-xs">허용 범위</Label>
          <select
            data-testid="binding-mode-select"
            value={mode}
            onChange={(e) => setMode(e.target.value as BotChannelBindingMode)}
            className="h-8 rounded-md border border-[var(--line)] bg-[var(--sunk)] px-2 text-xs text-foreground"
          >
            {Object.entries(MODE_LABELS).map(([val, label]) => (
              <option key={val} value={val}>
                {label}
              </option>
            ))}
          </select>
        </div>
        <div className="flex items-end gap-2">
          <label className="flex cursor-pointer items-center gap-1.5 text-xs text-foreground">
            <input
              type="checkbox"
              data-testid="binding-owner-only-toggle"
              checked={ownerOnlyChat}
              onChange={(e) => setOwnerOnlyChat(e.target.checked)}
            />
            <span>소유자 전용 대화 채널</span>
          </label>
          <Button
            type="button"
            size="sm"
            data-testid="binding-save-btn"
            disabled={busy || connectors.length === 0}
            onClick={() => void handleSave()}
          >
            연결
          </Button>
        </div>
      </div>

      {bindings.length > 0 ? (
        <div className="flex flex-col gap-1.5">
          {bindings.map((b) => (
            <div
              key={`${b.botId}:${b.connectorId}`}
              className="flex items-center justify-between rounded-[10px] bg-[var(--sunk,var(--panel))] px-3 py-2 text-xs"
            >
              <span>
                <strong className="font-mono text-foreground">{b.connectorId}</strong> ·{" "}
                {MODE_LABELS[b.mode]} {b.ownerOnlyChat ? "· 소유자 전용" : ""}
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
          value="이 봇에 연결된 채널이 없습니다."
          className="border-dashed text-xs text-muted-foreground"
        />
      )}
    </div>
  );
}
