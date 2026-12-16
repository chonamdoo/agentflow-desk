import type { BotRosterItem } from "./bot-workspace";
import type { BotApiSummaryRow, BotsStatusPayload } from "./bots-api";

export interface DiagnosticsDrawerProps {
  readonly bot: BotRosterItem;
  readonly summary?: BotApiSummaryRow | null;
  readonly runtimeStatus?: BotsStatusPayload | null;
  readonly hostId?: string;
}

export function DiagnosticsDrawer({
  bot,
  summary,
  runtimeStatus,
  hostId = "local",
}: DiagnosticsDrawerProps) {
  const levelCode = `L${bot.autonomyLevel}` as "L0" | "L1" | "L2" | "L3";
  return (
    <details
      data-testid="diagnostics-drawer"
      data-diagnostics-drawer="true"
      className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3.5 py-2.5 text-xs"
    >
      <summary className="cursor-pointer select-none font-semibold text-muted-foreground hover:text-foreground">
        문제 해결 정보
      </summary>
      <div className="mt-3 grid grid-cols-1 gap-x-4 gap-y-2 border-t border-[var(--line,var(--border))] pt-3 font-mono text-[11px] sm:grid-cols-2">
        <div>
          <span className="text-muted-foreground">Autonomy Tier: </span>
          <span className="text-foreground">{levelCode}</span>
        </div>
        <div>
          <span className="text-muted-foreground">Isolation Profile: </span>
          <span className="text-foreground">Class B (macOS unisolated)</span>
        </div>
        <div>
          <span className="text-muted-foreground">Input Arbiter: </span>
          <span className="text-foreground">{runtimeStatus?.arbiterOwner ?? "Arbiter idle"}</span>
        </div>
        <div>
          <span className="text-muted-foreground">SOUL SHA-256: </span>
          <span className="break-all text-foreground">
            {bot.soulSha256 || summary?.soulSha256 || "unverified"}
          </span>
        </div>
        <div>
          <span className="text-muted-foreground">Recipe Format: </span>
          <span className="text-foreground">native_recipe_v2</span>
        </div>
        <div>
          <span className="text-muted-foreground">Skill Scripts: </span>
          <span className="text-foreground">Inert (text-only)</span>
        </div>
        <div>
          <span className="text-muted-foreground">botId: </span>
          <span className="text-foreground">{bot.botId}</span>
        </div>
        <div>
          <span className="text-muted-foreground">policyEpoch: </span>
          <span className="text-foreground">{summary?.policyEpoch ?? 1}</span>
        </div>
        <div>
          <span className="text-muted-foreground">execHostId: </span>
          <span className="text-foreground">{hostId}</span>
        </div>
        <div>
          <span className="text-muted-foreground">subagentConfig: </span>
          <span
            data-testid="diagnostics-subagent-config-status"
            className={
              bot.subagentConfigStatus === "corrupt"
                ? "font-semibold text-[var(--failed)]"
                : "text-foreground"
            }
          >
            {bot.subagentConfigStatus === "corrupt"
              ? "corrupt (owner-only closed)"
              : (bot.subagentConfigStatus ?? "missing")}
          </span>
        </div>
        <div>
          <span className="text-muted-foreground">extensionHost / shimStats: </span>
          <span className="text-foreground">
            {runtimeStatus?.runDriverRunning ? "driver-ready" : "standby"} / grants{" "}
            {runtimeStatus?.activeBrokerGrants ?? 0}
          </span>
        </div>
      </div>
    </details>
  );
}
