import { ArrowLeft, type LucideIcon, Unplug } from "lucide-react";
import { useLayoutEffect, useState } from "react";
import { ActionSheetDialog } from "@/components/ui/action-sheet-dialog";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { isClientDisconnected, useClientDisconnected } from "@/lib/offline-guard";
import { useConnectionStore } from "@/stores/connection";
import type { ExternalConnectorStatus, MessengerAdapterStatus } from "./channels-api";

type DisconnectButtonProps = (
  | { readonly external: true; readonly connector: ExternalConnectorStatus }
  | { readonly external: false; readonly connector: MessengerAdapterStatus }
) & {
  readonly title: string;
  readonly Icon: LucideIcon;
  readonly disabled: boolean;
  readonly onManage: () => void;
  readonly onDisconnect: (id: string) => Promise<void>;
};

const actionClass = "h-[calc(var(--sz-control-lg)-var(--s2u))] px-[var(--s3u)]";

export function DisconnectButton({
  external,
  connector,
  title,
  Icon,
  disabled,
  onManage,
  onDisconnect,
}: DisconnectButtonProps) {
  const { t } = useI18n();
  const [pending, setPending] = useState<{
    connector: typeof connector;
    account: string | null;
    host: string | null;
  } | null>(null);
  const account = useConnectionStore((state) => state.accountScope);
  const host = useConnectionStore((state) => state.hostInstanceId);
  const denied = useConnectionStore((state) => state.auth === "unauthorized");
  const offline = useClientDisconnected();
  const id = external ? connector.id : connector.connectorId;
  const label = external ? connector.accountLabel || connector.label : connector.mode;
  const locked = disabled || denied || offline || !id?.trim();
  const open =
    !locked &&
    pending?.connector === connector &&
    pending.account === account &&
    pending.host === host;
  useLayoutEffect(() => {
    if (pending && !open) setPending(null);
  }, [pending, open]);

  function finish(action: "manage" | "disconnect") {
    setPending(null);
    const connection = useConnectionStore.getState();
    if (
      !open ||
      !id ||
      isClientDisconnected() ||
      connection.auth === "unauthorized" ||
      account !== connection.accountScope ||
      host !== connection.hostInstanceId
    )
      return;
    if (action === "manage") onManage();
    else void onDisconnect(id);
  }

  return (
    <>
      <Button
        type="button"
        size={external ? "icon-xs" : "sm"}
        variant="ghost"
        aria-label={t("channels.disconnect.label", { name: title })}
        data-testid={
          external
            ? `unified-disconnect-btn-${connector.kind}`
            : `connector-disconnect-btn-${connector.provider}`
        }
        onClick={() => setPending({ connector, account, host })}
        disabled={locked}
      >
        <Unplug className="size-3.5 text-fg3" />
      </Button>
      <ActionSheetDialog
        open={open}
        onOpenChange={(next) => {
          if (!next) setPending(null);
        }}
        title={t("channels.disconnect.title")}
        testId="connector-disconnect-dialog"
        contentClassName="[&_[data-slot=dialog-header]]:items-center [&_[data-slot=dialog-header]]:py-[var(--s3_5u)] [&_[data-slot=dialog-close]]:h-[calc(var(--sz-control-lg)-var(--s2u))] [&_[data-slot=dialog-close]]:w-[var(--sz-control-lg)]"
        bodyClassName="gap-[var(--s3_5u)] px-[calc(var(--s6u)-var(--s1u)/2)] pt-[calc(var(--s5u)-var(--s1u)/2)] pb-0"
      >
        <div className="flex items-center gap-[var(--s2_5u)]">
          <div className="grid size-[calc(var(--sz-control-lg)-var(--border-hairline))] shrink-0 place-items-center rounded-[var(--r-md)] border border-line bg-s1">
            <Icon aria-hidden className="size-[var(--sz-avatar-sm)] text-fg2" />
          </div>
          <div className="flex min-w-0 flex-col gap-[var(--s1u)] [overflow-wrap:anywhere]">
            <strong className="t-body text-fg">{title}</strong>
            <span
              data-testid="connector-disconnect-target"
              className="text-xs leading-[calc(var(--s5u)-var(--border-hairline))] text-fg3"
            >
              {label && label !== id ? `${label} · ` : ""}
              {id}
            </span>
          </div>
        </div>
        <p className="rounded-[var(--r-md)] bg-s2 px-[var(--s4u)] py-[calc(var(--s3u)+var(--border-hairline))] text-[length:var(--t-ui)] text-fg3 leading-[var(--lh-body)]">
          {t("channels.disconnect.scope")}
        </p>
        <Button
          variant="ghost"
          className={actionClass}
          data-testid="connector-disconnect-manage"
          onClick={() => finish("manage")}
        >
          <ArrowLeft aria-hidden />
          {t("channels.disconnect.manage")}
        </Button>
        <div className="flex flex-wrap justify-end gap-[var(--s2u)] border-line border-t pt-[var(--s3u)] pb-[var(--s4u)]">
          <Button
            variant="ghost"
            className={actionClass}
            data-testid="connector-disconnect-cancel"
            onClick={() => setPending(null)}
          >
            {t("ambient.cancel")}
          </Button>
          <Button
            className={actionClass}
            data-testid="connector-disconnect-confirm"
            disabled={!open}
            onClick={() => finish("disconnect")}
          >
            {t("channels.disconnect.action")}
          </Button>
        </div>
      </ActionSheetDialog>
    </>
  );
}
