import type { BrokenExecutableCode, SetupCheck, SetupStatus } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import {
  Check,
  ChevronDown,
  Copy,
  Loader2,
  type LucideIcon,
  RefreshCw,
  SquareTerminal,
  TriangleAlert,
  X,
} from "lucide-react";
import { Fragment, useId, useRef, useState } from "react";
import { toast } from "sonner";
import { Button, Chip } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { copyWithFeedback } from "@/lib/copy";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { setupKey, useSetupStatus, useSnapshotData } from "@/lib/queries";
import { isNeutralSetupCheck } from "@/lib/setup-compat";
import { cn } from "@/lib/utils";
import { ClaudeSupportRow } from "./claude-support";
import { SetupFixDialog } from "./fix-dialog";
import { ProviderCliUpdateRow } from "./provider-cli-update-row";

type ToolStatus =
  | "ready"
  | "deferred"
  | "login"
  | "check"
  | "failed"
  | "broken"
  | "missing"
  | "unknown"
  | "checking";

const STATUS_VIEW: Record<
  ToolStatus,
  { label: MessageKey; mark: "ok" | "no" | "warn" | "idle"; tone: string; icon?: LucideIcon }
> = {
  ready: { label: "setup.status.ready", mark: "ok", tone: "ink3", icon: Check },
  deferred: { label: "setup.verifyOnSessionStart", mark: "idle", tone: "ink3" },
  login: {
    label: "setup.status.login",
    mark: "warn",
    tone: "text-[var(--needs)]",
    icon: TriangleAlert,
  },
  check: {
    label: "setup.status.check",
    mark: "warn",
    tone: "text-[var(--needs)]",
    icon: TriangleAlert,
  },
  failed: { label: "setup.status.failed", mark: "no", tone: "text-[var(--failed)]", icon: X },
  broken: { label: "setup.status.broken", mark: "no", tone: "text-[var(--failed)]", icon: X },
  missing: { label: "setup.status.missing", mark: "idle", tone: "ink3" },
  unknown: { label: "setup.statusUnknown", mark: "idle", tone: "ink3" },
  checking: { label: "setup.checking", mark: "idle", tone: "ink3", icon: Loader2 },
};

const PENDING_TOOLS: { id: string; label: string }[] = [
  { id: "gh", label: "GitHub CLI" },
  { id: "git", label: "git" },
  { id: "node", label: "Node.js" },
];

function toolStatus(check: SetupCheck | undefined, unavailable: boolean): ToolStatus {
  if (unavailable) return "unknown";
  if (!check) return "checking";
  if (isBrokenInstall(check)) return "broken";
  if (check.state === "ok") return "ready";
  if (!check.installed) return "missing";
  if (isNeutralSetupCheck(check)) return "deferred";
  if (check.fix?.kind === "login") return "login";
  return check.state === "error" ? "failed" : "check";
}

function actionLabel(status: ToolStatus, hasMore: boolean): MessageKey | null {
  if (!hasMore) return null;
  if (status === "login") return "setup.fix.login";
  if (status === "broken") return "setup.fix.reinstall";
  if (status === "missing") return "setup.fix.install";
  return "setup.more";
}

const BROKEN_CODE_LABEL: Record<BrokenExecutableCode, MessageKey> = {
  dangling_link: "setup.brokenCode.dangling_link",
  not_executable: "setup.brokenCode.not_executable",
  shim_target_missing: "setup.brokenCode.shim_target_missing",
  unknown: "setup.brokenCode.unknown",
};

function brokenCopies(check: SetupCheck | undefined): NonNullable<SetupCheck["broken"]> {
  return check?.broken ?? [];
}

function isBrokenInstall(check: SetupCheck | undefined): boolean {
  return Boolean(check && !check.installed && brokenCopies(check).length > 0);
}

