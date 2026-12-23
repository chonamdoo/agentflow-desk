import type { CompletionChecksSettings, ProjectCheck } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CompletionChecksSection } from "@/components/completion-checks/settings-section";
import { useDraftChecks } from "@/components/completion-checks/use-draft-checks";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function clientWithFeature(open: boolean) {
  const client = createMockClient();
  const snapshot = client.getSnapshot.bind(client);
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const current = await snapshot();
    return {
      ...current,
      capabilities: {
        schema: 1,
        items: {
          ...(current.capabilities?.items ?? {}),
          "sessions.completion_checks": open
            ? { state: "available" }
            : { state: "unavailable", reason: "disabled" },
        },
      },
    };
  });
  vi.spyOn(client, "listProjectChecks").mockResolvedValue([{ command: "make listed" }]);
  return client;
}

function settings(patch: Partial<CompletionChecksSettings> = {}): CompletionChecksSettings {
  return {
    schema: 1,
    projectId: "p1",
    enabled: false,
    approval: { state: "not_approved", approvedHash: null, approvedAt: null },
    current: {
      source: ".codeden/project.json",
      hash: "a".repeat(64),
      checks: [
        { index: 0, command: "pnpm test", timeoutSec: 600 },
        { index: 1, command: "acme-verify --all", timeoutSec: 45 },
      ],
    },
    unavailableReason: null,
    maxReturns: 3,
    duplicateHookNotice: true,
    ...patch,
  };
}

const approved = {
  enabled: true,
  approval: {
    state: "approved",
    approvedHash: "a".repeat(64),
    approvedAt: "2026-12-22T01:20:00Z",
  },
};

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const refusal = (status: number, code: string) => json({ error: { code, message: code } }, status);

function server(...answers: Response[]) {
  const fetch = vi.fn(async (_url: string, _init?: RequestInit) => {
    const next = answers.length > 1 ? answers.shift() : answers[0]?.clone();
    return next as Response;
  });
  vi.stubGlobal("fetch", fetch);
  const writes = () =>
    fetch.mock.calls
      .filter(([, init]) => init?.method === "PUT")
      .map(([url, init]) => ({
        path: new URL(url).pathname,
        body: JSON.parse(String(init?.body)),
      }));
  return { fetch, writes };
}

const render = (open = true) =>
  renderWithClient(<CompletionChecksSection projectId="p1" />, clientWithFeature(open));

afterEach(() => {
  vi.unstubAllGlobals();
  useLocaleStore.setState({ language: "en" });
});

