import type { BotCreateOptions, BotExecHost } from "@codeden/contracts";
import { useState } from "react";
import { AF_BTN_SECONDARY, AF_INPUT_CLASS, ToneBadge } from "./bot-design-tokens";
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

function hostOutcomeHint(host: BotExecHost | undefined): string {
  if (!host) return "선택한 컴퓨터의 격리 환경에서 실행됩니다.";
  if (host.kind === "local") return "이 컴퓨터에서 즉시 실행하며 파일·로컬 도구를 바로 다룹니다.";
  if (host.kind === "remote_agentflow") return "원격 Nara 서버에서 작업을 분리 실행합니다.";
  return "등록된 원격 호스트에서 명령을 실행합니다.";
}

function blockedHostReason(host: BotExecHost): { label: string; resolveHint: string } {
  if (host.state === "server_required") {
    return {
      label: "Nara 서버 필요",
      resolveHint: "대상 컴퓨터에서 Nara 서버를 시작한 뒤 다시 선택하세요.",
    };
  }
  return {
    label: "연결 불가",
    resolveHint: "네트워크 및 호스트 주소를 확인한 뒤 다시 연결하세요.",
  };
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
  const [resolvingHostId, setResolvingHostId] = useState<string | null>(null);

  const selectedHost = hosts.find((h) => h.hostId === selectedHostId);
  const blockedHosts = hosts.filter((h) => !h.selectable);
  const selectedAgent = agents.find((a) => a.harness === selectedAgentHarness);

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
    <div className="flex flex-col gap-2.5">
      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
        <div className="flex flex-col gap-1">
          <div className="flex items-center justify-between gap-2">
            <span className="font-semibold text-muted-foreground">어디서 돌까요</span>
            <button
              type="button"
              data-testid="add-exec-host-toggle"
              onClick={() => setAddingHost((v) => !v)}
              className="text-[length:var(--t-2xs)] font-medium text-[var(--brand-accent)] hover:underline"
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
                {host.state === "server_required" ? " (Nara 서버 필요)" : ""}
                {host.state === "unreachable" ? " (연결 불가)" : ""}
              </option>
            ))}
          </select>
          <p className="text-[length:var(--t-2xs)] leading-[1.4] text-muted-foreground">
            {hostOutcomeHint(selectedHost)}
          </p>
          {addingHost ? (
            <div className="mt-1 flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2">
              <select
                aria-label="호스트 종류"
                value={hostKind}
                onChange={(e) => setHostKind(e.target.value as "ssh" | "remote_agentflow")}
                className={AF_INPUT_CLASS}
              >
                <option value="remote_agentflow">원격 Nara 서버</option>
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
                <p className="text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]">
                  {hostError}
                </p>
              ) : null}
              <div className="flex justify-end gap-1.5">
                <button
                  type="button"
                  disabled={hostBusy || !hostLabel.trim()}
                  onClick={() => {
                    void handleRegisterHost();
                  }}
                  className={`${AF_BTN_SECONDARY} px-2 py-1 text-[length:var(--t-2xs)]`}
                >
                  {hostBusy ? "저장 중..." : "등록"}
                </button>
              </div>
            </div>
          ) : null}
        </div>

        <label className="flex flex-col gap-1">
          <span className="font-semibold text-muted-foreground">어느 에이전트로</span>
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
          <span className="text-[length:var(--t-2xs)] leading-[1.4] text-muted-foreground">
            {selectedAgent
              ? `${selectedAgent.label} 런타임으로 대화와 작업 초안을 처리합니다.`
              : "기본 연결된 에이전트 런타임으로 작업을 처리합니다."}
          </span>
        </label>
      </div>

      {blockedHosts.length > 0 ? (
        <div
          data-testid="blocked-hosts-list"
          className="flex flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2.5 text-[length:var(--t-2xs)]"
        >
          <span className="font-semibold text-muted-foreground">선택 불가 호스트 안내</span>
          <ul className="flex flex-col gap-1.5">
            {blockedHosts.map((host) => {
              const reason = blockedHostReason(host);
              const isResolving = resolvingHostId === host.hostId;
              return (
                <li
                  key={host.hostId}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-1.5"
                >
                  <div className="min-w-0 flex-1">
                    <div className="font-medium text-foreground">{host.label}</div>
                    <div className="text-[length:var(--t-2xs)] text-muted-foreground">
                      {isResolving ? reason.resolveHint : reason.label}
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <ToneBadge tone="refusal" glyph="blocked">
                      {reason.label}
                    </ToneBadge>
                    <button
                      type="button"
                      data-testid={`blocked-host-resolve-${host.hostId}`}
                      onClick={() =>
                        setResolvingHostId((prev) => (prev === host.hostId ? null : host.hostId))
                      }
                      className={`${AF_BTN_SECONDARY} px-2 py-0.5 text-[length:var(--t-2xs)]`}
                    >
                      {isResolving ? "닫기" : "해결"}
                    </button>
                  </div>
                </li>
              );
            })}
          </ul>
        </div>
      ) : null}
    </div>
  );
}
