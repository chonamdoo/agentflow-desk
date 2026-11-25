import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useRouterState } from "@tanstack/react-router";
import { AlertCircle, AlertTriangle, Lock, Search, Shield, Square } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { type BotsStatusPayload, postToggleEstop } from "@/components/bots/bots-api";
import { Hotkey } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { isMockMode, serverOrigin } from "@/lib/api";
import { statusTone } from "@/lib/format";
import { useSnapshot } from "@/lib/queries";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";

const BOTS_STATUS_KEY = ["shell", "bots-status"] as const;

async function fetchShellBotsStatus(): Promise<BotsStatusPayload | null> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/status`, { credentials: "include" });
    if (!res.ok) return null;
    return (await res.json()) as BotsStatusPayload;
  } catch {
    return null;
  }
}

export function AmbientTopBar({
  enableLiveEstopStatus = !isMockMode && import.meta.env.MODE !== "test",
}: {
  enableLiveEstopStatus?: boolean;
}) {
  const { data: snapshot } = useSnapshot();
  const queryClient = useQueryClient();
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const [estopDialogOpen, setEstopDialogOpen] = useState(false);
  const [releaseConfirmed, setReleaseConfirmed] = useState(false);
  const [estopBusy, setEstopBusy] = useState(false);
  const [localEstopOverride, setLocalEstopOverride] = useState<boolean | null>(null);

  const botsStatus = useQuery({
    queryKey: BOTS_STATUS_KEY,
    queryFn: fetchShellBotsStatus,
    enabled: enableLiveEstopStatus,
    staleTime: 15_000,
    retry: false,
  });

  const estopActive = localEstopOverride ?? botsStatus.data?.estop ?? false;
  const openInbox = snapshot?.inbox.filter((i) => i.status === "open") ?? [];
  const runningCount =
    snapshot?.sessions.filter(
      (s) => !s.archivedAt && s.role === "agent" && statusTone[s.status] === "running",
    ).length ?? 0;
  const afHold = snapshot?.af?.hold ?? null;
  const scopeGrades =
    snapshot?.af?.projects
      ?.map((p) => (p as { scope?: { grade?: string } }).scope?.grade)
      .filter((g): g is string => Boolean(g)) ?? [];
  const limitedGrade = scopeGrades.find((g) => g === "C" || g === "D") ?? null;

  const openEstopDialog = () => {
    setReleaseConfirmed(false);
    setEstopDialogOpen(true);
  };

  const handleToggleEstop = async (nextActive: boolean) => {
    setEstopBusy(true);
    try {
      const result = await postToggleEstop(
        nextActive,
        nextActive ? "shell_ambient_estop_engage" : "shell_ambient_estop_release",
      );
      if (!result.ok) {
        toast.error(nextActive ? "Could not engage E-Stop" : "Could not release E-Stop", {
          description: result.error,
        });
        return;
      }
      setLocalEstopOverride(result.estop);
      void queryClient.invalidateQueries({ queryKey: BOTS_STATUS_KEY });
      setEstopDialogOpen(false);
      setReleaseConfirmed(false);
      toast[result.estop ? "warning" : "success"](
        result.estop ? "Global E-Stop engaged" : "Global E-Stop released",
      );
    } finally {
      setEstopBusy(false);
    }
  };

  return (
    <>
      <div
        data-testid="ambient-bar"
        data-estop={estopActive ? "active" : "idle"}
        className={cn(
          "hidden shrink-0 items-center gap-2.5 border-b px-4 text-xs sm:flex sm:h-10",
          estopActive
            ? "border-[color-mix(in_oklch,var(--failed,var(--status-failed))_44%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_10%,var(--s1,var(--card)))]"
            : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]",
        )}
      >
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
          {estopActive ? (
            <span
              data-testid="ambient-estop-latched"
              className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-2xs font-semibold text-[var(--failed,var(--status-failed))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed,var(--status-failed))_36%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_14%,transparent)]"
            >
              <AlertTriangle className="size-3 shrink-0" />
              <span>E-Stop latched</span>
            </span>
          ) : (
            <span className="inline-flex items-center gap-1.5 text-2xs text-muted-foreground tabular-nums">
              <span
                className="size-1.5 rounded-full"
                style={{
                  background:
                    runningCount > 0
                      ? "var(--running, var(--status-running))"
                      : "var(--done, var(--status-done))",
                }}
              />
              <span>{runningCount > 0 ? `${runningCount} working` : "Ready"}</span>
            </span>
          )}

          {openInbox.length > 0 && (
            <Link
              to="/inbox"
              data-testid="ambient-needs-you"
              className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-2xs font-semibold tabular-nums transition-opacity hover:opacity-90"
              style={{
                color: "var(--needs, var(--status-waiting))",
                background:
                  "color-mix(in oklch, var(--needs, var(--status-waiting)) 14%, transparent)",
                boxShadow:
                  "inset 0 0 0 1px color-mix(in oklch, var(--needs, var(--status-waiting)) 30%, transparent)",
              }}
            >
              <AlertCircle className="size-3 shrink-0" />
              <span>Needs you · {openInbox.length}</span>
            </Link>
          )}

          {afHold && (
            <span
              data-testid="ambient-hold-chip"
              className="inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-mono text-3xs font-medium"
              style={{
                color: "var(--needs, var(--status-waiting))",
                background:
                  "color-mix(in oklch, var(--needs, var(--status-waiting)) 12%, transparent)",
                boxShadow:
                  "inset 0 0 0 1px color-mix(in oklch, var(--needs, var(--status-waiting)) 28%, transparent)",
              }}
            >
              Hold · {afHold.mode}
            </span>
          )}

          {limitedGrade && (
            <span
              data-testid="ambient-scope-grade"
              title="이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다."
              className="hidden items-center gap-1 rounded-full px-2 py-0.5 font-mono text-3xs lg:inline-flex"
              style={{
                color: "var(--refusal, var(--muted-foreground))",
                background:
                  "color-mix(in oklch, var(--refusal, var(--muted-foreground)) 12%, transparent)",
                boxShadow:
                  "inset 0 0 0 1px color-mix(in oklch, var(--refusal, var(--muted-foreground)) 26%, transparent)",
              }}
            >
              <Shield className="size-3 shrink-0" />
              <span>Grade {limitedGrade}</span>
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          <button
            type="button"
            data-testid="ambient-palette-trigger"
            onClick={() => openPalette(true)}
            className="inline-flex h-7 items-center gap-1.5 rounded-md bg-[var(--s2,var(--secondary))] px-2.5 text-2xs font-medium text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line-2,var(--border))] transition-colors hover:bg-[var(--s3,var(--accent))]"
          >
            <Search className="size-3 text-muted-foreground" />
            <Hotkey keys={formatCombo(shortcut("palette").combo)} />
          </button>

          <button
            type="button"
            data-testid="ambient-estop-btn"
            onClick={openEstopDialog}
            disabled={estopBusy}
            className={cn(
              "inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-2xs font-semibold transition-colors",
              estopActive
                ? "bg-[var(--failed,var(--status-failed))] text-white shadow-xs hover:opacity-90"
                : "text-[var(--failed,var(--status-failed))] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_14%,transparent)] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed,var(--status-failed))_38%,transparent)] hover:bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_22%,transparent)]",
            )}
          >
            <Square className="size-2.5 fill-current" />
            <span>{estopActive ? "Release E-Stop" : "E-Stop"}</span>
          </button>
        </div>
      </div>

      <Dialog open={estopDialogOpen} onOpenChange={setEstopDialogOpen}>
        <DialogContent data-testid="ambient-estop-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2 text-[var(--failed,var(--status-failed))]">
              <AlertTriangle className="size-4 shrink-0" />
              {estopActive ? "Global E-Stop active (latched)" : "Engage Global E-Stop"}
            </DialogTitle>
            <DialogDescription>
              {estopActive
                ? "Pending approvals, channel tickets, and broker tokens are voided. Releasing requires two explicit steps."
                : "Immediately halts all bot turns, broker tokens, and routine dispatches. Fail-closed across restarts."}
            </DialogDescription>
          </DialogHeader>

          <div className="rounded-lg border border-border bg-[var(--sunk,var(--muted))] p-3 text-xs text-muted-foreground">
            <div className="font-medium text-foreground">Safety boundary</div>
            <p className="mt-1 leading-relaxed">
              Global E-Stop never mutates the <code className="font-mono">af</code> ledger directly.
              Coding run cancellation is performed strictly via{" "}
              <code className="font-mono">af abort</code>.
            </p>
          </div>

          {estopActive ? (
            <div className="space-y-2.5">
              <Button
                type="button"
                variant={releaseConfirmed ? "secondary" : "outline"}
                className="w-full justify-start"
                data-testid="ambient-estop-step1"
                onClick={() => setReleaseConfirmed((v) => !v)}
              >
                {releaseConfirmed
                  ? "Step 1 confirmed — intent verified"
                  : "Step 1 — Confirm intent to release E-Stop"}
              </Button>
              <Button
                type="button"
                variant="destructive"
                className="w-full"
                data-testid="ambient-estop-step2"
                disabled={!releaseConfirmed || estopBusy}
                onClick={() => void handleToggleEstop(false)}
              >
                <Lock className="size-3.5" />
                Step 2 — Release E-Stop
              </Button>
            </div>
          ) : (
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                disabled={estopBusy}
                onClick={() => setEstopDialogOpen(false)}
              >
                Cancel
              </Button>
              <Button
                type="button"
                variant="destructive"
                data-testid="ambient-estop-confirm"
                disabled={estopBusy}
                onClick={() => void handleToggleEstop(true)}
              >
                <Square className="size-3 fill-current" />
                Engage E-Stop
              </Button>
            </DialogFooter>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}

function footerHint(pathname: string): string {
  if (pathname === "/") {
    return "Orchestrator is read-only · code changes happen in worker sessions";
  }
  if (pathname.startsWith("/search")) {
    return "Search is read-only · includes archived sessions";
  }
  if (pathname.endsWith("/new")) {
    return "Draft session · nothing is created until you send";
  }
  return "Single-core ledger verified · UI never invents state";
}

export function AmbientStatusFooter() {
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const socket = useConnectionStore((s) => s.socket);
  return (
    <footer
      data-testid="ambient-footer"
      className="hidden h-7 shrink-0 items-center justify-between gap-3 border-t border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-4 font-mono text-3xs text-muted-foreground sm:flex"
    >
      <span className="truncate">{footerHint(pathname)}</span>
      <span className="shrink-0 opacity-75">
        {socket === "open" ? "live" : socket === "connecting" ? "connecting" : "offline"}
      </span>
    </footer>
  );
}