describe("completion checks in project settings", () => {
  it("shows nothing and asks nothing while the feature is closed", async () => {
    const { fetch } = server(json(settings()));
    const { queryClient } = render(false);
    await waitFor(() => expect(queryClient.isFetching()).toBe(0));
    expect(screen.queryByTestId("completion-checks")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("approves exactly the hash of the commands on screen", async () => {
    const { writes } = server(json(settings()), json(settings(approved)));
    render();
    await screen.findByText("acme-verify --all");
    expect(screen.getByText("pnpm test")).toBeTruthy();
    expect(screen.getByText("Time limit 10 min")).toBeTruthy();
    expect(screen.getByText("Time limit 45 s")).toBeTruthy();
    expect(screen.queryByTestId("completion-checks-disable")).toBeNull();
    fireEvent.click(screen.getByTestId("completion-checks-approve"));
    await screen.findByText("Turned on");
    expect(writes()).toEqual([
      {
        path: "/api/projects/p1/completion-checks",
        body: { enabled: true, approvedHash: "a".repeat(64) },
      },
    ]);
    expect(screen.queryByTestId("completion-checks-approve")).toBeNull();
  });

  it("turns off", async () => {
    const { writes } = server(json(settings(approved)), json(settings()));
    render();
    fireEvent.click(await screen.findByTestId("completion-checks-disable"));
    await screen.findByTestId("completion-checks-approve");
    expect(writes().map((write) => write.body)).toEqual([{ enabled: false }]);
  });

  it("asks again when the commands changed, without resending by itself", async () => {
    const changed = settings({
      enabled: true,
      approval: { state: "changed", approvedHash: "a".repeat(64), approvedAt: null },
      current: {
        source: ".codeden/project.json",
        hash: "b".repeat(64),
        checks: [{ index: 0, command: "pnpm build", timeoutSec: 600 }],
      },
    });
    const { writes } = server(
      json(settings()),
      refusal(409, "completion_checks_changed"),
      json(changed),
    );
    render();
    fireEvent.click(await screen.findByTestId("completion-checks-approve"));
    await screen.findByText("pnpm build");
    expect(screen.getByRole("alert").textContent).toContain("commands changed");
    expect(screen.getByText("Stopped because the commands changed")).toBeTruthy();
    expect(writes()).toHaveLength(1);
    expect(screen.getByTestId("completion-checks-approve").textContent).toBe(
      "Approve the changed commands",
    );
  });

  it.each([
    ["no_checks", "No check commands"],
    ["config_invalid", "The settings file can't be read"],
    ["remote_host", "Not available for remote projects yet"],
    ["something_new", "Can't be turned on now"],
  ])("cannot be turned on for %s", async (unavailableReason, title) => {
    server(json(settings({ unavailableReason })));
    render();
    await screen.findByText(title);
    expect(screen.queryByTestId("completion-checks-approve")).toBeNull();
  });

  it("can still be turned off on a remote project", async () => {
    server(json(settings({ ...approved, unavailableReason: "remote_host" })));
    render();
    expect(await screen.findByTestId("completion-checks-disable")).toBeTruthy();
  });

  it("tells someone who is not the owner", async () => {
    server(refusal(403, "owner_required"));
    useLocaleStore.setState({ language: "ko" });
    render();
    expect((await screen.findByRole("alert")).textContent).toBe("소유자만 켤 수 있어요.");
    expect(screen.queryByTestId("completion-checks-approve")).toBeNull();
  });

  it("hides itself when the server says the feature is closed", async () => {
    const { fetch } = server(refusal(503, "capability_unavailable"));
    const { queryClient } = render();
    await waitFor(() => expect(fetch).toHaveBeenCalled());
    await waitFor(() => expect(queryClient.isFetching()).toBe(0));
    await waitFor(() => expect(screen.queryByTestId("completion-checks")).toBeNull());
  });
});

function Draft() {
  const checks: ProjectCheck[] | undefined = useDraftChecks("p1");
  return <output>{checks ? checks.map((check) => check.command).join(",") : "unknown"}</output>;
}

describe("the commands a new chat's switch offers", () => {
  const offered = () => screen.getByRole("status").textContent;

  it("are the approved ones once the feature is open", async () => {
    server(json(settings(approved)));
    renderWithClient(<Draft />, clientWithFeature(true));
    await waitFor(() => expect(offered()).toBe("pnpm test,acme-verify --all"));
  });

  it("are none until the owner approves", async () => {
    server(json(settings()));
    const { queryClient } = renderWithClient(<Draft />, clientWithFeature(true));
    await waitFor(() => expect(queryClient.getQueryData(["completion-checks", "p1"])).toBeTruthy());
    expect(offered()).toBe("");
  });

  it("are unknown to someone who cannot read the approval", async () => {
    server(refusal(403, "owner_required"));
    const { queryClient } = renderWithClient(<Draft />, clientWithFeature(true));
    await waitFor(() =>
      expect(queryClient.getQueryState(["completion-checks", "p1"])?.status).toBe("error"),
    );
    expect(offered()).toBe("unknown");
  });

  it("are none while the feature is closed, whatever the project lists", async () => {
    const { fetch } = server(json(settings(approved)));
    const client = clientWithFeature(false);
    renderWithClient(<Draft />, client);
    await waitFor(() => expect(client.getSnapshot).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(offered()).toBe("");
    expect(client.listProjectChecks).not.toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
  });
});
