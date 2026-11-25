import type { ClaudeSdkStatus } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Download, Loader2, RotateCw, X } from "lucide-react";
import { useCallback } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { cn } from "@/lib/utils";

const KEY = ["setup", "claude-sdk"] as const;

/**
 * Claude Code support (§14): the Claude Agent SDK, installed from npm into `<home>/deps` the
 * first time it is needed. Polls while an install runs so the row shows live progress.
 */
export function useClaudeSdkStatus(enabled: boolean) {
  const client = useClient();
  return useQuery({
    queryKey: KEY,
    queryFn: () => client.getClaudeSdkStatus(),
    enabled,
    refetchInterval: (query) => (query.state.data?.state === "installing" ? 700 : false),
  });
}

/** Start (or join) the install; the status query picks up the progress. */
export function useInstallClaudeSdk() {
  const client = useClient();
  const queryClient = useQueryClient();
  return useCallback(async (): Promise<ClaudeSdkStatus | null> => {
    try {
      const status = await client.installClaudeSdk();
      queryClient.setQueryData<ClaudeSdkStatus>(KEY, status);
      return status;
    } catch (error) {
      toast.error("Couldn't start the install", { description: (error as Error).message });
      return null;
    }
  }, [client, queryClient]);
}

function message(status: ClaudeSdkStatus | undefined): string {
  if (!status) return "Checking…";
  switch (status.state) {
    case "ready":
      return status.source === "workspace"
        ? `Agent SDK ${status.version} (development checkout)`
        : `Agent SDK ${status.version} installed`;
    case "installing":
      return status.progress ?? "Installing…";
    case "failed":
      return status.error ?? "The install failed";
    default:
      return "Installs the Claude Agent SDK from npm (about 5 MB) when you continue";
  }
}

export function ClaudeSupportRow() {
  const { data } = useClaudeSdkStatus(true);
  const install = useInstallClaudeSdk();
  const state = data?.state;
  const markState =
    state === "ready"
      ? "ok"
      : state === "failed"
        ? "no"
        : state === "installing" || !data
          ? "idle"
          : "skip";
  return (
    <div className="wrow sub" data-check="claude-sdk">
      <span className="mk shrink-0 transition-all duration-300" data-r={markState}>
        {state === "ready" ? (
          <Check className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
        ) : state === "failed" ? (
          <X className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
        ) : state === "installing" || !data ? (
          <Loader2 className="size-3.5 animate-spin" aria-hidden="true" />
        ) : (
          <Download className="size-3.5" aria-hidden="true" />
        )}
      </span>
      <div className="min-w-0 flex-1">
        <div className="t-ui font-medium text-foreground">Claude Code support</div>
        <div
          className={cn(
            "t-2xs mt-0.5 break-words",
            state === "failed" ? "text-status-failed/90" : "ink3",
          )}
          title={message(data)}
          data-testid="claude-sdk-message"
        >
          {message(data)}
        </div>
      </div>
      {state === "failed" ? (
        <Button size="sm" variant="outline" onClick={() => void install()}>
          <RotateCw /> Retry
        </Button>
      ) : state === "missing" ? (
        <Button size="xs" variant="ghost" onClick={() => void install()}>
          <Download /> Install now
        </Button>
      ) : (
        <span />
      )}
    </div>
  );
}