function CheckDetails({ check }: { check: SetupCheck }) {
  const { t } = useI18n();
  const broken = brokenCopies(check);
  if (broken.length === 0 && !check.detail) return null;
  return (
    <div className="t-2xs min-w-0 text-muted-foreground" data-testid="check-details">
      {broken.length > 0 && (
        <>
          <p className="break-words" data-testid="check-broken-guide">
            {t(check.installed ? "setup.brokenShadowedGuide" : "setup.brokenGuide")}
          </p>
          <ul className="mt-1 space-y-1" data-testid="check-broken-list">
            {broken.map((b) => {
              const code = b.code ?? "unknown";
              return (
                <li key={b.path} className="min-w-0 break-words" data-code={code}>
                  <Chip className="t-3xs mr-1 px-2 py-0 font-normal">
                    {t(BROKEN_CODE_LABEL[code])}
                  </Chip>
                  <code className="font-mono break-all">{b.path}</code> {b.reason}
                  {b.target ? (
                    <>
                      : <code className="font-mono break-all">{b.target}</code>
                    </>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </>
      )}
      {check.detail && (
        <pre className="mt-1 max-h-32 overflow-auto rounded bg-muted/50 p-2 font-mono break-all whitespace-pre-wrap">
          {check.detail}
        </pre>
      )}
    </div>
  );
}

function sortRows<T extends { id: string; check?: SetupCheck }>(
  rows: readonly T[],
  registeredIds: readonly string[],
): T[] {
  const rank = ({ id, check }: T) => {
    const index = registeredIds.indexOf(id);
    if (index < 0) return registeredIds.length * 2;
    return check?.state === "ok" ? index : registeredIds.length + index;
  };
  return [...rows].sort((a, b) => rank(a) - rank(b));
}

export { useSetupStatus };

export function SetupChecklist() {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const [fixing, setFixing] = useState<SetupCheck | null>(null);
  const [rechecking, setRechecking] = useState(false);
  const recheckSeqRef = useRef(0);
  const { data, isError } = useSetupStatus({ staleTime: 60_000 });
  const unavailable = isError && !data && !rechecking;
  const registered = useSnapshotData((s) => s.providers, undefined) ?? [];
  const registeredIds = registered.map((p) => p.id);
  const [openId, setOpenId] = useState<string | null>(null);
  const panelId = useId();

  const recheck = async (focus?: SetupCheck) => {
    const seq = ++recheckSeqRef.current;
    setRechecking(true);
    try {
      const next = await client.getSetupStatus({ refresh: true });
      if (seq !== recheckSeqRef.current) return;
      queryClient.setQueryData<SetupStatus>(setupKey, next);
      const after = focus && next.checks.find((c) => c.id === focus.id);
      if (focus && after?.state === "ok") {
        toast.success(t("setup.readyToast", { label: focus.label }));
      }
    } catch {
      if (seq !== recheckSeqRef.current) return;
      toast.error(t("setup.recheckError"), { description: t("setup.statusErrorHint") });
    } finally {
      if (seq === recheckSeqRef.current) {
        setRechecking(false);
      }
    }
  };
  const closeFix = () => {
    const check = fixing;
    setFixing(null);
    if (check) void recheck(check);
  };

  const rows: { id: string; label: string; check?: SetupCheck }[] = data
    ? data.checks.map((c) => ({ id: c.id, label: c.label, check: c }))
    : [
        ...registered.map((p) => ({ id: p.id, label: p.setupLabel || p.displayName || p.id })),
        ...PENDING_TOOLS,
      ];

  const sortedRows = sortRows(rows, registeredIds);
  const readyCount = sortedRows.filter(
    ({ id, check }) => registeredIds.includes(id) && check?.state === "ok",
  ).length;
  const deferred = sortedRows.find(
    ({ id, check }) => registeredIds.includes(id) && isNeutralSetupCheck(check),
  );
  const summary = unavailable
    ? t("setup.summary.unknown")
    : !data
      ? t("setup.summary.checking")
      : readyCount > 0
        ? t("setup.summary.ready", { count: readyCount })
        : deferred
          ? t("setup.summary.deferred", { label: deferred.label })
          : t("setup.summary.none");

  const renderRow = ({ id, label, check }: (typeof sortedRows)[number]) => {
    const status = toolStatus(check, unavailable);
    const view = STATUS_VIEW[status];
    const Icon = view.icon;
    const isProvider = registeredIds.includes(id);
    const shadowedBroken = check?.installed === true ? brokenCopies(check).length : 0;
    const hasMore = Boolean(
      check &&
        !unavailable &&
        (status !== "ready" || shadowedBroken > 0 || (isProvider && check.installed)),
    );
    const action = actionLabel(status, hasMore);
    const open = hasMore && openId === id;
    const command = status === "ready" ? undefined : check?.fix?.command;

    return (
      <Fragment key={id}>
        <div
          className={cn("wrow px-4 py-2.5", open && "shadow-none")}
          data-check={id}
          data-state={check?.state ?? (unavailable ? "unknown" : "checking")}
          data-status={status}
        >
          <span className="mk shrink-0" data-r={view.mark}>
            {Icon ? (
              <Icon
                className={cn("size-3.5", status === "checking" && "animate-spin")}
                strokeWidth={2.5}
                aria-hidden="true"
              />
            ) : null}
          </span>
          <div className="min-w-0">
            <div className="t-ui truncate font-medium text-foreground" title={label}>
              {label}
            </div>
            <div className={cn("t-2xs mt-0.5", view.tone)} data-testid="setup-tool-status">
              {t(view.label)}
            </div>
          </div>
          {action ? (
            <Button
              size="sm"
              variant="outline"
              data-testid="setup-tool-toggle"
              aria-expanded={open}
              aria-controls={open ? panelId : undefined}
              aria-label={`${label} ${t(action)}`}
              onClick={() => setOpenId(open ? null : id)}
            >
              {t(action)}
              <ChevronDown className={cn("transition-transform", open && "rotate-180")} />
            </Button>
          ) : (
            <span />
          )}
        </div>
        {check && open ? (
          <div
            id={panelId}
            className="space-y-3 pr-4 pb-4 pl-[calc(var(--s4u)_+_26px_+_15px)] shadow-[inset_0_-1px_0_var(--line)] last:shadow-none max-sm:pl-4"
            data-testid="setup-tool-panel"
          >
            {check.message ? (
              <p className="t-2xs ink3 break-words">
                {status === "deferred" && check.message === t("setup.verifyOnSessionStart")
                  ? t("setup.neutralHint")
                  : check.message}
              </p>
            ) : null}
            {shadowedBroken > 0 ? (
              <p className="t-2xs ink3" data-testid="setup-broken-shadowed">
                {t("setup.brokenShadowed", { count: shadowedBroken })}
              </p>
            ) : null}
            <CheckDetails check={check} />
            {command ? (
              <div className="flex flex-wrap items-center gap-2">
                <code
                  className="t-2xs min-w-0 basis-full rounded-[var(--r-md)] bg-[var(--sunk)] px-3 py-2 font-mono break-all text-foreground"
                  data-testid="setup-tool-command"
                >
                  {command}
                </code>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => void copyWithFeedback(command, t("setup.commandCopied"))}
                >
                  <Copy /> {t("setup.copyCommand")}
                </Button>
                <Button size="sm" variant="outline" onClick={() => setFixing(check)}>
                  <SquareTerminal /> {t("setup.openTerminal")}
                </Button>
              </div>
            ) : null}
            {isProvider && check.installed ? (
              <ProviderCliUpdateRow providerId={id} installed={check.installed} />
            ) : null}
          </div>
        ) : null}
        {check?.sdkRequired === true && check.installed && <ClaudeSupportRow />}
      </Fragment>
    );
  };

  return (
    <>
      {unavailable ? (
        <div
          role="alert"
          data-testid="setup-status-error"
          className="mb-3 rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-4 py-3"
        >
          <p className="t-ui font-medium text-foreground">{t("setup.statusError")}</p>
          <p className="t-2xs mt-0.5 break-words text-muted-foreground">
            {t("setup.statusErrorHint")}
          </p>
        </div>
      ) : null}
      <div className="wlist" data-testid="setup-checklist">
        {sortedRows.map(renderRow)}
      </div>
      <div className="mt-2 flex items-center gap-3 pl-1">
        <p className="t-2xs ink3 min-w-0 flex-1" role="status" data-testid="setup-summary">
          {summary}
        </p>
        <Button size="sm" variant="ghost" disabled={rechecking} onClick={() => void recheck()}>
          <RefreshCw className={cn(rechecking && "animate-spin")} /> {t("setup.recheck")}
        </Button>
      </div>
      <SetupFixDialog check={fixing} onClose={closeFix} />
    </>
  );
}
