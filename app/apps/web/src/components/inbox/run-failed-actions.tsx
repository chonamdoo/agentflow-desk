import { type InboxItem, inboxAttempts } from "@codeden/contracts";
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
import { t as translateCurrent, useI18n } from "@/lib/i18n";
import { isAfInboxItem, isComputedPrOutageItem } from "@/lib/inbox";
import { useSession, useSetupStatus, useSnapshotData } from "@/lib/queries";
import { useUiStore } from "@/stores/ui";
import { RoutineRunActions } from "./routine-run-actions";

/** Why Retry would only fail again, from the session's provider's setup check; null when it can run. */
function retryBlocked(
  name: string,
  availability: Availability | null,
): { text: string; detail: string | null; command: string | null } | null {
  if (!availability || availability.ready) return null;
  return {
    text: translateCurrent("inbox.runFailed.blocked", {
      name,
      reason: lowerFirst(availability.reason ?? translateCurrent("inbox.runFailed.notReady")),
    }),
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
  const { t } = useI18n();
  const client = useClient();
  // By id: a run's session may be archived and out of the snapshot (§6).
  const session = useSession(item.sessionId ?? undefined) ?? null;
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const checks = useSetupStatus({ staleTime: 60_000 }).data?.checks;
  const name = providers.find((p) => p.id === session?.provider)?.displayName ?? session?.provider;
  const blocked = retryBlocked(
    name ?? t("inbox.runFailed.itsProvider"),
    session ? providerAvailability(session.provider, checks) : null,
  );
  const handOff = () =>
    session && useUiStore.getState().setHandoff({ sessionId: session.id, provider: null });
  const retry = useMutation({
    mutationFn: () => client.retryInbox(item.id),
    // Refused because the provider can't run (e.g. its usage limit, which the setup checks don't
    // know): the work can still continue elsewhere.
    onError: (e: Error) =>
      toast.error(t("inbox.runFailed.retryFailed"), {
        description: e.message,
        ...(e instanceof ApiRequestError && e.code === "provider_unavailable" && session
          ? { action: { label: t("inbox.runFailed.continueOther"), onClick: handOff } }
          : {}),
      }),
    onSuccess: () => toast.success(t("inbox.runFailed.retryingToast")),
  });
  if (isAfInboxItem(item) || isComputedPrOutageItem(item)) return null;
  const attempts = inboxAttempts(item);
  const failedTimes = attempts > 1 && (
    <span className="font-mono text-2xs text-muted-foreground tabular-nums">
      {t("inbox.runFailed.failedTimes", { count: attempts })}
    </span>
  );
  if (!item.sessionId) {
    return (
      <>
        <RoutineRunActions item={item} busy={busy} />
        {dismissButton}
        {failedTimes}
      </>
    );
  }
  return (
    <>
      <Button
        size="sm"
        className="bg-foreground text-background hover:bg-foreground/90"
        onClick={() => retry.mutate()}
        disabled={busy || retry.isPending || blocked !== null}
        title={blocked?.text}
      >
        <RotateCcw /> {t(retry.isPending ? "inbox.runFailed.retrying" : "update.retry")}
      </Button>
      {blocked && session && (
        <Button size="sm" variant="outline" onClick={handOff}>
          <ArrowRightLeft /> {t("inbox.runFailed.continueOther")}
        </Button>
      )}
      {dismissButton}
      {failedTimes}
      {blocked && (
        <p
          className="w-full rounded-[var(--r-md,9px)] border border-[color-mix(in_oklch,var(--failed,var(--status-failed))_30%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_8%,transparent)] px-3 py-2 text-2xs text-[var(--failed,var(--status-failed))]"
          data-testid="retry-blocked"
          title={blocked.detail ?? undefined}
        >
          {t("inbox.runFailed.retryOff", { reason: blocked.text })}
          {blocked.command && (
            <>
              {" "}
              {t("inbox.runFailed.fixWith")}{" "}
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
