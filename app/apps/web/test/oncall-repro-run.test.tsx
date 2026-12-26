import { QaNodeListResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HealthStudioPage, type OncallReproPlan } from "@/components/health-studio";
import { OncallReproRun } from "@/components/health-studio/oncall-repro-run";
import { createMockClient } from "@/lib/api/mock";
import { useCapabilities } from "@/lib/capabilities";
import { type MessageKey, translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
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
  opts: {
    lease?: boolean;
    nodes?: "ios-only" | "revoked-first" | "revoked-only";
    refuse?: { status: number; code: string };
    repro?: boolean;
  } = {},
) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const projectId = snapshot.projects.find((project) => !project.archivedAt)?.id ?? "";
  expect(projectId).not.toBe("");
  const node = (nodeId: string, platform: string, online: boolean, state = "active") => ({
    nodeId,
    label: `${nodeId}-${platform}-${"x".repeat(80)}`,
    platforms: [platform],
    projectIds: [projectId],
    online,
    state,
  });
  const revoked = node("node-gone", "android", false, "revoked");
  const listed = {
    all: [
      node("node-off", "android", false),
      node("node-a", "android", true),
      node("node-ios", "ios", true),
    ],
    "ios-only": [node("node-ios", "ios", true)],
    "revoked-first": [revoked, node("node-off", "android", false)],
    "revoked-only": [revoked],
  }[opts.nodes ?? "all"];
  const listNodes = vi.fn(async () =>
    QaNodeListResponse.parse({ nodes: listed, anyOnline: listed.some((item) => item.online) }),
  );
  const client = {
    ...base,
    qa: { ...base.qa, listNodes },
    getSnapshot: async () => ({
      ...snapshot,
      capabilities: {
        schema: snapshot.capabilities?.schema ?? 1,
        items: {
          ...(snapshot.capabilities?.items ?? {}),
          "oncall.repro":
            opts.repro === false
              ? { state: "unavailable" as const, reason: "disabled" as const }
              : { state: "available" as const },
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
        if (opts.refuse?.status === 0) throw new TypeError("Failed to fetch");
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

function CapabilityProbe() {
  return useCapabilities() ? <span data-testid="capabilities-loaded" /> : null;
}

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

  it("offers no lease or cleanup when on-call repro itself is off", async () => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    const listNodes = vi.fn(async () => QaNodeListResponse.parse({ nodes: [], anyOnline: false }));
    const client = {
      ...base,
      qa: { ...base.qa, listNodes },
      getSnapshot: async () => ({
        ...snapshot,
        capabilities: {
          schema: snapshot.capabilities?.schema ?? 1,
          items: {
            ...(snapshot.capabilities?.items ?? {}),
            "oncall.repro": { state: "unavailable" as const, reason: "disabled" as const },
            "oncall.repro_mobile_lease": { state: "available" as const },
          },
        },
      }),
    } as unknown as ReturnType<typeof createMockClient>;
    renderWithClient(
      <>
        <CapabilityProbe />
        <OncallReproRun plan={PLAN} onChanged={async () => undefined} />
      </>,
      client,
    );
    await screen.findByTestId("capabilities-loaded");
    expect(screen.queryByRole("button", { name: "Run" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Clean up" })).toBeNull();
    expect(screen.getByTestId("oncall-run-unsupported")).toBeTruthy();
    expect(listNodes).not.toHaveBeenCalled();
  });

  it("says on the page that on-call repro is off and offers no run or cleanup", async () => {
    const { posts, listNodes } = await setup(
      (id) => ({ ...PLAN, activeLease: lease("running", id) }),
      { repro: false },
    );
    expect(
      await screen.findByText("현재 온콜 자동 재현 기능이 비활성화되어 있습니다."),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Run" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Clean up" })).toBeNull();
    expect(listNodes).not.toHaveBeenCalled();
    expect(posts).toEqual([]);
  });

  it("keeps Run off when no node covers the platform", async () => {
    await setup(() => PLAN, { nodes: "ios-only" });
    expect(await screen.findByTestId("oncall-run-no-node")).toBeTruthy();
    expect(((await button("Run")) as HTMLButtonElement).disabled).toBe(true);
  });

  it("keeps Run off when every node that covers the platform was revoked", async () => {
    await setup(() => PLAN, { nodes: "revoked-only" });
    const notice = await screen.findByTestId("oncall-run-no-node");
    expect(notice.textContent).toContain("revoked");
    expect(((await button("Run")) as HTMLButtonElement).disabled).toBe(true);
  });

  it("marks a leased node as revoked when its state is revoked", async () => {
    await setup(
      (id) => ({
        ...PLAN,
        activeLease: { ...lease("queued", id), targetNodeId: "node-gone" },
      }),
      { nodes: "revoked-only" },
    );
    const card = await screen.findByTestId("oncall-run");
    await within(card).findByText(/node-gone-android.*revoked/);
  });

  it("picks an active offline node over an earlier revoked one", async () => {
    const { posts, projectId } = await setup(() => PLAN, { nodes: "revoked-first" });
    const run = await button("Run");
    await waitFor(() => expect((run as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(run);
    await waitFor(() => expect(posts[0]?.body).toEqual({ nodeId: "node-off", projectId }));
  });

  it("names a node and a state this client does not know without raw values", async () => {
    await setup((id) => ({
      ...PLAN,
      activeLease: { ...lease("lease_lost_v2", id), targetNodeId: "node-raw-77" },
    }));
    const card = await screen.findByTestId("oncall-run");
    await within(card).findByText("Unknown node");
    expect(within(card).getByText("State unknown")).toBeTruthy();
    expect(card.textContent).not.toMatch(/lease_lost_v2|node-raw-77/);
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

  it.each([
    ["en", 403, "owner_approval_required", "Only the desktop owner session"],
    ["ko", 403, "owner_approval_required", "소유자 세션에서만"],
    ["en", 409, "unseen_code", "The request didn't go through. Try again. (unseen_code)"],
    ["en", 0, "network", "Couldn't reach the server"],
    ["ko", 0, "network", "서버에 연결하지 못했어요"],
  ] as const)("explains a refused run (%s %s %s)", async (language, status, code, text) => {
    useLocaleStore.setState({ language });
    const say = (key: MessageKey) => translate(language, key);
    await setup(() => PLAN, { refuse: { status, code } });
    const run = await button(say("oncall.run.start"));
    await waitFor(() => expect((run as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(run);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(text);
    expect(alert.textContent).not.toMatch(/raw|Failed to fetch/);
    expect(screen.getByText(say("oncall.run.notStarted"))).toBeTruthy();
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
