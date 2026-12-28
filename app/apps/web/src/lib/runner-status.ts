import type { RunnerConnectionStatus } from "@codeden/contracts";
import { t } from "@/lib/i18n";

export type RunnerStatusTone = "done" | "idle" | "waiting" | "failed";

/**
 * The sidebar's one-line connection status and its tooltip. While the server waits for a
 * runner it is starting, the line says so; a runner that crashed during start-up shows why in
 * the tooltip (the server puts the end of `logs/runner.log` in `lastError`).
 */
export function runnerStatusText(
  socket: string,
  runner: RunnerConnectionStatus | null,
): { tone: RunnerStatusTone; label: string; detail: string } {
  if (socket !== "open") {
    const label = t("runner.connecting");
    return { tone: "failed", label, detail: label };
  }
  if (!runner) {
    const label = t("runner.unknown");
    return { tone: "waiting", label, detail: label };
  }
  const providers = runner.providers.map((p) => p.displayName).join(", ");
  const note = runner.lastError ? `\n${runner.lastError}` : "";
  switch (runner.state) {
    case "connected":
      if (runner.responsive === false) {
        return {
          tone: "failed",
          label: t("runner.unresponsive"),
          detail: `${t("runner.unresponsiveDetail")}${note}`,
        };
      }
      return {
        tone: "done",
        label: t("runner.ready"),
        detail: `${t("runner.connectedDetail", { providers })}${note}`,
      };
    case "starting": {
      const label = t("runner.starting");
      return {
        tone: "waiting",
        label,
        detail: `${label}${note}`,
      };
    }
    case "disconnected": {
      const label = t("runner.state", { state: t("runner.stateLabel.disconnected") });
      return {
        tone: runner.lastError ? "failed" : "idle",
        label,
        detail: `${label}${note}`,
      };
    }
    case "disabled": {
      const label = t("runner.state", { state: t("runner.stateLabel.disabled") });
      return {
        tone: runner.lastError ? "failed" : "waiting",
        label,
        detail: `${label}${note}`,
      };
    }
    case "incompatible": {
      const label = t("runner.state", { state: t("runner.stateLabel.incompatible") });
      return {
        tone: "failed",
        label,
        detail: `${label}${note}`,
      };
    }
  }
}
