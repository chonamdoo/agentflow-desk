import { Hono } from "hono";
import { z } from "zod";
import type { IncidentTrackingStore } from "../af/incident-tracking-store";
import {
  AfRetroReportSchema,
  AttachedLxLessonSchema,
  ExistingRetroProposalRefSchema,
  IncidentCohortLinkageInputSchema,
  linkIncidentCohortToStartedRuns,
  projectRetroProposals,
  RetroProposalError,
} from "../af/retro-proposals";
import type { AfInvokeFn } from "../af/routes-table";
import { badRequest, notFound, ServiceError } from "../services/errors";
import { jsonBody, queryOf } from "./validate";

export interface AfRetroRouteDeps {
  readonly af: AfInvokeFn;
  readonly resolveProjectPath: (projectId: string) => Promise<string | undefined>;
  readonly incidentTrackingStore?: IncidentTrackingStore;
}

const RetroProposalsQuery = z
  .object({
    project: z.string().trim().min(1).max(128),
    modelObserved: z.string().trim().min(1).max(160).optional(),
    harnessVersion: z.string().trim().min(1).max(160).optional(),
    minComparableRuns: z.coerce.number().int().min(1).max(10_000).optional(),
    minSustainedDoneRunsForSubtraction: z.coerce.number().int().min(1).max(10_000).optional(),
  })
  .strict();

const RetroProposalsBody = z
  .object({
    projectId: z.string().trim().min(1).max(128),
    report: z.union([z.string().min(1), AfRetroReportSchema]),
    modelObserved: z.string().trim().min(1).max(160).nullable().optional(),
    harnessVersion: z.string().trim().min(1).max(160).nullable().optional(),
    verifiedRunModels: z.record(z.string(), z.string().nullable()).optional(),
    attachedLessons: z.array(AttachedLxLessonSchema).max(256).optional(),
    existingProposals: z.array(ExistingRetroProposalRefSchema).max(256).optional(),
    minComparableRuns: z.number().int().min(1).max(10_000).optional(),
    minSustainedDoneRunsForSubtraction: z.number().int().min(1).max(10_000).optional(),
  })
  .strict();

function mapRetroError(error: unknown): never {
  if (error instanceof RetroProposalError) {
    throw badRequest(error.message, error.code);
  }
  throw error;
}

export function afRetroRoutes(deps: AfRetroRouteDeps) {
  return new Hono()
    .get("/proposals", queryOf(RetroProposalsQuery), async (c) => {
      const q = c.req.valid("query");
      const projectPath = await deps.resolveProjectPath(q.project);
      if (!projectPath) {
        throw notFound(`Project not found: ${q.project}`, "project_not_found");
      }
      const res = await deps.af({
        argv: ["retro", "--json"],
        cwd: projectPath,
        kind: "read",
        human: false,
      });
      if (res.code !== 0 || res.timedOut) {
        throw new ServiceError(
          502,
          "af_retro_failed",
          res.stderr.trim() || `af retro exited ${res.code}`,
        );
      }
      try {
        const projection = projectRetroProposals(res.stdout, {
          projectId: q.project,
          modelObserved: q.modelObserved ?? null,
          harnessVersion: q.harnessVersion ?? null,
          minComparableRuns: q.minComparableRuns,
          minSustainedDoneRunsForSubtraction: q.minSustainedDoneRunsForSubtraction,
        });
        return c.json(projection);
      } catch (error) {
        mapRetroError(error);
      }
    })
    .post("/proposals", jsonBody(RetroProposalsBody), (c) => {
      const body = c.req.valid("json");
      try {
        const projection = projectRetroProposals(body.report, {
          projectId: body.projectId,
          modelObserved: body.modelObserved ?? null,
          harnessVersion: body.harnessVersion ?? null,
          verifiedRunModels: body.verifiedRunModels,
          attachedLessons: body.attachedLessons,
          existingProposals: body.existingProposals,
          minComparableRuns: body.minComparableRuns,
          minSustainedDoneRunsForSubtraction: body.minSustainedDoneRunsForSubtraction,
        });
        return c.json(projection);
      } catch (error) {
        mapRetroError(error);
      }
    })
    .get("/incidents", (c) => {
      const tracking = deps.incidentTrackingStore ? deps.incidentTrackingStore.listTracking() : {};
      return c.json({
        readOnly: true as const,
        trackedCount: Object.keys(tracking).length,
        tracking,
      });
    })
    .post("/incident-cohort", jsonBody(IncidentCohortLinkageInputSchema), (c) => {
      const body = c.req.valid("json");
      try {
        const trackedRecords = deps.incidentTrackingStore
          ? deps.incidentTrackingStore.listTracking()
          : {};
        const report = linkIncidentCohortToStartedRuns(body);
        return c.json({
          ...report,
          trackedIncidentStoreCount: Object.keys(trackedRecords).length,
        });
      } catch (error) {
        mapRetroError(error);
      }
    });
}
