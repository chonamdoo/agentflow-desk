import type {
  FactoryDrainStatus,
  GlobalStopSetting,
  KillSwitchMode,
  KillSwitchResponse,
  ProjectStopSetting,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, Play, Power } from "lucide-react";
import { type ReactNode, useState } from "react";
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
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useClient } from "@/lib/api";
import { factoryKeys, latestGlobalStopSetting } from "@/lib/factory";
import { useI18n } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";

type Scope = { projectId: string } | "global";
/** What the confirmation asks about. */
type Confirm = "drain" | "now" | "release";

/** The drain's optional time limit, in minutes ("none": no limit). */
const LIMITS = [
  { value: "none", label: "No time limit" },
  { value: "30", label: "30 minutes" },
  { value: "60", label: "1 hour" },
  { value: "120", label: "2 hours" },
  { value: "240", label: "4 hours" },
] as const;

const COPY: Record<
  Confirm,
  { title: (global: boolean) => string; body: (global: boolean) => string }
> = {
  drain: {
    title: () => "Finish current work, then stop?",
    body: () =>
      "The factory takes on no new work: no new issues, builds or scout rounds. Work in flight carries on until it merges, fails or needs you, with the usual checks; then the factory stops by itself. Queued items stay queued.",
  },
  now: {
    title: (global) => (global ? "Stop every project's factory now?" : "Stop this factory now?"),
    body: (global) =>
      global
        ? "Turn on the stop setting for all projects. Check each running job for its status."
        : "This stops the loop and every factory session in this project immediately. Items being built go back to the backlog; open PRs stay open.",
  },
  release: {
    title: (global) => (global ? "Let factories run again?" : "Release the kill switch?"),
    body: () =>
      "The loop picks up backlog items again within your limits. A paused loop stays paused until you resume it.",
  },
};

function toastResult(res: KillSwitchResponse, mode: KillSwitchMode | "off") {
  if (res.draining) {
    const n = res.inFlight;
    toast.success("Finishing current work", {
      description: `${n} item${n === 1 ? "" : "s"} in flight; the factory stops once ${n === 1 ? "it finishes" : "they finish"}.`,
    });
  } else if (res.on && mode === "drain") {
    toast.warning("Factory stopped", { description: "Nothing was in flight." });
  } else if (res.on) {
    const n = res.stoppedSessions.length;
    toast.warning("Factory stopped", {
      description: `${n} factory session${n === 1 ? "" : "s"} halted.`,
    });
  } else toast.success("Factory resumed");
}

/**
 * The kill switch (§10.1) with a confirmation: one project's, or every project's (`global`).
 * A project's offers **Finish current work, then stop** (a drain, first) and **Stop now**; while
 * it drains, **Resume** and **Stop now**; once stopped, **Release kill switch**. The global
 * switch only stops now.
 */
