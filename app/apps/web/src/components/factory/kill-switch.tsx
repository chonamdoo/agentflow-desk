import type {
  FactoryDrainStatus,
  GlobalStopSetting,
  KillSwitchResponse,
  ProjectStopSetting,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Play, Power } from "lucide-react";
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
import { useClient } from "@/lib/api";
import { factoryKeys, latestGlobalStopSetting } from "@/lib/factory";
import { snapshotKey } from "@/lib/queries";

type Scope = { projectId: string } | "global";
/** What the confirmation asks about. */
type Confirm = "now" | "release";

const COPY: Record<
  Confirm,
  { title: (global: boolean) => string; body: (global: boolean) => string }
> = {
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

function toastResult(res: KillSwitchResponse) {
  if (res.on) {
    const n = res.stoppedSessions.length;
    toast.warning("Factory stopped", {
      description: `${n} factory session${n === 1 ? "" : "s"} halted.`,
    });
  } else toast.success("Factory resumed");
}

/**
 * The kill switch (§10.1) with a confirmation: one project's, or every project's (`global`).
 * It stops now; while a project drains, **Resume** and **Stop now**; once stopped, **Release
 * kill switch**.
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
  const confirm = prompt?.client === client && prompt.projectId === projectId ? prompt.action : null;
  const kill = useMutation({
    mutationFn: (req: {
      on: boolean;
      revision?: number;
    }): Promise<GlobalStopSetting | ProjectStopSetting | KillSwitchResponse> => {
      if (scope === "global") {
        if (req.on) return client.factory.setGlobalKillSwitch({ active: true });
        return client.factory.setGlobalKillSwitch(req.revision === undefined
          ? { on: false }
          : { active: false, expectedRevision: req.revision });
      }
      return client.factory.killSwitch(scope, req.on, req.on ? { mode: "now" } : {});
    },
    onSuccess: async (res) => {
      if ("killSwitch" in res) {
        await queryClient.cancelQueries({ queryKey: factoryKeys.globalSwitch });
        queryClient.setQueryData<GlobalStopSetting>(factoryKeys.globalSwitch, (previous) =>
          latestGlobalStopSetting(previous, res),
        );
        toast.success(res.killSwitch ? "Global stop setting is on" : "Global stop setting is off");
      } else if ("state" in res) {
        toast.success(res.state === "stopped" ? "Project stop setting is on" : "Project stop setting is off");
      } else toastResult(res);
    },
    onError: (e) => toast.error(global ? "Check the global stop setting" : "Couldn't change the kill switch", { description: e.message }),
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
    else kill.mutate({ on: true });
  };
  const ask = (which: Confirm) => {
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
      <Button
        size={size}
        variant="destructive"
        disabled={kill.isPending}
        onClick={() => ask("now")}
      >
        <Power /> Kill switch
      </Button>
    );
  }

  return (
    <>
      {controls}
      <AlertDialog open={confirm !== null} onOpenChange={(open) => !open && setPrompt(null)}>
        {confirm && (
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{COPY[confirm].title(global)}</AlertDialogTitle>
              <AlertDialogDescription>{COPY[confirm].body(global)}</AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>Cancel</AlertDialogCancel>
              <AlertDialogAction
                onClick={() => act(confirm)}
                variant={confirm === "now" ? "destructive" : "default"}
              >
                {confirm === "release" ? "Release" : "Stop everything"}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        )}
      </AlertDialog>
    </>
  );
}
