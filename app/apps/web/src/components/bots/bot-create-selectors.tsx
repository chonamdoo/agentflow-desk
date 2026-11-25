import type { BotCreateOptions, BotExecHost } from "@codeden/contracts";
import { useState } from "react";
import { AF_BTN_SECONDARY, AF_INPUT_CLASS } from "./bot-design-tokens";
import { registerBotExecHost } from "./bot-templates-api";

export interface BotCreateSelectorsProps {
  readonly hosts: readonly BotExecHost[];
  readonly selectedHostId: string;
  readonly onSelectHostId: (hostId: string) => void;
  readonly onHostRegistered?: (host: BotExecHost) => void;
  readonly agents: BotCreateOptions["agents"];
  readonly selectedAgentHarness: string;
  readonly onSelectAgentHarness: (harness: string) => void;
}

export function BotCreateSelectors({
  hosts,
  selectedHostId,
  onSelectHostId,
  onHostRegistered,
  agents,
  selectedAgentHarness,
  onSelectAgentHarness,
}: BotCreateSelectorsProps) {
  const [addingHost, setAddingHost] = useState(false);
  const [hostLabel, setHostLabel] = useState("");
  const [hostAddress, setHostAddress] = useState("");
  const [hostKind, setHostKind] = useState<"ssh" | "remote_agentflow">("remote_agentflow");
  const [hostBusy, setHostBusy] = useState(false);
  const [hostError, setHostError] = useState<string | null>(null);

  const handleRegisterHost = async () => {
    if (!hostLabel.trim() || hostBusy) return;
    setHostBusy(true);
    setHostError(null);
    try {
      const created = await registerBotExecHost({
        kind: hostKind,
        label: hostLabel.trim(),
        ...(hostAddress.trim() ? { address: hostAddress.trim() } : {}),
      });
      onHostRegistered?.(created);
      setHostLabel("");
      setHostAddress("");
      setAddingHost(false);
    } catch (err) {
      setHostError(err instanceof Error ? err.message : "호스트 등록에 실패했습니다.");
    } finally {
      setHostBusy(false);
    }
  };

  return (
    <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
      <div className="flex flex-col gap-1">
        <div className="flex items-center justify-between gap-2">
          <span className="font-semibold text-muted-foreground">컴퓨터</span>
          <button
            type="button"
            data-testid="add-exec-host-toggle"
            onClick={() => setAddingHost((v) => !v)}
            className="text-[11px] font-medium text-[var(--accent)] hover:underline"
          >
            + 호스트 추가
          </button>
        </div>
        <select
          aria-label="실행 컴퓨터"
          data-testid="bot-exec-host-select"
          value={selectedHostId}
          onChange={(e) => onSelectHostId(e.target.value)}
          className={AF_INPUT_CLASS}
        >
          {hosts.map((host) => (
            <option key={host.hostId} value={host.hostId} disabled={!host.selectable}>
              {host.label}
              {host.state === "server_required" ? " (AgentFlow 서버 필요)" : ""}
              {host.state === "unreachable" ? " (연결 불가)" : ""}
            </option>
          ))}
        </select>
        {addingHost ? (
          <div className="mt-1 flex flex-col gap-1.5 rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2">
            <select
              aria-label="호스트 종류"
              value={hostKind}
              onChange={(e) => setHostKind(e.target.value as "ssh" | "remote_agentflow")}
              className={AF_INPUT_CLASS}
            >
              <option value="remote_agentflow">원격 AgentFlow 서버</option>
              <option value="ssh">원격 SSH 호스트</option>
            </select>
            <input
              type="text"
              aria-label="호스트 이름"
              value={hostLabel}
              onChange={(e) => setHostLabel(e.target.value)}
              placeholder="예: 팀 빌드 서버"
              className={AF_INPUT_CLASS}
            />
            <input
              type="text"
              aria-label="호스트 주소"
              value={hostAddress}
              onChange={(e) => setHostAddress(e.target.value)}
              placeholder="예: build.internal:4040"
              className={AF_INPUT_CLASS}
            />
            {hostError ? (
              <p className="text-[10px] text-[var(--failed,var(--status-failed))]">{hostError}</p>
            ) : null}
            <div className="flex justify-end gap-1.5">
              <button
                type="button"
                disabled={hostBusy || !hostLabel.trim()}
                onClick={() => {
                  void handleRegisterHost();
                }}
                className={`${AF_BTN_SECONDARY} px-2 py-1 text-[10px]`}
              >
                {hostBusy ? "저장 중..." : "등록"}
              </button>
            </div>
          </div>
        ) : null}
      </div>

      <label className="flex flex-col gap-1">
        <span className="font-semibold text-muted-foreground">에이전트</span>
        <select
          aria-label="에이전트"
          data-testid="bot-agent-harness-select"
          value={selectedAgentHarness}
          onChange={(e) => onSelectAgentHarness(e.target.value)}
          className={AF_INPUT_CLASS}
        >
          {agents.length === 0 ? (
            <option value="">기본 연결 모델</option>
          ) : (
            agents.map((agent) => (
              <option key={agent.harness} value={agent.harness}>
                {agent.label}
              </option>
            ))
          )}
        </select>
      </label>
    </div>
  );
}
