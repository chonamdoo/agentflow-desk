import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HealthStudioPage, type OncallReproPlan } from "@/components/health-studio";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const PLAN: OncallReproPlan = {
  schemaVersion: "oncall-repro/1",
  planId: "repro-abc123-11223344",
  createdAt: "2026-12-03T06:10:00Z",
  updatedAt: "2026-12-03T06:10:00Z",
  title: "Chat screen 503",
  incidentSummary: "503 after deploy",
  surface: "android",
  severity: "critical",
  baselineRef: "HEAD~1",
  targetRef: "main",
  affectedRoute: "/bots",
  targetUrl: null,
  executionMode: "read_only_sandbox",
  approvalStatus: "approved_for_sandbox",
  decisionActor: "desktop_owner:local",
  decisionReason: null,
  decidedAt: "2026-12-03T06:15:00Z",
  signals: {
    httpStatuses: [503],
    errorClasses: [],
    routes: [],
    selectors: [],
    candidateRefs: [],
    featureMapJourneys: [],
  },
  steps: [],
  evidenceReceipt: {
    specSha256: "a".repeat(64),
    redactionApplied: true,
    redactedFieldCount: 0,
    paidLlmCalls: 0,
    autoMutate: false,
    notAfRunDone: true,
    verifiedScope: [],
    unverifiedScope: [],
  },
};

const lease = (attemptState: string, projectId: string) => ({
  projectId,
  commitSha: "c".repeat(40),
  targetNodeId: "node-a",
  deviceId: null,
  generation: 1,
  attemptState,
});

afterEach(() => vi.unstubAllGlobals());

async function setup(
  planOf: (projectId: string) => OncallReproPlan,
  opts: { lease?: boolean; nodes?: boolean; refuse?: { status: number; code: string } } = {},
) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const projectId = snapshot.projects.find((project) => !project.archivedAt)?.id ?? "";
  expect(projectId).not.toBe("");
  const node = (nodeId: string, platform: string, online: boolean) => ({
    nodeId,
    label: `${nodeId}-${platform}-${"x".repeat(80)}`,
    platforms: [platform],
    projectIds: [projectId],
    online,
  });
  const listNodes = vi.fn(async () => ({
    nodes:
      opts.nodes === false
        ? [node("node-ios", "ios", true)]
        : [
            node("node-off", "android", false),
            node("node-a", "android", true),
            node("node-ios", "ios", true),
          ],
  }));
  const client = {
    ...base,
    qa: { ...base.qa, listNodes },
    getSnapshot: async () => ({
      ...snapshot,
      capabilities: {
        schema: snapshot.capabilities?.schema ?? 1,
        items: {
          ...(snapshot.capabilities?.items ?? {}),
          "oncall.repro": { state: "available" as const },
          "oncall.repro_mobile_lease":
            opts.lease === false
              ? { state: "unavailable" as const, reason: "disabled" as const }
              : { state: "available" as const },
        },
      },
    }),
  } as unknown as ReturnType<typeof createMockClient>;
  let plan = planOf(projectId);
  const posts: { url: string; body: unknown }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string | URL, init?: RequestInit) => {
      const url = new URL(String(input), "http://127.0.0.1").pathname;
      if (init?.method === "POST") {
        posts.push({ url, body: JSON.parse(String(init.body)) });
        if (opts.refuse) {
          return Response.json(
            { error: { code: opts.refuse.code, message: "raw" } },
            { status: opts.refuse.status },
          );
        }
        plan = url.endsWith("/cleanup")
          ? { ...plan, cleanupReceipt: { cleanedAt: "2026-12-03T07:00:00Z" } }
          : { ...plan, activeLease: lease("queued", projectId) };
        return Response.json({ plan });
      }
      if (url === "/api/oncall/repro-runs") {
        return Response.json({
          schemaVersion: "oncall-repro/1",
          generatedAt: "2026-12-03T06:11:00Z",
          total: 1,
          awaitingApproval: 0,
          approved: 1,
          rejected: 0,
          runs: [plan],
        });
      }
      return new Response("not found", { status: 404 });
    }),
  );
  renderWithClient(<HealthStudioPage initialTab="repro" />, client, { withRouter: true });
  return { posts, projectId, listNodes };
}

