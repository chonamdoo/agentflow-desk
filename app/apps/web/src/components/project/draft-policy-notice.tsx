import type { Ref } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useI18n } from "@/lib/i18n";
import type { useDraftPolicy } from "./use-draft-policy";

type DraftPolicy = ReturnType<typeof useDraftPolicy>;

export interface PolicyDetails {
  message: string;
  label: string;
}

export function DraftPolicyDetails({
  details,
  focusTarget,
  onClose,
}: {
  details: PolicyDetails;
  focusTarget: () => HTMLElement | null;
  onClose: () => void;
}) {
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        onCloseAutoFocus={(event) => {
          const target = focusTarget();
          if (target?.isConnected) {
            event.preventDefault();
            target.focus();
          }
        }}
      >
        <DialogHeader>
          <DialogTitle className="pr-[var(--s7u)] text-left">{details.label}</DialogTitle>
          <DialogDescription className="select-text text-left whitespace-pre-wrap wrap-anywhere">
            {details.message}
          </DialogDescription>
        </DialogHeader>
      </DialogContent>
    </Dialog>
  );
}

export function DraftPolicyNotice({
  policy,
  sending,
  onSelect,
  detailsRef,
  onDetails,
}: {
  policy: DraftPolicy;
  detailsRef: Ref<HTMLButtonElement>;
  onDetails: (details: PolicyDetails) => void;
  sending: boolean;
  onSelect: (candidate: DraftPolicy["candidates"][number]) => void;
}) {
  const { t } = useI18n();
  const { message, decision, candidates, pending, refresh } = policy;
  if (!message) return null;
  const originUnknown = decision?.code === "install_origin_unknown" && decision.reason === message;
  const showDetails = originUnknown || message.length > 120 || /\S{48}/u.test(message);
  const summary = originUnknown
    ? t("newSession.installOrigin")
    : showDetails
      ? t(policy.denied ? "newSession.modelDenied" : "newSession.sendBlocked")
      : message;
  const label = originUnknown ? t("newSession.recovery") : t("newSession.showDetails");

  return (
    <div
      data-testid="draft-policy"
      className="draft-policy flex flex-wrap items-center gap-x-[var(--s2u)] px-[var(--s3u)] text-xs"
    >
      <span role="status" className="min-w-0 py-[var(--s1u)] wrap-anywhere text-[var(--fg2)]">
        {summary}
      </span>
      <div className="ml-auto flex max-w-full flex-wrap justify-end gap-[var(--s1u)]">
        {showDetails && (
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-haspopup="dialog"
            ref={detailsRef}
            onClick={() => onDetails({ message, label })}
          >
            {label}
          </Button>
        )}
        <Button type="button" size="sm" variant="ghost" disabled={pending} onClick={refresh}>
          {t("newSession.recheck")}
        </Button>
      </div>
      {candidates.length > 0 && (
        <div className="flex w-full flex-wrap gap-[var(--s2u)] py-[var(--s1u)]">
          {candidates.map((candidate) => (
            <button
              key={JSON.stringify([candidate.provider, candidate.account, candidate.model])}
              type="button"
              className="chip min-h-[var(--sz-control-md)] max-w-full wrap-anywhere text-left"
              disabled={sending}
              onClick={() => onSelect(candidate)}
            >
              {candidate.provider} · {candidate.model} · {candidate.account}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