export function KillSwitchButton({
  scope,
  on,
  revision,
  drain = null,
  paused = false,
  size = "sm",
}: {
  scope: Scope;
  /** The switch's current state. */
  on: boolean;
  revision?: number;
  /** The drain in progress (`FactoryStatus.drain`). */
  drain?: FactoryDrainStatus | null;
  /**
   * The loop is paused too: Resume during the drain then resumes the loop, which ends both the
   * pause and the drain (the panel's own Resume is hidden while draining).
   */
  paused?: boolean;
  size?: "sm" | "xs";
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const global = scope === "global";
  const projectId = scope === "global" ? null : scope.projectId;
  const [prompt, setPrompt] = useState<{
    action: Confirm;
    revision?: number;
    client: typeof client;
    projectId: string | null;
  } | null>(null);
  const confirm =
    prompt?.client === client && prompt.projectId === projectId ? prompt.action : null;
  const [limit, setLimit] = useState<string>("none");
  const kill = useMutation({
    mutationFn: (req: {
      on: boolean;
      revision?: number;
      mode?: KillSwitchMode;
      drainLimitMin?: number | null;
    }): Promise<GlobalStopSetting | ProjectStopSetting | KillSwitchResponse> => {
      if (scope === "global") {
        if (req.on) return client.factory.setGlobalKillSwitch({ active: true });
        return client.factory.setGlobalKillSwitch(
          req.revision === undefined
            ? { on: false }
            : { active: false, expectedRevision: req.revision },
        );
      }
      return client.factory.killSwitch(scope, req.on, {
        mode: req.mode,
        drainLimitMin: req.drainLimitMin,
      });
    },
    onSuccess: async (res, req) => {
      if ("killSwitch" in res) {
        await queryClient.cancelQueries({ queryKey: factoryKeys.globalSwitch });
        queryClient.setQueryData<GlobalStopSetting>(factoryKeys.globalSwitch, (previous) =>
          latestGlobalStopSetting(previous, res),
        );
        toast.success(res.killSwitch ? "Global stop setting is on" : "Global stop setting is off");
      } else if ("state" in res) {
        toast.success(
          res.state === "stopped" ? "Project stop setting is on" : "Project stop setting is off",
        );
      } else toastResult(res, req.on ? (req.mode ?? "now") : "off");
    },
    onError: (e) =>
      toast.error(global ? "Check the global stop setting" : "Couldn't change the kill switch", {
        description: e.message,
      }),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
      if (global) void queryClient.invalidateQueries({ queryKey: snapshotKey });
    },
  });
  const resumeLoop = useMutation({
    mutationFn: () => client.factory.resume(typeof scope === "string" ? "" : scope.projectId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
      toast.success("Factory resumed");
    },
    onError: (e) => toast.error("Couldn't resume", { description: e.message }),
  });
  const busy = kill.isPending || resumeLoop.isPending;
  const act = (which: Confirm) => {
    if (which === "release") kill.mutate({ on: false, revision: prompt?.revision });
    else if (which === "now") kill.mutate({ on: true, mode: "now" });
    else kill.mutate({ on: true, mode: "drain", drainLimitMin: limit === "none" ? null : +limit });
  };
  const ask = (which: Confirm) => {
    if (which === "drain") setLimit("none");
    setPrompt({ action: which, revision, client, projectId });
  };

  let controls: ReactNode;
  if (on) {
    controls = (
      <Button
        size={size}
        variant="outline"
        disabled={kill.isPending}
        onClick={() => ask("release")}
      >
        <Power /> {global ? "Release global kill switch" : "Release kill switch"}
      </Button>
    );
  } else if (global) {
    controls = (
      <Button
        size={size}
        variant="destructive"
        disabled={kill.isPending}
        onClick={() => ask("now")}
      >
        <Power /> Stop every factory
      </Button>
    );
  } else if (drain) {
    controls = (
      <>
        <Button
          size={size}
          disabled={busy}
          onClick={() => (paused ? resumeLoop.mutate() : kill.mutate({ on: false }))}
          title={
            paused
              ? "Cancel the drain and the pause: the factory takes on new work again"
              : "Cancel the drain: the factory takes on new work again"
          }
          data-testid="factory-drain-resume"
        >
          <Play /> Resume
        </Button>
        <Button size={size} variant="destructive" disabled={busy} onClick={() => ask("now")}>
          <Power /> Stop now
        </Button>
      </>
    );
  } else {
    controls = (
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button size={size} variant="destructive" disabled={kill.isPending}>
            <Power /> Kill switch <ChevronDown aria-hidden />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-72">
          <DropdownMenuItem onSelect={() => ask("drain")} data-testid="kill-switch-drain">
            <div>
              <div className="font-medium">Finish current work, then stop</div>
              <div className="text-2xs text-muted-foreground">
                Nothing new starts; work in flight finishes first.
              </div>
            </div>
          </DropdownMenuItem>
          <DropdownMenuItem
            onSelect={() => ask("now")}
            variant="destructive"
            data-testid="kill-switch-now"
          >
            <div>
              <div className="font-medium">Stop now</div>
              <div className="text-2xs text-muted-foreground">
                Every factory session stops immediately.
              </div>
            </div>
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    );
  }

  return (
    <span
      data-part="stop"
      data-scope={global ? "all" : "task"}
      data-state={on ? "stopped" : drain ? "stopping" : "idle"}
      className="inline-flex items-center gap-1"
    >
      {controls}
      <AlertDialog open={confirm !== null} onOpenChange={(open) => !open && setPrompt(null)}>
        {confirm && (
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{COPY[confirm].title(global)}</AlertDialogTitle>
              <AlertDialogDescription>{COPY[confirm].body(global)}</AlertDialogDescription>
            </AlertDialogHeader>
            {confirm === "drain" && (
              <div className="flex items-center justify-between gap-3 text-[13px]">
                <span className="text-muted-foreground" id="drain-limit-hint">
                  If work is still in flight after this long, stop it all at once
                </span>
                <Select value={limit} onValueChange={setLimit}>
                  <SelectTrigger
                    className="h-8 w-40 text-[13px]"
                    aria-label="Drain time limit"
                    aria-describedby="drain-limit-hint"
                  >
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {LIMITS.map((l) => (
                      <SelectItem key={l.value} value={l.value}>
                        {l.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
            )}
            <AlertDialogFooter>
              <AlertDialogCancel>{t("ambient.cancel")}</AlertDialogCancel>
              <AlertDialogAction
                onClick={() => act(confirm)}
                variant={confirm === "now" ? "destructive" : "default"}
              >
                {confirm === "release"
                  ? "Release"
                  : confirm === "drain"
                    ? "Finish, then stop"
                    : "Stop everything"}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        )}
      </AlertDialog>
    </span>
  );
}
