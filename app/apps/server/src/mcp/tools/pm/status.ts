import { z } from "zod";
import { findAfProject, renderAfStatusBoardSummary } from "../../../af/pm-af";
import { parseSingleOrAllBoardSnapshot } from "../../../af/projection-validate";
import { AF_PM_ROUTES, invokeAf } from "../../../af/routes-table";
import { isAfdeskFeatureEnabled } from "../../../afdesk-flags";
import { renderProjectDigest } from "../../../services/orchestration/digest";
import { defineTool, ToolError } from "../../define";
import { projectFor } from "../shared/helpers";

/** `get_project_status` (§8.4, always loaded): the PM's digest on demand. */
export const getProjectStatus = defineTool({
  name: "get_project_status",
  description:
    "Current state of this project: running and queued work (work key, purpose, status, progress, age), next scheduled automation runs, open inbox items, recent finishes and failures. The same digest you get with every message, refreshed now.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({}),
  handler: async (_input, { services, projectId }) => {
    const project = projectFor(services, projectId);
    const afProject = findAfProject(services.projectionDb, project);
    if (afProject) {
      const call = await AF_PM_ROUTES.status.buildCall(
        { project: afProject.id },
        {
          cwd: afProject.path,
          homeDir: services.paths.home,
          getHostId: async () => (services.afHostId ? services.afHostId() : ""),
          resolveStartTarget: () => {
            throw new Error("unreachable");
          },
          readRunActions: async () => [],
        },
      );
      const result = await invokeAf(services.afInvoker, { ...call, human: false });
      if (result.code !== 0) {
        throw new ToolError((result.stderr || result.stdout).trim() || "af status failed");
      }
      try {
        return renderAfStatusBoardSummary(
          parseSingleOrAllBoardSnapshot(result.stdout, afProject),
          afProject.id,
        );
      } catch (error) {
        throw new ToolError(error instanceof Error ? error.message : String(error));
      }
    }
    return renderProjectDigest(
      services.orchestration.projectStatus(projectId),
      Date.now(),
      services.orchestration.timezone(),
    );
  },
});

/** `list_scheduled_runs` (§8.4, always loaded). */
export const listScheduledRuns = defineTool({
  name: "list_scheduled_runs",
  description: "Upcoming scheduled automation runs of this project, soonest first.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({ limit: z.int().min(1).max(50).optional() }),
  handler: async ({ limit }, { services, projectId }) => {
    const runs = services.orchestration.automation.listScheduledRuns(projectId, limit ?? 10);
    return { count: runs.length, runs };
  },
});

/** `skip_next_run` (§8.4, always loaded): e.g. a manual audit is still going. */
export const skipNextRun = defineTool({
  name: "skip_next_run",
  description:
    "Skip the next scheduled run of an automation in this project (for example because the same work started by hand will still be running).",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({ automationId: z.string().min(1) }),
  handler: async ({ automationId }, { services, projectId }) => {
    if (!isAfdeskFeatureEnabled(services.flags, "automations")) {
      throw new ToolError("Automations are disabled");
    }
    const run = await services.orchestration.automation.skipNextRun(automationId, projectId);
    if (!run) throw new ToolError("That automation has no upcoming run");
    return { skipped: run };
  },
});

/** `pause_automation` (§8.4, always loaded). */
export const pauseAutomation = defineTool({
  name: "pause_automation",
  description: "Pause an automation in this project: no runs until resume_automation.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({ automationId: z.string().min(1) }),
  handler: async ({ automationId }, { services, projectId }) => {
    if (!isAfdeskFeatureEnabled(services.flags, "automations")) {
      throw new ToolError("Automations are disabled");
    }
    await services.orchestration.automation.pause(automationId, projectId);
    return "Automation paused.";
  },
});

/** `resume_automation` (§8.4, always loaded). */
export const resumeAutomation = defineTool({
  name: "resume_automation",
  description: "Resume a paused automation in this project.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({ automationId: z.string().min(1) }),
  handler: async ({ automationId }, { services, projectId }) => {
    if (!isAfdeskFeatureEnabled(services.flags, "automations")) {
      throw new ToolError("Automations are disabled");
    }
    await services.orchestration.automation.resume(automationId, projectId);
    return "Automation resumed.";
  },
});

/** `cancel_queued_run` (§8.4, always loaded). */
export const cancelQueuedRun = defineTool({
  name: "cancel_queued_run",
  description: "Cancel an automation run of this project that is queued and has not started.",
  roles: ["pm"],
  scope: "project",
  alwaysLoad: true,
  input: z.object({ runId: z.string().min(1) }),
  handler: async ({ runId }, { services, projectId }) => {
    if (!isAfdeskFeatureEnabled(services.flags, "automations")) {
      throw new ToolError("Automations are disabled");
    }
    await services.orchestration.automation.cancelQueuedRun(runId, projectId);
    return "Queued run cancelled.";
  },
});
