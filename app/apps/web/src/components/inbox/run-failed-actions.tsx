import { AF_INBOX_READ_ONLY_CODE, type InboxItem, inboxAttempts } from "@codeden/contracts";
import { useMutation } from "@tanstack/react-query";
import { ArrowRightLeft, RotateCcw } from "lucide-react";
import { toast } from "sonner";
import {
  type Availability,
  lowerFirst,
  providerAvailability,
} from "@/components/composer/model-picker/logic";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { isAfInboxItem, isComputedPrOutageItem } from "@/lib/inbox";
import { useSession, useSetupStatus, useSnapshotData } from "@/lib/queries";
import { useUiStore } from "@/stores/ui";

/** Why Retry would only fail again, from the session's provider's setup check; null when it can run. */
function retryBlocked(
  name: string,
  availability: Availability | null,
): { text: string; detail: string | null; command: string | null } | null {
  if (!availability || availability.ready) return null;
  return {
    text: `${name} is ${lowerFirst(availability.reason ?? "Not ready")}`,
    detail: availability.detail,
    command: availability.command,
  };
}

/**
 * A failed run's answer (§11.1): Retry runs its session again on its provider, unless that
 * provider can't run now (not installed, too old, signed out): then Retry is off, the line says
 * why and what fixes it, and the work can continue on another provider (hand-off). A retry that
 * fails says why ("Retry failed"), and the server counts it on the same item.
 */
export function RunFailedActions({
  item,
  busy,
  dismissButton,
}: {
  item: InboxItem;
  busy: boolean;
  dismissButton: React.ReactNode;
}) {
  const client = useClient();
  // By id: a run's session may be archived and out of the snapshot (§6).
  const session = useSession(item.sessionId ?? undefined) ?? null;
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const checks = useSetupStatus({ staleTime: 60_000 }).data?.checks;
  const name = providers.find((p) => p.id === session?.provider)?.displayName ?? session?.provider;
  const blocked = retryBlocked(
    name ?? "Its provider",
    session ? providerAvailability(session.provider, checks) : null,
  );
  const handOff = () =>
    session && useUiStore.getState().setHandoff({ sessionId: session.id, provider: null });
  const retry = useMutation({
    mutationFn: () => {
      if (isAfInboxItem(item)) {
        return Promise.reject(
          new ApiRequestError(409, AF_INBOX_READ_ONLY_CODE, "af inbox items are read-only"),
        );
      }
      return client.retryInbox(item.id);
    },
    // Refused because the provider can't run (e.g. its usage limit, which the setup checks don't
    // know): the work can still continue elsewhere.
    onError: (e: Error) =>
      e instanceof ApiRequestError && e.code === AF_INBOX_READ_ONLY_CODE
        ? toast.error("읽기 전용 작업 항목입니다", { description: e.message })
        : toast.error("Retry failed", {
            description: e.message,
            ...(e instanceof ApiRequestError && e.code === "provider_unavailable" && session
              ? { action: { label: "Continue on another provider", onClick: handOff } }
              : {}),
          }),
    onSuccess: () => toast.success("Retrying"),
  });
  if (isAfInboxItem(item) || isComputedPrOutageItem(item)) return null;
  const attempts = inboxAttempts(item);
  return (
    <>
      <Button
        size="sm"
        className="bg-foreground text-background hover:bg-foreground/90"
        onClick={() => retry.mutate()}
        disabled={busy || retry.isPending || blocked !== null}
        title={blocked?.text}
      >
        <RotateCcw /> {retry.isPending ? "Retrying…" : "Retry"}
      </Button>
      {blocked && session && (
        <Button size="sm" variant="outline" onClick={handOff}>
          <ArrowRightLeft /> Continue on another provider
        </Button>
      )}
      {dismissButton}
      {attempts > 1 && (
        <span className="font-mono text-2xs text-muted-foreground tabular-nums">
          Failed {attempts} times
        </span>
      )}
      {blocked && (
        <p
          className="w-full rounded-[var(--r-md,9px)] border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_30%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_8%,transparent)] px-3 py-2 text-2xs text-[var(--failed,var(--status-failed))]"
          data-testid="retry-blocked"
          title={blocked.detail ?? undefined}
        >
          Retry is off: {blocked.text}.
          {blocked.command && (
            <>
              {" "}
              Fix it with{" "}
              <code className="rounded bg-[var(--sunk,var(--muted))] px-1.5 py-0.5 font-mono text-foreground">
                {blocked.command}
              </code>
              .
            </>
          )}
        </p>
      )}
    </>
  );
}
