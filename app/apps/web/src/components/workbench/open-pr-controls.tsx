import { GitPullRequest } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useLayoutStore } from "@/stores/layout";
import { useAskForPullRequest, usePullRequestOffer } from "./open-pr";

const hintKey = { queued: "diff.prQueuedHint", sent: "diff.prSentHint" } as const;

/**
 * The disabled "PR requested" control that replaces **Open PR** while a request is in progress.
 * A disabled button takes no pointer events, so the wrapper carries the hover text: queued
 * behind the running turn, or being opened.
 */
export function PrRequestedButton({
  requested,
  size,
  variant,
}: {
  requested: "queued" | "sent";
  size: "xs" | "sm";
  variant?: "ghost";
}) {
  const { t } = useI18n();
  return (
    <span title={t(hintKey[requested])} className="inline-flex">
      <Button size={size} variant={variant} disabled>
        <GitPullRequest /> {t("diff.prRequested")}
      </Button>
    </span>
  );
}

/**
 * The Push toast's action, kept live: **Open PR**, "PR requested" while a request is in
 * progress (pressed here, in the Git bar or in the Issue / PR tab), or the session's open PR.
 */
export function PushToastPrAction({ sessionId }: { sessionId: string }) {
  const offer = usePullRequestOffer(sessionId);
  const askForPr = useAskForPullRequest(sessionId);
  const openTab = useLayoutStore((s) => s.openRightTab);
  const { t } = useI18n();
  if (offer.pr) {
    return (
      <button type="button" data-button data-action onClick={() => openTab("github")}>
        {t("diff.viewPr", { number: offer.pr.number })}
      </button>
    );
  }
  if (offer.requested) {
    return (
      <span title={t(hintKey[offer.requested])} className="inline-flex">
        <button
          type="button"
          data-button
          data-action
          disabled
          className="opacity-60"
          style={{ cursor: "default" }}
        >
          {t("diff.prRequested")}
        </button>
      </span>
    );
  }
  if (!offer.canAsk) return null;
  return (
    <button type="button" data-button data-action onClick={askForPr}>
      {t("diff.openPr")}
    </button>
  );
}
