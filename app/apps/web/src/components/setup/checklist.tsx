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
  TriangleAlert,
  Wrench,
  X,
} from "lucide-react";
import { Fragment, useState } from "react";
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
import { useClient } from "@/lib/api";
import { copyWithFeedback } from "@/lib/copy";
import { platform } from "@/lib/platform";
import { useSetupStatus, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { ClaudeSupportRow } from "./claude-support";

type RowState = SetupCheck["state"] | "checking";

/** Placeholder rows while the first detection runs. */
const PENDING: { id: string; label: string }[] = [
  { id: "claude", label: "Claude Code" },
  { id: "codex", label: "Codex" },
  { id: "agy", label: "Antigravity (agy)" },
  { id: "gh", label: "GitHub CLI" },
  { id: "git", label: "git identity" },
  { id: "browser", label: "Browser for agents" },
];

const PRIMARY_CHECK_IDS = new Set(["claude", "codex", "agy", "gh", "git", "browser", "node"]);

const OPTIONAL_PROVIDER_IDS = new Set(["opencode", "cursor", "gemini"]);

const fixLabel: Record<NonNullable<SetupCheck["fix"]>["kind"], string> = {
  install: "Install",
  login: "Sign in",
  upgrade: "Upgrade",
  configure: "Set up",
};

function StateIcon({ state }: { state: RowState }) {
  const base =
    "flex size-[26px] shrink-0 items-center justify-center rounded-full transition-all duration-300";
  if (state === "checking")
    return (
      <span className={cn(base, "border border-border")}>
        <Loader2 className="size-3.5 animate-spin text-muted-foreground" />
      </span>
    );
  if (state === "ok")
    return (
      <span className={cn(base, "bg-status-done/15 text-status-done")}>
        <Check className="size-3.5" strokeWidth={3} />
      </span>
    );
  if (state === "warning")
    return (
      <span className={cn(base, "bg-status-waiting/15 text-status-waiting")}>
        <TriangleAlert className="size-3.5" />
      </span>
    );
  return (
    <span className={cn(base, "bg-status-failed/12 text-status-failed")}>
      <X className="size-3.5" strokeWidth={3} />
    </span>
  );
}

/**
 * What lies behind a check's message: copies of the tool that were found but do not run, and
 * the underlying error. Collapsed by default; nothing when the check has neither.
 */
function CheckDetails({ check }: { check: SetupCheck }) {
  const broken = check.broken ?? [];
  if (broken.length === 0 && !check.detail) return null;
  return (
    <details className="mt-1 text-2xs text-muted-foreground" data-testid="check-details">
      <summary className="cursor-pointer select-none">Details</summary>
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
      if (focus && after?.state === "ok") toast.success(`${focus.label} is ready`);
    } catch (e) {
      toast.error("Couldn't re-check", { description: (e as Error).message });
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
    // A check that isn't ok shows its whole reason: that's what the user needs to read.
    const needsAttention = state !== "ok" && state !== "checking";
    return (
      <Fragment key={id}>
        {/* On phones the fix actions wrap onto their own line, under the reason. */}
        <div
          className="flex flex-wrap items-center gap-x-3.5 gap-y-2 px-5 py-3.5 sm:flex-nowrap"
          data-check={id}
        >
          <StateIcon state={state} />
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 text-[13.5px] font-medium">
              {label}
              {providerIds.has(id) ? (
                <span className="rounded-full bg-[var(--s2,var(--muted))] px-2 py-px text-3xs font-normal text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
                  provider
                </span>
              ) : null}
            </div>
            <div
              className={cn(
                "text-2xs",
                needsAttention ? "break-words" : "truncate",
                state === "missing" || state === "error"
                  ? "text-status-failed/90"
                  : "text-muted-foreground",
              )}
              title={c?.message}
            >
              {state === "checking" ? "Checking…" : c?.message}
            </div>
            {c && needsAttention && <CheckDetails check={c} />}
          </div>
          {c?.fix && needsAttention && (
            <div className="flex min-w-0 basis-full items-center gap-1.5 pl-9 sm:basis-auto sm:pl-0">
              <Button
                size="xs"
                variant="ghost"
                className="min-w-0 max-w-56 shrink font-mono text-muted-foreground"
                title={c.fix.command}
                onClick={() => void copyWithFeedback(c.fix?.command ?? "", "Command copied")}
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
                {fixLabel[c.fix.kind]}
              </Button>
            </div>
          )}
        </div>
        {id === "claude" && c?.installed && <ClaudeSupportRow />}
      </Fragment>
    );
  };

  return (
    <>
      <div
        className="divide-y divide-border overflow-hidden rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
        data-testid="setup-checklist"
      >
        {primaryRows.map(renderRow)}
      </div>
      {optionalRows.length > 0 ? (
        <details
          className="group mt-3 overflow-hidden rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
          data-testid="setup-optional-providers"
        >
          <summary className="flex cursor-pointer list-none select-none items-center justify-between gap-2 px-5 py-3 text-xs font-medium text-muted-foreground hover:text-foreground [&::-webkit-details-marker]:hidden">
            <span className="flex items-center gap-1.5">
              <ChevronRight
                className="size-3.5 shrink-0 transition-transform group-open:rotate-90"
                aria-hidden="true"
              />
              <span>Optional providers (OpenCode, Cursor, Gemini CLI)</span>
            </span>
            <span
              className="rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 text-2xs tabular-nums text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]"
              data-testid="setup-optional-providers-count"
            >
              {optionalRows.length}
            </span>
          </summary>
          <div className="divide-y divide-border border-t border-border">
            {optionalRows.map(renderRow)}
          </div>
        </details>
      ) : null}
      <div className="mt-3 flex items-start gap-3">
        <p className="flex-1 text-2xs text-muted-foreground">
          AgentFlow reuses your existing logins and never stores provider or GitHub credentials. At
          least one agent provider is required; GitHub is recommended.
        </p>
        <Button size="xs" variant="outline" disabled={rechecking} onClick={() => void recheck()}>
          <RefreshCw className={cn(rechecking && "animate-spin")} /> Re-check
        </Button>
      </div>
      <Dialog open={fixing !== null} onOpenChange={(o) => !o && closeFix()}>
        <DialogContent className="sm:max-w-2xl">
          <DialogHeader>
            <DialogTitle>
              {fixing?.fix ? fixLabel[fixing.fix.kind] : ""} · {fixing?.label}
            </DialogTitle>
            <DialogDescription>
              {fixing?.fix?.kind === "login"
                ? "Runs the tool's own login. Finish in your browser, then close this window."
                : "Runs the command in a terminal on this machine. Close this window when it's done."}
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
                Install guide
              </Button>
            ) : (
              <span />
            )}
            <Button onClick={closeFix}>Done, re-check</Button>
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}
