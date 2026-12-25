import type { BrokenExecutableCode, SetupCheck, SetupStatus } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import {
  Check,
  ChevronRight,
  Copy,
  Download,
  Loader2,
  LogIn,
  RefreshCw,
  TriangleAlert,
  Wrench,
  X,
} from "lucide-react";
import { Fragment, useState } from "react";
import { toast } from "sonner";
import { Badge, Button, Card, Chip, CommandPill, DsIcon } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { copyWithFeedback } from "@/lib/copy";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { setupKey, useSetupStatus, useSnapshotData } from "@/lib/queries";
import { isNeutralSetupCheck } from "@/lib/setup-compat";
import { cn } from "@/lib/utils";
import { ClaudeSupportRow } from "./claude-support";
import { fixLabelKey, SetupFixDialog } from "./fix-dialog";
import { ProviderCliUpdateRow } from "./provider-cli-update-row";

type RowState = SetupCheck["state"] | "checking";
type MarkResult = "ok" | "no" | "warn" | "idle" | "skip";

const PENDING_TOOLS: { id: string; label: string }[] = [
  { id: "gh", label: "GitHub CLI" },
  { id: "git", label: "git identity" },
  { id: "browser", label: "Browser for agents" },
];

const OPTIONAL_PROVIDER_IDS = new Set(["opencode", "cursor"]);

function markResult(state: RowState): MarkResult {
  if (state === "checking" || state === "unknown") return "idle";
  if (state === "ok") return "ok";
  if (state === "warning") return "warn";
  return "no";
}

