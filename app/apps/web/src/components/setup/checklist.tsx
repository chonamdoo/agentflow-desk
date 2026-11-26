import type { SetupCheck, SetupStatus } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import {
  Check,
  ChevronRight,
  Copy,
  Download,
  Loader2,
  LogIn,
  RefreshCw,
  Terminal,
  TriangleAlert,
  Wrench,
  X,
} from "lucide-react";
import { type CSSProperties, Fragment, useState } from "react";
import { toast } from "sonner";
import { TerminalView } from "@/components/on-demand";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { PROVIDER_NAMES } from "@/components/usage/format";
import { useClient } from "@/lib/api";
import { copyWithFeedback } from "@/lib/copy";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useSetupStatus, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { ClaudeSupportRow } from "./claude-support";

type RowState = SetupCheck["state"] | "checking";
type MarkResult = "ok" | "no" | "warn" | "idle" | "skip";

const PENDING: { id: string; label: string }[] = [
  { id: "claude", label: "Claude Code" },
  { id: "codex", label: "Codex" },
  { id: "agy", label: PROVIDER_NAMES.agy ?? "agy" },
  { id: "gh", label: "GitHub CLI" },
  { id: "git", label: "git identity" },
  { id: "browser", label: "Browser for agents" },
];

const PRIMARY_CHECK_IDS = new Set(["claude", "codex", "agy", "gh", "git", "browser", "node"]);

const OPTIONAL_PROVIDER_IDS = new Set(["opencode", "cursor"]);

const fixLabelKey: Record<NonNullable<SetupCheck["fix"]>["kind"], MessageKey> = {
  install: "setup.fix.install",
  login: "setup.fix.login",
  upgrade: "setup.fix.upgrade",
  configure: "setup.fix.configure",
};

function markResult(state: RowState): MarkResult {
  if (state === "checking") return "idle";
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
      ) : state === "ok" ? (
        <Check className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
      ) : state === "warning" ? (
        <TriangleAlert className="size-3.5" aria-hidden="true" />
      ) : (
        <X className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
      )}
    </span>
  );
}

/**
 * What lies behind a check's message: copies of the tool that were found but do not run, and
 * the underlying error. Collapsed by default; nothing when the check has neither.
 */
function CheckDetails({ check }: { check: SetupCheck }) {
  const { t } = useI18n();
  const broken = check.broken ?? [];
  if (broken.length === 0 && !check.detail) return null;
  return (
    <details className="mt-1 text-2xs text-muted-foreground" data-testid="check-details">
      <summary className="cursor-pointer select-none">{t("setup.details")}</summary>
      {broken.length > 0 && (
        <ul className="mt-1 space-y-1">
          {broken.map((b) => (
            <li key={b.path} className="break-all">
              <code className="font-mono">{b.path}</code> {b.reason}
              {b.target ? (
                <>
                  : <code className="font-mono">{b.target}</code>
                </>
              ) : null}
            </li>
          ))}
        </ul>
      )}
      {check.detail && (
        <pre className="mt-1 max-h-32 overflow-auto whitespace-pre-wrap break-all rounded bg-muted/50 p-2 font-mono">
          {check.detail}
        </pre>
      )}
    </details>
  );
}

/** Live setup status, shared by the checklist, the setup page and the model picker. */
export { useSetupStatus };

