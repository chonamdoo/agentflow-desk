import { InboxItem, type Project, type Session, type Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AfGlobalHoldButton,
  AfHoldBanner,
  AfUnregisteredScopesBanner,
} from "@/components/af/af-hold-banner";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useLayoutStore } from "@/stores/layout";
import { renderWithClient } from "./utils";

const cliSuccess = { code: 0, stdout: "", stderr: "", timedOut: false };

function makeProject(template: Project, id: string, name: string, path: string): Project {
  return {
    ...template,
    id,
    name,
    slug: id,
    path,
    archivedAt: null,
    pinned: false,
  };
}

function makeInboxItem(id: string, projectId: string, title: string, kind: "approval" | "message") {
  const now = new Date().toISOString();
  return InboxItem.parse({
    id,
    kind,
    status: "open",
    projectId,
    sessionId: null,
    threadId: null,
    itemId: null,
    title,
    body: title,
    requestId: kind === "approval" ? `req-${id}` : null,
    issue: null,
    pr: null,
    automationRunId: null,
    createdAt: now,
    updatedAt: now,
    resolvedAt: null,
    resolution: null,
  });
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useLayoutStore.setState({ expandedProjects: {} });
});

describe("M3 C22 UI: 3-tier tree, per-project INBOX badges, global hold, and unregistered scopes", () => {
  it("renders 3-tier sidebar tree (Orchestrator -> Project/PM -> Cards) and distinct per-project INBOX badges", async () => {
    const base = await createMockClient().getSnapshot();
    const template = base.projects[0] as Project;
    const projA = makeProject(template, "proj-a", "Alpha Repo", "/repos/alpha");
    const projB = makeProject(template, "proj-b", "Beta Repo", "/repos/beta");
    const sessionTemplate = (base.sessions.find((s) => s.role === "agent") ??
      base.sessions[0]) as Session;
    const attachedSession: Session = {
      ...sessionTemplate,
      id: "sess-attached-a1",
      projectId: "proj-a",
      role: "agent",
      status: "running",
      title: "Attached worker a1",
      af_run: "run-a1",
      archivedAt: null,
    };
    const standaloneSession: Session = {
      ...sessionTemplate,
      id: "sess-standalone-a1",
      projectId: "proj-a",
      role: "agent",
      status: "running",
      title: "Standalone worker a1",
      af_run: null,
      archivedAt: null,
    };
    const snapshot: Snapshot = {
      ...base,
      projects: [projA, projB],
      sessions: [attachedSession, standaloneSession],
      inbox: [
        makeInboxItem("in-a1", "proj-a", "Approve Alpha 1", "approval"),
        makeInboxItem("in-a2", "proj-a", "Notice Alpha 2", "message"),
        makeInboxItem("in-b1", "proj-b", "Notice Beta 1", "message"),
      ],
      af: {
        hold: null,
        projects: [
          {
            id: "proj-a",
            path: "/repos/alpha",
            cards: [
              {
                key: "card:a1",
                origin: "card:a1",
                run: "run-a1",
                title: "Alpha card one",
                card_state: "WORKING",
              },
            ],
            runs: [],
          },
          {
            id: "proj-b",
            path: "/repos/beta",
            cards: [
              {
                key: "card:b1",
                origin: "card:b1",
                run: "run-b1",
                title: "Beta card one",
                card_state: "NEEDS_YOU",
              },
            ],
            runs: [],
          },
        ],
        cards: [],
        runs: [],
      },
    };

    useLayoutStore.setState({ expandedProjects: { "proj-a": true, "proj-b": true } });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(snapshot)),
    );

    renderWithClient(<Sidebar width={260} />, createHttpClient("http://desk"), {
      withRouter: true,
    });

    expect(await screen.findByTestId("sidebar-inbox")).toBeTruthy();
    expect(screen.queryByRole("link", { name: /^(Home|홈)$/ })).toBeNull();
    expect((await screen.findByTestId("sidebar-inbox-total-badge")).textContent).toBe("1");

    const projects = screen.getByTestId("sidebar-projects");
    expect(within(projects).getByText("Alpha Repo")).toBeTruthy();
    expect(within(projects).getByText("Beta Repo")).toBeTruthy();
    expect(screen.queryByTestId("sidebar-af-card")).toBeNull();
    const tasksA = screen.getByTestId("sidebar-project-tasks-proj-a");
    expect(within(tasksA).getByText("Attached worker a1")).toBeTruthy();
    expect(within(tasksA).getByText("Standalone worker a1")).toBeTruthy();
    expect(within(tasksA).queryByText("Alpha card one")).toBeNull();
    const tasksB = screen.getByTestId("sidebar-project-tasks-proj-b");
    expect(within(tasksB).getByText("Beta card one")).toBeTruthy();

    const badges = screen.getAllByTestId("sidebar-project-inbox-badge");
    expect(badges).toHaveLength(2);
    const badgeA = badges.find((el) => el.getAttribute("data-project-id") === "proj-a");
    const badgeB = badges.find((el) => el.getAttribute("data-project-id") === "proj-b");
    expect(badgeA?.textContent).toContain("1");
    expect(badgeB?.textContent).toContain("1");
  });

  it("global hold defaults to pause, requires confirmation for cancel, and clears global hold", async () => {
    const base = await createMockClient().getSnapshot();
    let currentHold: { gen: number; mode: "pause" | "cancel"; scope: "global" } | null = null;
    const opCalls: Array<{ url: string; body: unknown }> = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) {
          return Response.json({
            ...base,
            af: {
              hold: currentHold,
              projects: [],
              cards: [],
              runs: [],
            },
          });
        }
        if (url.includes("/api/af/hold-global")) {
          const parsed = JSON.parse(String(init?.body ?? "{}")) as {
            mode: "pause" | "cancel" | "clear";
          };
          opCalls.push({ url, body: parsed });
          currentHold =
            parsed.mode === "clear" ? null : { gen: 1, mode: parsed.mode, scope: "global" };
          return Response.json(cliSuccess);
        }
        return Response.json(cliSuccess);
      }),
    );

    renderWithClient(
      <>
        <AfHoldBanner globalOnly />
        <AfHoldBanner projectId="proj-a" />
        <AfGlobalHoldButton />
      </>,
      createHttpClient("http://desk"),
    );

    const pauseBtn = await screen.findByTestId("af-global-hold-pause");
    fireEvent.click(pauseBtn);
    await waitFor(() => {
      expect(opCalls).toContainEqual(expect.objectContaining({ body: { mode: "pause" } }));
    });
    expect(await screen.findByTestId("af-global-hold-banner")).toBeTruthy();
    expect(screen.queryByTestId("af-hold-banner")).toBeNull();
    expect(screen.getAllByTestId("af-global-hold-clear")).toHaveLength(1);

    fireEvent.click(screen.getByTestId("af-global-hold-cancel-trigger"));
    const dialog = await screen.findByTestId("af-global-cancel-hold-dialog");
    expect(opCalls).toHaveLength(1);
    fireEvent.click(within(dialog).getByTestId("af-global-cancel-hold-confirm"));
    await waitFor(() => {
      expect(opCalls).toContainEqual(expect.objectContaining({ body: { mode: "cancel" } }));
    });

    const clearBtn = await screen.findByTestId("af-global-hold-clear");
    fireEvent.click(clearBtn);
    await waitFor(() => {
      expect(opCalls).toContainEqual(expect.objectContaining({ body: { mode: "clear" } }));
    });
  });

  it("renders unregistered repo live scope alert banner and supports registering path", async () => {
    const base = await createMockClient().getSnapshot();
    const opCalls: Array<{ url: string; body: unknown }> = [];
    const snapshot: Snapshot = {
      ...base,
      af: {
        hold: null,
        unregistered_scopes: [
          {
            leaf: "run-unreg-9",
            project: "stray-repo",
            path: "/tmp/stray-repo",
            run: "run-unreg-9",
            members: 3,
            supervisor_alive: true,
          },
        ],
        projects: [],
        cards: [],
        runs: [],
      },
    };

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (url.includes("/api/af/project-add")) {
          opCalls.push({ url, body: JSON.parse(String(init?.body ?? "{}")) });
        }
        return Response.json(cliSuccess);
      }),
    );

    renderWithClient(<AfUnregisteredScopesBanner />, createHttpClient("http://desk"));

    const banner = await screen.findByTestId("af-unregistered-scopes-banner");
    expect(banner.textContent).toContain("등록되지 않은 저장소에 살아 있는 범위가 있습니다");
    expect(banner.textContent).toContain("/tmp/stray-repo");
    expect(banner.textContent).toContain("run-unreg-9");

    fireEvent.click(screen.getByTestId("af-unregistered-scope-register"));
    await waitFor(() => {
      expect(opCalls).toEqual([expect.objectContaining({ body: { path: "/tmp/stray-repo" } })]);
    });
  });
});