const button = (name: string) => screen.findByRole("button", { name });

describe("running an approved on-call plan", () => {
  it("runs once on the online node that covers the platform, then shows the new state", async () => {
    const { posts, projectId } = await setup(() => PLAN);
    const run = await button("Run");
    await waitFor(() => expect((run as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(run);
    expect(await screen.findByText("Waiting for the node")).toBeTruthy();
    expect(posts).toEqual([
      {
        url: `/api/oncall/repro-runs/${PLAN.planId}/lease`,
        body: { nodeId: "node-a", projectId },
      },
    ]);
  });

  it("offers nothing to run before approval", async () => {
    await setup(() => ({ ...PLAN, approvalStatus: "awaiting_owner_approval" }));
    expect(await screen.findByTestId("oncall-repro-approval-box")).toBeTruthy();
    expect(screen.queryByTestId("oncall-run")).toBeNull();
    expect(screen.queryByTestId("oncall-run-unsupported")).toBeNull();
  });

  it.each([
    ["web", true, "Only Android and iOS plans can run here."],
    ["android", false, "This server can't run plans on devices."],
  ] as const)(
    "explains why a %s plan can't run (server support %s)",
    async (surface, support, text) => {
      const { listNodes } = await setup(() => ({ ...PLAN, surface }), { lease: support });
      expect((await screen.findByTestId("oncall-run-unsupported")).textContent).toContain(text);
      expect(screen.queryByRole("button", { name: "Run" })).toBeNull();
      expect(listNodes).not.toHaveBeenCalled();
    },
  );

  it("keeps Run off when no node covers the platform", async () => {
    await setup(() => PLAN, { nodes: false });
    expect(await screen.findByTestId("oncall-run-no-node")).toBeTruthy();
    expect(((await button("Run")) as HTMLButtonElement).disabled).toBe(true);
  });

  it("asks the server to move an attempt that has not started", async () => {
    const { posts, projectId } = await setup((id) => ({
      ...PLAN,
      activeLease: lease("leased", id),
    }));
    const move = await button("Send to this node instead");
    await waitFor(() => expect((move as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(move);
    await waitFor(() =>
      expect(posts[0]?.body).toEqual({ nodeId: "node-a", projectId, forceReassign: true }),
    );
  });

  it("offers no second run while one is running", async () => {
    await setup((id) => ({ ...PLAN, activeLease: lease("running", id) }));
    expect(await screen.findByText("Running")).toBeTruthy();
    expect(within(screen.getByTestId("oncall-run")).getAllByRole("button")).toHaveLength(1);
    expect(await button("Clean up")).toBeTruthy();
  });

  it("explains a refused run and stays on the same state", async () => {
    await setup(() => PLAN, { refuse: { status: 403, code: "owner_approval_required" } });
    const run = await button("Run");
    await waitFor(() => expect((run as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(run);
    expect((await screen.findByRole("alert")).textContent).toContain("소유자 세션에서만");
    expect(screen.getByText("Not started")).toBeTruthy();
  });
});

describe("cleaning up an on-call plan", () => {
  it("sends nothing until the owner confirms, then cleans up once", async () => {
    const { posts } = await setup((id) => ({ ...PLAN, activeLease: lease("running", id) }));
    fireEvent.click(await button("Clean up"));
    fireEvent.click(await button("Keep it"));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(posts).toEqual([]);

    fireEvent.click(await button("Clean up"));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Clean up" }));
    expect(await screen.findByText("Cleaned up")).toBeTruthy();
    expect(posts).toEqual([{ url: `/api/oncall/repro-runs/${PLAN.planId}/cleanup`, body: {} }]);
    expect(screen.queryByRole("button", { name: "Clean up" })).toBeNull();
  });
});