/** First-run checklist (§14): parallel checks with live ticks; one fix per failed check. */
export function SetupChecklist() {
  const client = useClient();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const [fixing, setFixing] = useState<SetupCheck | null>(null);
  const [rechecking, setRechecking] = useState(false);
  const { data } = useSetupStatus();
  // Rows for the agent providers the runner loaded carry a "provider" tag (data, not ids).
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const providerIds = new Set(providers.map((p) => p.id));

  const recheck = async (focus?: SetupCheck) => {
    setRechecking(true);
    try {
      const next = await client.getSetupStatus({ refresh: true });
      queryClient.setQueryData<SetupStatus>(["setup"], next);
      const after = focus && next.checks.find((c) => c.id === focus.id);
      if (focus && after?.state === "ok") {
        toast.success(t("setup.readyToast", { label: focus.label }));
      }
    } catch (e) {
      toast.error(t("setup.recheckError"), { description: (e as Error).message });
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
    : PENDING;

  const isPrimaryRow = (row: { id: string; check?: SetupCheck }): boolean => {
    if (PRIMARY_CHECK_IDS.has(row.id)) return true;
    if (OPTIONAL_PROVIDER_IDS.has(row.id)) return row.check?.state === "ok";
    return true;
  };

  const primaryRows = rows.filter(isPrimaryRow);
  const optionalRows = rows.filter((row) => !isPrimaryRow(row));
  const primaryFixableChecks = primaryRows
    .map((row) => row.check)
    .filter((check): check is SetupCheck => Boolean(check && check.state !== "ok" && check.fix));

  const renderRow = ({
    id,
    label,
    check: c,
  }: {
    id: string;
    label: string;
    check?: SetupCheck;
  }) => {
    const state: RowState = !c || rechecking ? "checking" : c.state;
    const needsAttention = state !== "ok" && state !== "checking";
    return (
      <Fragment key={id}>
        <div className="wrow max-sm:flex max-sm:flex-wrap max-sm:gap-y-2" data-check={id}>
          <StateIcon state={state} />
          <div className="min-w-0 flex-1">
            <div className="t-ui flex items-center gap-2 font-medium text-foreground">
              <span>{label}</span>
              {providerIds.has(id) ? (
                <span className="t-3xs ink4 font-normal">{t("setup.providerTag")}</span>
              ) : null}
            </div>
            <div
              className={cn(
                "t-2xs mt-0.5",
                needsAttention ? "break-words" : "truncate",
                state === "missing" || state === "error" ? "text-status-failed/90" : "ink3",
              )}
              title={c?.message}
            >
              {state === "checking" ? t("setup.checking") : c?.message}
            </div>
            {c && needsAttention && <CheckDetails check={c} />}
          </div>
          {c?.fix && needsAttention ? (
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
              <Button size="sm" onClick={() => setFixing(c)}>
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
      </Fragment>
    );
  };

  return (
    <>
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
            <span
              className="chip t-3xs py-px px-2 tabular-nums"
              data-testid="setup-optional-providers-count"
            >
              {optionalRows.length}
            </span>
          </summary>
          <div className="border-t border-[var(--line)]">{optionalRows.map(renderRow)}</div>
        </details>
      ) : null}
      {data && !data.ready ? (
        <div
          className="card mt-4 p-4"
          style={{
            boxShadow:
              "inset 0 1px 0 var(--hl), inset 0 0 0 1px color-mix(in oklch, var(--failed) 32%, transparent)",
          }}
          data-testid="setup-no-providers-notice"
        >
          <div className="flex items-start gap-2.5">
            <TriangleAlert
              className="mt-0.5 size-4 shrink-0 text-[var(--failed)]"
              aria-hidden="true"
            />
            <p className="t-2xs ink2 leading-relaxed">
              {t("setup.noProvidersBefore")}
              <strong>{t("setup.skip")}</strong>
              {t("setup.noProvidersAfter")}
            </p>
          </div>
        </div>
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
              <span
                className="chip shrink-0"
                data-tone=""
                style={{ "--tone": "var(--needs)" } as CSSProperties}
              >
                <Terminal className="size-3.5" aria-hidden="true" />
                <span>{t("setup.terminalChip")}</span>
              </span>
              <span className="txt">{check.label}</span>
              <code className="cmd">$ {check.fix?.command}</code>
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
      <Dialog open={fixing !== null} onOpenChange={(o) => !o && closeFix()}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>
              {fixing?.fix ? t(fixLabelKey[fixing.fix.kind]) : ""} · {fixing?.label}
            </DialogTitle>
            <DialogDescription>
              {fixing?.fix?.kind === "login" ? t("setup.fixLoginDesc") : t("setup.fixCommandDesc")}
            </DialogDescription>
          </DialogHeader>
          <div className="h-64 overflow-hidden rounded-lg border border-border">
            {fixing && <TerminalView sessionId={null} command={fixing.fix?.command} ephemeral />}
          </div>
          <div className="flex items-center justify-between">
            {fixing?.fix?.url ? (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => fixing.fix?.url && platform.openExternal(fixing.fix.url)}
              >
                {t("setup.installGuide")}
              </Button>
            ) : (
              <span />
            )}
            <Button onClick={closeFix}>{t("setup.doneRecheck")}</Button>
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}