function StateIcon({ state }: { state: RowState }) {
  const result = markResult(state);
  return (
    <span
      className="mk shrink-0 transition-all duration-[var(--dur-2)] ease-[var(--e-spring)]"
      data-r={result}
    >
      {state === "checking" ? (
        <Loader2 className="size-3.5 animate-spin" aria-hidden="true" />
      ) : state === "unknown" ? (
        <DsIcon name="info" size={14} />
      ) : state === "ok" ? (
        <Check className="size-4" strokeWidth={2.75} aria-hidden="true" />
      ) : state === "warning" ? (
        <TriangleAlert className="size-3.5" aria-hidden="true" />
      ) : (
        <X className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
      )}
    </span>
  );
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
    <details className="mt-1 text-2xs text-muted-foreground" data-testid="check-details">
      <summary className="cursor-pointer select-none">{t("setup.details")}</summary>
      {broken.length > 0 && (
        <>
          <p className="mt-1 break-words" data-testid="check-broken-guide">
            {t(check.installed ? "setup.brokenShadowedGuide" : "setup.brokenGuide")}
          </p>
          <ul className="mt-1 space-y-1" data-testid="check-broken-list">
            {broken.map((b) => {
              const code = b.code ?? "unknown";
              return (
                <li key={b.path} className="break-all" data-code={code}>
                  <Chip className="t-3xs mr-1 py-0 px-2 font-normal">
                    {t(BROKEN_CODE_LABEL[code])}
                  </Chip>
                  <code className="font-mono">{b.path}</code> {b.reason}
                  {b.target ? (
                    <>
                      : <code className="font-mono">{b.target}</code>
                    </>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </>
      )}
      {check.detail && (
        <pre className="mt-1 max-h-32 overflow-auto whitespace-pre-wrap break-all rounded bg-muted/50 p-2 font-mono">
          {check.detail}
        </pre>
      )}
    </details>
  );
}

function sortPrimaryRows<T extends { id: string }>(
  rows: readonly T[],
  registeredIds: readonly string[],
): T[] {
  const rank = ({ id }: T) => {
    const index = registeredIds.indexOf(id);
    return index < 0 ? registeredIds.length : index;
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
  const { data, isError } = useSetupStatus({ staleTime: 60_000 });
  const unavailable = isError && !data && !rechecking;
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const registered = useSnapshotData((s) => s.providers, undefined) ?? [];
  const registeredIds = registered.map((p) => p.id);
  const providerIds = new Set([...providers.map((p) => p.id), ...registeredIds]);
  const subscriptionIds = new Set(registered.filter((p) => p.loginCommand).map((p) => p.id));

  const recheck = async (focus?: SetupCheck) => {
    setRechecking(true);
    try {
      const next = await client.getSetupStatus({ refresh: true });
      queryClient.setQueryData<SetupStatus>(setupKey, next);
      const after = focus && next.checks.find((c) => c.id === focus.id);
      if (focus && after?.state === "ok") {
        toast.success(t("setup.readyToast", { label: focus.label }));
      }
    } catch {
      toast.error(t("setup.recheckError"), { description: t("setup.statusErrorHint") });
    } finally {
      setRechecking(false);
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

  const isPrimaryRow = (row: { id: string; check?: SetupCheck }): boolean => {
    if (OPTIONAL_PROVIDER_IDS.has(row.id)) return row.check?.state === "ok";
    return true;
  };

  const primaryRows = sortPrimaryRows(rows.filter(isPrimaryRow), registeredIds);
  const optionalRows = rows.filter((row) => !isPrimaryRow(row));
  const primaryFixableChecks = primaryRows
    .map((row) => row.check)
    .filter((check): check is SetupCheck =>
      Boolean(check && check.state !== "ok" && !isNeutralSetupCheck(check) && check.fix),
    );

  const renderRow = ({
    id,
    label,
    check: c,
  }: {
    id: string;
    label: string;
    check?: SetupCheck;
  }) => {
    const state: RowState = unavailable ? "unknown" : !c ? "checking" : c.state;
    const neutral = isNeutralSetupCheck(c);
    const needsAttention = state !== "ok" && state !== "checking" && !neutral;
    const neutralBadgeText = t("setup.verifyOnSessionStart");
    const brokenInstall = isBrokenInstall(c);
    const shadowedBroken = c?.installed === true ? brokenCopies(c).length : 0;
    const subtitle =
      state === "checking"
        ? t("setup.checking")
        : unavailable
          ? t("setup.statusUnknown")
          : neutral
            ? c?.message && c.message !== neutralBadgeText
              ? c.message
              : t("setup.neutralHint")
            : c?.message;

    return (
      <Fragment key={id}>
        <div
          className="wrow max-sm:flex max-sm:flex-wrap max-sm:gap-y-2"
          data-check={id}
          data-state={state}
        >
          <StateIcon state={state} />
          <div className="min-w-0 flex-1">
            <div className="t-ui flex flex-wrap items-center gap-2 font-medium text-foreground">
              <span>{label}</span>
              {subscriptionIds.has(id) ? (
                <Chip className="t-3xs py-px px-2 font-normal">
                  {t("setup.subscriptionCliTag")}
                </Chip>
              ) : providerIds.has(id) ? (
                <Chip className="t-3xs py-px px-2 font-normal">{t("setup.providerTag")}</Chip>
              ) : null}
              {neutral ? (
                <Badge tone="idle" icon="info" data-testid="setup-neutral-badge">
                  {neutralBadgeText}
                </Badge>
              ) : null}
              {brokenInstall ? (
                <Badge tone="failed" icon="warn" data-testid="setup-broken-badge">
                  {t("setup.brokenBadge")}
                </Badge>
              ) : null}
              {rechecking && c ? (
                <span
                  className="inline-flex items-center gap-1"
                  data-testid="setup-rechecking-badge"
                >
                  <Loader2
                    className="size-3 animate-spin text-muted-foreground"
                    aria-hidden="true"
                  />
                  <Badge tone="idle">{t("setup.checking")}</Badge>
                </span>
              ) : null}
            </div>
            <div
              className={cn(
                "t-2xs mt-0.5",
                needsAttention || neutral ? "break-words" : "truncate",
                state === "missing" || state === "error" ? "text-status-failed/90" : "ink3",
              )}
              title={c?.message}
            >
              {subtitle}
            </div>
            {c && shadowedBroken > 0 ? (
              <div className="t-2xs ink3 mt-0.5" data-testid="setup-broken-shadowed">
                {t("setup.brokenShadowed", { count: shadowedBroken })}
              </div>
            ) : null}
            {c && (needsAttention || shadowedBroken > 0) && <CheckDetails check={c} />}
          </div>
          {c?.fix && (needsAttention || neutral) ? (
            <div className="flex min-w-0 basis-full items-center gap-2 pl-10 sm:basis-auto sm:pl-0">
              <Button
                size="xs"
                variant="ghost"
                className="min-w-0 max-w-56 shrink font-mono text-muted-foreground"
                title={c.fix.command}
                onClick={() =>
                  void copyWithFeedback(c.fix?.command ?? "", t("setup.commandCopied"))
                }
              >
                <Copy /> <span className="truncate">{c.fix.command}</span>
              </Button>
              <Button
                size={neutral ? "xs" : "sm"}
                variant={neutral ? "outline" : "default"}
                onClick={() => setFixing(c)}
              >
                {c.fix.kind === "login" ? (
                  <LogIn />
                ) : c.fix.kind === "install" ? (
                  <Download />
                ) : (
                  <Wrench />
                )}
                {t(fixLabelKey[c.fix.kind])}
              </Button>
            </div>
          ) : (
            <span />
          )}
        </div>
        {id === "claude" && c?.installed && <ClaudeSupportRow />}
        {registeredIds.includes(id) && c?.installed ? (
          <ProviderCliUpdateRow providerId={id} installed={c.installed} />
        ) : null}
      </Fragment>
    );
  };

  return (
    <>
      {unavailable ? (
        <div
          role="alert"
          data-testid="setup-status-error"
          className="mb-[var(--s4u)] flex items-start gap-[var(--s2_5u)] rounded-[var(--r-lg)] border border-destructive/40 bg-destructive/5 px-[var(--s4u)] py-[var(--s3_5u)] text-[length:var(--t-body)]"
        >
          <TriangleAlert
            className="mt-[var(--s0_5u)] size-4 shrink-0 text-destructive"
            aria-hidden="true"
          />
          <div className="min-w-0">
            <p className="font-medium text-foreground">{t("setup.statusError")}</p>
            <p className="mt-[var(--s0_5u)] text-[length:var(--t-2xs)] break-words text-muted-foreground">
              {t("setup.statusErrorHint")}
            </p>
          </div>
        </div>
      ) : null}
      <div className="wlist ds-card-enter" data-testid="setup-checklist">
        {primaryRows.map(renderRow)}
      </div>
      {optionalRows.length > 0 ? (
        <details className="wlist ds-card-enter group mt-3" data-testid="setup-optional-providers">
          <summary className="wrow cursor-pointer list-none select-none text-muted-foreground transition-colors hover:bg-[var(--s2)]/40 hover:text-foreground [&::-webkit-details-marker]:hidden">
            <ChevronRight
              className="ic size-4 shrink-0 transition-transform duration-[var(--dur-2)] ease-[var(--e-spring)] group-open:rotate-90"
              aria-hidden="true"
            />
            <span className="t-ui font-medium text-foreground">{t("setup.optionalProviders")}</span>
            <Chip
              className="t-3xs py-px px-2 tabular-nums"
              data-testid="setup-optional-providers-count"
            >
              {optionalRows.length}
            </Chip>
          </summary>
          <div className="border-t border-[var(--line)]">{optionalRows.map(renderRow)}</div>
        </details>
      ) : null}
      {data && !data.ready ? (
        <Card
          className="mt-4 p-4"
          style={{
            boxShadow:
              "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--failed) 32%, transparent)",
          }}
          data-testid="setup-no-providers-notice"
        >
          <div className="flex items-start gap-2.5">
            <DsIcon name="warn" size={16} className="mt-0.5 shrink-0 text-[var(--failed)]" />
            <p className="t-2xs ink2 leading-relaxed">
              {t("setup.noProvidersBefore")}
              <strong>{t("setup.skip")}</strong>
              {t("setup.noProvidersAfter")}
            </p>
          </div>
        </Card>
      ) : data && primaryFixableChecks.length > 0 ? (
        <div
          className="banner mt-4 rounded-[var(--r-lg)]"
          style={{
            boxShadow:
              "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--needs) 32%, transparent)",
          }}
          data-testid="setup-terminal-hint"
        >
          {primaryFixableChecks.slice(0, 2).map((check) => (
            <div key={check.id} className="banner-row flex-wrap sm:flex-nowrap">
              <Chip tone="needs" icon="terminal" className="shrink-0">
                {t("setup.terminalChip")}
              </Chip>
              <span className="txt">{check.label}</span>
              <CommandPill>$ {check.fix?.command}</CommandPill>
              <Button
                size="xs"
                variant="outline"
                onClick={() =>
                  void copyWithFeedback(check.fix?.command ?? "", t("setup.commandCopied"))
                }
              >
                <Copy /> {t("setup.copy")}
              </Button>
            </div>
          ))}
        </div>
      ) : null}
      <div className="mt-4 flex items-start gap-4">
        <p className="t-2xs ink3 max-w-[62ch] flex-1">{t("setup.recheckFootnote")}</p>
        <Button size="xs" variant="outline" disabled={rechecking} onClick={() => void recheck()}>
          <RefreshCw className={cn(rechecking && "animate-spin")} /> {t("setup.recheck")}
        </Button>
      </div>
      <SetupFixDialog check={fixing} onClose={closeFix} />
    </>
  );
}
