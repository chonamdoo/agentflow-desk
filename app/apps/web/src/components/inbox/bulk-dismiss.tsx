import { INBOX_BULK_MAX, type InboxItem, type Snapshot, type UiLanguage } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { CheckCheck } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { type CodeDenClient, useClient } from "@/lib/api";
import { translate, useI18n } from "@/lib/i18n";
import { splitForDismiss } from "@/lib/inbox";
import { isClientDisconnected, offlineActionErrorMessage } from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import { useWriteBlockedReason } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

/** How long a bulk dismiss can be undone from its toast. */
export const UNDO_MS = 10_000;

/** How many of the items that stay the confirmation names. */
const NAMED = 5;

const notices = (n: number, lang: UiLanguage) =>
  translate(lang, n === 1 ? "inbox.bulk.noticeOne" : "inbox.bulk.noticeMany", { count: n });

function stayLine(n: number, lang: UiLanguage): string {
  return translate(lang, n === 1 ? "inbox.bulk.stayOne" : "inbox.bulk.stayMany", { count: n });
}

function keptLine(kept: number, lang: UiLanguage): string | undefined {
  return kept > 0
    ? translate(lang, "inbox.bulk.keptLine", { stay: stayLine(kept, lang) })
    : undefined;
}

function currentWriteBlockedReason(lang: UiLanguage): string | null {
  if (isClientDisconnected()) return offlineActionErrorMessage(lang);
  if (useConnectionStore.getState().viewOnly) return translate(lang, "connection.viewOnlyReadonly");
  return null;
}

/** `message` ending as a sentence, so another can follow it. */
function sentence(message: string): string {
  return /[.!?]$/.test(message) ? message : `${message}.`;
}

/** `ids` split into requests the server accepts (at most {@link INBOX_BULK_MAX} each). */
function batches(ids: string[]): string[][] {
  const out: string[][] = [];
  for (let i = 0; i < ids.length; i += INBOX_BULK_MAX) out.push(ids.slice(i, i + INBOX_BULK_MAX));
  return out;
}

/**
 * Undo from the toast: reopens exactly what the dismiss closed (`POST /api/inbox/restore`). When
 * a later request fails, the toast still says what the earlier ones reopened.
 */
async function undo(
  client: CodeDenClient,
  ids: string[],
  what: (n: number, lang: UiLanguage) => string,
  inFlight: { current: boolean },
) {
  if (inFlight.current) return;
  const blocked = currentWriteBlockedReason(useLocaleStore.getState().language);
  if (blocked) {
    toast.error(blocked);
    return;
  }
  inFlight.current = true;
  let restored = 0;
  try {
    for (const batch of batches(ids)) {
      const stepBlocked = currentWriteBlockedReason(useLocaleStore.getState().language);
      if (stepBlocked) {
        if (restored > 0) {
          const currentLang = useLocaleStore.getState().language;
          toast.error(
            translate(currentLang, "inbox.bulk.undoPartialError", {
              what: what(restored, currentLang),
            }),
            { description: stepBlocked },
          );
        } else {
          toast.error(stepBlocked);
        }
        return;
      }
      restored += (await client.restoreInbox(batch)).restored;
    }
    const currentLang = useLocaleStore.getState().language;
    toast.success(
      translate(currentLang, "inbox.bulk.restored", { what: what(restored, currentLang) }),
    );
  } catch (e) {
    const currentLang = useLocaleStore.getState().language;
    const message =
      restored > 0
        ? translate(currentLang, "inbox.bulk.undoPartialError", {
            what: what(restored, currentLang),
          })
        : translate(currentLang, "inbox.bulk.undoError");
    toast.error(message, { description: (e as Error).message });
  } finally {
    inFlight.current = false;
  }
}

/** What a bulk dismiss did, over all its requests; `error` when a later request failed. */
interface BulkResult {
  dismissed: number;
  ids: string[];
  kept: number;
  error?: Error;
}

/**
 * Dismiss several items (§11.1), then a toast with **Undo** for {@link UNDO_MS}. More than
 * {@link INBOX_BULK_MAX} go in several requests, so every item counted is dismissed. Undo needs
 * nothing from the component, so it still works once the dismissed items (and this button with
 * them) are gone. `what` names the items: "6 notices".
 */
export function useBulkDismiss(what: (n: number, lang: UiLanguage) => string) {
  const client = useClient();
  const queryClient = useQueryClient();
  const blockedReason = useWriteBlockedReason();
  const inFlightRef = useRef(false);
  const mutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: async (items: InboxItem[]): Promise<BulkResult> => {
      const total: BulkResult = { dismissed: 0, ids: [], kept: 0 };
      for (const batch of batches(items.map((i) => i.id))) {
        const stepBlocked = currentWriteBlockedReason(useLocaleStore.getState().language);
        if (stepBlocked) {
          if (total.ids.length === 0) throw new Error(stepBlocked);
          return { ...total, error: new Error(stepBlocked) };
        }
        try {
          const res = await client.dismissInbox(batch);
          total.dismissed += res.dismissed;
          total.ids.push(...res.ids);
          total.kept += res.kept;
        } catch (e) {
          if (total.ids.length === 0) throw e;
          return { ...total, error: e as Error };
        }
      }
      return total;
    },
    onError: (e: Error) =>
      toast.error(translate(useLocaleStore.getState().language, "inbox.bulk.dismissError"), {
        description: e.message,
      }),
    onSuccess: (res) => {
      if (res.ids.length > 0) {
        const dismissedIds = new Set(res.ids);
        queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
          s
            ? {
                ...s,
                inbox: s.inbox.map((entry) =>
                  dismissedIds.has(entry.id) ? { ...entry, status: "dismissed" } : entry,
                ),
              }
            : s,
        );
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
      }
      const currentLang = useLocaleStore.getState().language;
      const kept = keptLine(res.kept, currentLang);
      if (res.dismissed === 0) {
        toast.warning(translate(currentLang, "inbox.bulk.nothingDismissed"), {
          description: kept,
        });
        return;
      }
      const undoInFlight = { current: false };
      const action = {
        label: translate(currentLang, "inbox.bulk.undo"),
        onClick: () => void undo(client, res.ids, what, undoInFlight),
      };
      if (res.error) {
        const reason = res.error.message;
        toast.error(
          translate(currentLang, "inbox.bulk.dismissPartialError", {
            what: what(res.dismissed, currentLang),
          }),
          {
            description: kept ? `${sentence(reason)} ${kept}` : reason,
            action,
            duration: UNDO_MS,
          },
        );
        return;
      }
      toast.success(
        translate(currentLang, "inbox.bulk.dismissed", {
          what: what(res.dismissed, currentLang),
        }),
        {
          description: kept,
          action,
          duration: UNDO_MS,
        },
      );
    },
    onSettled: () => {
      inFlightRef.current = false;
    },
  });

  return {
    ...mutation,
    blockedReason,
    mutate: (items: InboxItem[], options?: Parameters<typeof mutation.mutate>[1]) => {
      if (inFlightRef.current || mutation.isPending) return;
      const blocked = currentWriteBlockedReason(useLocaleStore.getState().language);
      if (blocked) {
        toast.error(blocked);
        return;
      }
      inFlightRef.current = true;
      mutation.mutate(items, options);
    },
  };
}

/** An item that stays, as the confirmation names it. */
export interface StayingItem {
  id: string;
  title: string;
}

/**
 * The inbox header's **Dismiss N** (§11.1): dismisses the notices in the current view (`items`,
 * what the active tab lists) after a short confirmation that names what stays. Items that wait
 * on the user stay, with the view's conflicts (`alsoStaying`). Hidden when nothing would go.
 */
export function DismissView({
  items,
  alsoStaying = [],
}: {
  items: InboxItem[];
  alsoStaying?: StayingItem[];
}) {
  const { lang, t } = useI18n();
  const [confirming, setConfirming] = useState(false);
  const bulk = useBulkDismiss(notices);
  const blockedReason = bulk.blockedReason;
  const { dismiss, stay } = splitForDismiss(items);
  const staying: StayingItem[] = [...alsoStaying, ...stay];
  const n = dismiss.length;
  if (n === 0) return null;
  const named = staying.slice(0, NAMED);
  const more = staying.length - named.length;
  const countLabel = notices(n, lang);

  return (
    <>
      <div className="flex max-w-full flex-wrap items-center justify-end gap-[var(--s2u)]">
        {blockedReason && !confirming && (
          <span
            role="alert"
            className="max-w-full break-words text-right text-2xs text-[var(--failed,var(--status-failed))]"
          >
            {blockedReason}
          </span>
        )}
        <Button
          size="sm"
          variant="ghost"
          className="text-muted-foreground"
          title={blockedReason ?? t("inbox.bulk.dismissViewTitle", { what: countLabel })}
          onClick={() => {
            if (blockedReason || currentWriteBlockedReason(useLocaleStore.getState().language)) {
              return;
            }
            setConfirming(true);
          }}
          disabled={bulk.isPending || Boolean(blockedReason)}
        >
          <CheckCheck /> {t("inbox.bulk.dismissButton", { count: n })}
        </Button>
      </div>
      <AlertDialog open={confirming} onOpenChange={setConfirming}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              {t("inbox.bulk.confirmTitle", { what: countLabel })}
            </AlertDialogTitle>
            <AlertDialogDescription>
              {staying.length > 0
                ? t("inbox.bulk.confirmDescStaying", {
                    what: countLabel,
                    stay: stayLine(staying.length, lang),
                  })
                : t("inbox.bulk.confirmDesc", { what: countLabel })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          {named.length > 0 && (
            <div className="min-w-0 text-[13px]" data-testid="dismiss-staying">
              <div className="mb-1.5 text-2xs text-muted-foreground">{t("inbox.bulk.staying")}</div>
              <ul className="space-y-1">
                {named.map((s) => (
                  <li key={s.id} className="truncate">
                    {s.title}
                  </li>
                ))}
              </ul>
              {more > 0 && (
                <div className="mt-1 text-muted-foreground">
                  {t("inbox.bulk.moreStaying", { count: more })}
                </div>
              )}
            </div>
          )}
          {blockedReason && (
            <div
              role="alert"
              className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-2xs text-[var(--failed,var(--status-failed))]"
            >
              {blockedReason}
            </div>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel>{t("ambient.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              disabled={bulk.isPending || Boolean(blockedReason)}
              onClick={(event) => {
                const reason = currentWriteBlockedReason(useLocaleStore.getState().language);
                if (reason) {
                  event.preventDefault();
                  toast.error(reason);
                  return;
                }
                if (bulk.isPending) {
                  event.preventDefault();
                  return;
                }
                bulk.mutate(dismiss);
              }}
            >
              {t("inbox.bulk.dismissButton", { count: n })}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
