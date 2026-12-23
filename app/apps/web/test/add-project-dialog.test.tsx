import type { Project, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AddProjectDialog, ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { ApiRequestError, ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";

vi.mock("sonner", () => ({ toast: { error: vi.fn(), info: vi.fn(), success: vi.fn() } }));
const { navigate } = vi.hoisted(() => ({ navigate: vi.fn() }));
vi.mock("@tanstack/react-router", () => ({ useNavigate: () => navigate }));

afterEach(() => {
  act(() => {
    useUiStore.getState().setAddProjectOpen(false);
    useLocaleStore.getState().setLanguage("en");
  });
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

function renderPicker(client: CodeDenClient, onCreated: (id: string) => void) {
  render(
    <ClientProvider client={client}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <ProjectSourcePicker onCreated={onCreated} />
      </QueryClientProvider>
    </ClientProvider>,
  );
}

describe("ProjectSourcePicker", () => {
  it.each(["folder", "clone", "late projection", "closed dialog", "registration failure"] as const)(
    "reports AF registration independently of the project list (%s)",
    async (scenario) => {
      const mockClient = createMockClient();
      const baseSnapshot = await mockClient.getSnapshot();
      const createdProj: Project = {
        ...(fixtureProjects[0] as Project),
        id: "p-delayed",
        name: "delayed-proj",
        path: "/work/delayed-proj",
      };

      const sqliteProject = { ...createdProj, id: "sqlite-project" };
      const projectedSnapshot: Snapshot = {
        ...baseSnapshot,
        projects: [createdProj],
        af: {
          projects: [{ id: createdProj.id, path: createdProj.path, cards: [], runs: [] }],
          cards: [],
          runs: [],
        },
      };
      let registeredAt = 0;
      const client: CodeDenClient = {
        ...mockClient,
        kind: "http",
        cloneProject: vi.fn(async () => ({ path: createdProj.path })),
        afOp: vi.fn(async () => {
          if (scenario === "registration failure") throw new Error("project moved");
          registeredAt = Date.now();
          return {
            code: 0,
            stdout: "",
            stderr: "",
            timedOut: false,
            registration: {
              project: { id: createdProj.id, path: createdProj.path },
              added: true,
              kit: { action: "installed" as const, version: "0.2.0", capabilities: [] },
            },
          };
        }),
        createProject: vi.fn(async () => ({
          project: sqliteProject,
          detected: {
            isGitRepo: true,
            gitRoot: createdProj.path,
            remoteUrl: null,
            github: null,
            defaultBranch: "main",
            currentBranch: "main",
            packageManager: null,
            suggestedSetupCommands: [],
          },
        })),
        getSnapshot: vi.fn(async (): Promise<Snapshot> => {
          const elapsed = Date.now() - registeredAt;
          if (
            (scenario === "late projection" || scenario === "closed dialog") &&
            elapsed < 22_000
          ) {
            throw new Error("snapshot unavailable");
          }
          if (elapsed >= 6000) return projectedSnapshot;
          return { ...baseSnapshot, projects: [sqliteProject] };
        }),
        listDirectory: vi.fn(async () => ({
          path: "/work",
          parent: null,
          home: "/work",
          roots: [],
          truncated: false,
          entries: [
            { name: "delayed-proj", path: "/work/delayed-proj", hidden: false, isGitRepo: true },
          ],
        })),
      };

      const queryClient = new QueryClient({
        defaultOptions: {
          queries: { retry: false, staleTime: 10_000 },
        },
      });

      const onCreated = vi.fn();
      const showDialog = scenario === "late projection" || scenario === "closed dialog";
      if (showDialog) {
        const getComputedStyle = window.getComputedStyle.bind(window);
        vi.spyOn(window, "getComputedStyle").mockImplementation((element, pseudo) => {
          const style = getComputedStyle(element, pseudo);
          if (element.getAttribute("data-slot") === "dialog-content") {
            Object.defineProperty(style, "animationName", {
              get: () => (element.getAttribute("data-state") === "closed" ? "exit" : "enter"),
            });
          }
          return style;
        });
        useUiStore.getState().setAddProjectOpen(true);
      }
      render(
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>
            {showDialog ? <AddProjectDialog /> : <ProjectSourcePicker onCreated={onCreated} />}
          </QueryClientProvider>
        </ClientProvider>,
      );

      if (scenario === "folder") {
        const folderInput = await screen.findByLabelText("Folder path");
        fireEvent.change(folderInput, { target: { value: createdProj.path } });
        const form = folderInput.closest("form");
        if (!form) throw new Error("Expected form element");
        fireEvent.submit(form);
      } else {
        fireEvent.click(screen.getByRole("button", { name: /Clone from GitHub/ }));
        fireEvent.change(screen.getByPlaceholderText("https://github.com/owner/repo"), {
          target: { value: "owner/repo" },
        });
      }

      const submitBtn = screen.getByTestId("add-project-submit");
      await waitFor(() => expect((submitBtn as HTMLButtonElement).disabled).toBe(false));
      vi.useFakeTimers();
      await act(async () => fireEvent.click(submitBtn));
      await act(() => vi.advanceTimersByTimeAsync(0));

      expect(client.createProject).not.toHaveBeenCalled();
      if (scenario !== "folder") {
        expect(client.cloneProject).toHaveBeenCalledExactlyOnceWith({ url: "owner/repo" });
      } else {
        expect(client.cloneProject).not.toHaveBeenCalled();
      }
      expect(client.afOp).toHaveBeenCalledExactlyOnceWith("project-add", {
        path: createdProj.path,
      });
      if (scenario === "registration failure") {
        expect(toast.error).toHaveBeenCalledExactlyOnceWith("Couldn't add the project", {
          description: "project moved",
        });
        expect(toast.success).not.toHaveBeenCalled();
        expect(onCreated).not.toHaveBeenCalled();
        return;
      }

      expect(toast.success).toHaveBeenCalledExactlyOnceWith("Added delayed-proj");
      expect(toast.info).toHaveBeenCalledWith("Kit: installed");
      expect(screen.getByRole("status").textContent).toMatch(/waiting/i);
      await act(() => vi.advanceTimersByTimeAsync(5500));
      expect(onCreated).not.toHaveBeenCalled();
      expect(toast.error).not.toHaveBeenCalled();

      if (showDialog) {
        await act(() => vi.advanceTimersByTimeAsync(15_000));
        expect((submitBtn as HTMLButtonElement).disabled).toBe(true);
        expect(navigate).not.toHaveBeenCalled();
        expect(screen.getByRole("status").textContent).toMatch(/waiting/i);
        if (scenario === "closed dialog") {
          fireEvent.click(screen.getByRole("button", { name: "Close" }));
        }
        await act(() => vi.advanceTimersByTimeAsync(5000));
        expect(
          document.querySelector('[data-slot="dialog-content"][data-state="closed"]'),
        ).not.toBeNull();
        await act(async () => queryClient.setQueryData(snapshotKey, { ...projectedSnapshot }));
        if (scenario === "closed dialog") {
          expect(navigate).not.toHaveBeenCalled();
        } else {
          expect(navigate).toHaveBeenCalledExactlyOnceWith({
            to: "/projects/$projectId/new",
            params: { projectId: createdProj.id },
          });
        }
        expect(useUiStore.getState().addProjectOpen).toBe(false);
      } else {
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.projects).toEqual([sqliteProject]);
        await act(() => vi.advanceTimersByTimeAsync(1500));
        expect(onCreated).toHaveBeenCalledExactlyOnceWith(createdProj.id);
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.projects).toEqual([createdProj]);
      }
      expect(toast.error).not.toHaveBeenCalled();
    },
  );

  it("makes a project from a name alone and opens it", async () => {
    const client = createMockClient();
    const make = vi.spyOn(client, "createEmptyProject");
    const clone = vi.spyOn(client, "cloneProject");
    const onCreated = vi.fn();
    renderPicker(client, onCreated);
    fireEvent.click(screen.getByTestId("add-project-source-empty"));
    const submit = screen.getByTestId<HTMLButtonElement>("add-project-submit");
    const name = screen.getByLabelText("Project name");
    fireEvent.change(name, { target: { value: "   " } });
    expect(submit.disabled).toBe(true);
    fireEvent.keyDown(name, { key: "Enter" });
    expect(make).not.toHaveBeenCalled();
    fireEvent.change(name, { target: { value: " 봄 모집 캠페인 " } });
    fireEvent.keyDown(name, { key: "Enter", isComposing: true });
    expect(make).not.toHaveBeenCalled();
    fireEvent.keyDown(name, { key: "Enter" });
    fireEvent.click(submit);
    await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
    expect(make).toHaveBeenCalledExactlyOnceWith({ name: "봄 모집 캠페인" });
    expect(clone).not.toHaveBeenCalled();
    expect(toast.success).toHaveBeenCalledExactlyOnceWith("Added 봄 모집 캠페인");
  });

  it.each([
    [400, "invalid_project_name", /This name can't be used/],
    [409, "project_folder_exists", /already exists/],
    [400, "project_folder_unavailable", /Couldn't make a new folder/],
    [503, "git_not_found", /Git isn't installed/],
    [502, "git_init_failed", /it was removed/],
  ])("says next to the name why it was refused: %i %s", async (status, code, reason) => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ error: { code, message: "refused" } }, { status })),
    );
    const onCreated = vi.fn();
    renderPicker(createHttpClient("http://desk"), onCreated);
    fireEvent.click(screen.getByTestId("add-project-source-empty"));
    const name = screen.getByLabelText("Project name");
    fireEvent.change(name, { target: { value: "taken" } });
    fireEvent.click(screen.getByTestId("add-project-submit"));
    const alert = (await screen.findByRole("alert")).textContent;
    expect(alert).toMatch(reason);
    expect(alert?.includes("refused")).toBe(
      code === "project_folder_unavailable" || code === "git_init_failed",
    );
    expect(name.getAttribute("aria-invalid")).toBe("true");
    expect(toast.error).not.toHaveBeenCalled();
    fireEvent.change(name, { target: { value: "other" } });
    expect(screen.queryByRole("alert")).toBeNull();
    expect(onCreated).not.toHaveBeenCalled();
  });

  it("doesn't call a project made when af refuses it with HTTP 200", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        Response.json({ code: 2, stdout: "", stderr: "af: project_moved", timedOut: false }),
      ),
    );
    const onCreated = vi.fn();
    renderPicker(createHttpClient("http://desk"), onCreated);
    fireEvent.click(screen.getByTestId("add-project-source-empty"));
    fireEvent.change(screen.getByLabelText("Project name"), { target: { value: "moved" } });
    fireEvent.click(screen.getByTestId("add-project-submit"));
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledExactlyOnceWith("Couldn't add the project", {
        description: "af: project_moved",
      }),
    );
    expect(toast.success).not.toHaveBeenCalled();
    expect(onCreated).not.toHaveBeenCalled();
  });

  it("renders direct remote folder path input without pickFolder or listDirectory in remote attach mode", async () => {
    const mockClient = createMockClient();
    const listDirectory = vi.fn();
    const afOp = vi.fn(async () => ({
      code: 0,
      stdout: "",
      stderr: "",
      timedOut: false,
      registration: {
        project: { id: "p-remote", path: "/srv/repos/demo" },
        added: true,
        kit: { action: "installed" as const, version: "0.2.0", capabilities: [] },
      },
    }));
    const client: CodeDenClient = {
      ...mockClient,
      kind: "http",
      listDirectory,
      afOp,
    };

    vi.spyOn(platform.capabilities, "folderPicker", "get").mockReturnValue(true);
    const remoteAttachSpy = vi.spyOn(platform, "remoteAttach").mockResolvedValue(true);
    const pickFolderSpy = vi.spyOn(platform, "pickFolder");

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <ProjectSourcePicker onCreated={vi.fn()} />
        </QueryClientProvider>
      </ClientProvider>,
    );

    const input = await screen.findByTestId("remote-folder-path-input");
    expect(remoteAttachSpy).toHaveBeenCalled();
    expect(pickFolderSpy).not.toHaveBeenCalled();
    expect(listDirectory).not.toHaveBeenCalled();
    expect(screen.queryByTestId("native-folder-field")).toBeNull();

    fireEvent.change(input, { target: { value: "/srv/repos/demo" } });
    const submitBtn = screen.getByTestId("add-project-submit");
    expect((submitBtn as HTMLButtonElement).disabled).toBe(false);

    await act(async () => fireEvent.click(submitBtn));
    expect(afOp).toHaveBeenCalledWith("project-add", { path: "/srv/repos/demo" });
    expect(listDirectory).not.toHaveBeenCalled();
  });

  it.each([
    {
      name: "tools_lock_missing",
      error: new ApiRequestError(
        502,
        "tools_lock_missing",
        "Missing tools.lock.json at /tmp/desk home/tools.lock.json and AF_BIN is not set",
      ),
      expectedCode: "tools_lock_missing",
      expectedCommand: "af tools resolve",
      expectedHint: "AF_BIN",
      forbiddenHint: null,
      expectedLockText: "/tmp/desk home/tools.lock.json",
    },
    {
      name: "tools_lock_invalid_mismatch",
      error: new ApiRequestError(
        502,
        "tools_lock_invalid",
        "AF_BIN (/tmp/a/af) does not match tools.lock.json (/tmp/desk home/af)",
      ),
      expectedCode: "tools_lock_invalid",
      expectedCommand: "af tools resolve",
      expectedHint: "AF_BIN",
      forbiddenHint: null,
      expectedLockText: "/tmp/desk home/af",
    },
    {
      name: "af_not_executable",
      error: new ApiRequestError(
        502,
        "af_not_executable",
        "Locked af path is not executable: /tmp/bin/af",
      ),
      expectedCode: "af_not_executable",
      expectedCommand: "af tools resolve",
      expectedHint: "AF_BIN",
      forbiddenHint: null,
      expectedLockText: "tools.lock.json",
    },
    {
      name: "state_root_resolution_failed",
      error: new ApiRequestError(
        502,
        "state_root_resolution_failed",
        "AGENT_FLOW_STATE_ROOT must be an absolute path: rel/state",
      ),
      expectedCode: "state_root_resolution_failed",
      expectedCommand: null,
      expectedHint: "AGENT_FLOW_STATE_ROOT",
      forbiddenHint: "AF_BIN",
      expectedLockText: null,
    },
    {
      name: "kit_upgrade_blocked",
      error: new ApiRequestError(409, "kit_upgrade_blocked", "Project kit upgrade is blocked"),
      expectedCode: "kit_upgrade_blocked",
      expectedCommand: "af status --all",
      expectedHint: null,
      forbiddenHint: null,
      expectedLockText: null,
    },
    {
      name: "state_root_mismatch",
      error: new ApiRequestError(
        409,
        "state_root_mismatch",
        "Repository is registered under a different AgentFlow state root",
      ),
      expectedCode: "state_root_mismatch",
      expectedCommand: "af project add --rebind",
      expectedHint: "AGENT_FLOW_STATE_ROOT",
      forbiddenHint: null,
      expectedLockText: null,
    },
    {
      name: "af_failed_fallback_kit_upgrade_blocked",
      error: new ApiRequestError(200, "af_failed", "af project-add failed (exit 78)", {
        exitCode: 78,
        stderr: "af: kit_upgrade_blocked: unfinished run exists",
        stdout: "",
        timedOut: false,
      }),
      expectedCode: "kit_upgrade_blocked",
      expectedCommand: "af status --all",
      expectedHint: null,
      forbiddenHint: null,
      expectedLockText: null,
    },
  ])(
    "renders inline remediation alert instead of generic toast for $name",
    async ({
      error,
      expectedCode,
      expectedCommand,
      expectedHint,
      forbiddenHint,
      expectedLockText,
    }) => {
      const mockClient = createMockClient();
      const client: CodeDenClient = {
        ...mockClient,
        kind: "http",
        afOp: vi.fn(async () => {
          throw error;
        }),
        listDirectory: vi.fn(async () => ({
          path: "/work",
          parent: null,
          home: "/work",
          roots: [],
          truncated: false,
          entries: [{ name: "repo", path: "/work/repo", hidden: false, isGitRepo: true }],
        })),
      };

      const queryClient = new QueryClient({
        defaultOptions: { queries: { retry: false } },
      });
      useUiStore.getState().setAddProjectOpen(true);

      render(
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>
            <AddProjectDialog />
          </QueryClientProvider>
        </ClientProvider>,
      );

      const folderInput = await screen.findByLabelText("Folder path");
      fireEvent.change(folderInput, { target: { value: "/work/repo" } });
      const form = folderInput.closest("form");
      if (!form) throw new Error("Expected form element");
      fireEvent.submit(form);

      const submitBtn = screen.getByTestId("add-project-submit");
      await waitFor(() => expect((submitBtn as HTMLButtonElement).disabled).toBe(false));
      await act(async () => fireEvent.click(submitBtn));

      const alert = await screen.findByTestId("project-add-remediation-alert");
      expect(alert.getAttribute("role")).toBe("alert");
      expect(alert.getAttribute("data-remediation-code")).toBe(expectedCode);
      if (expectedCommand) {
        expect(alert.textContent).toContain(expectedCommand);
      } else {
        expect(alert.textContent).not.toContain("af tools resolve");
      }
      if (expectedHint) {
        expect(alert.textContent).toContain(expectedHint);
      }
      if (forbiddenHint) {
        expect(alert.textContent).not.toContain(forbiddenHint);
      }
      if (expectedLockText) {
        expect(alert.textContent).toContain(expectedLockText);
      }
      expect(toast.error).not.toHaveBeenCalled();
      expect(navigate).not.toHaveBeenCalled();
      expect(useUiStore.getState().addProjectOpen).toBe(true);
    },
  );

  it("handles blocked kit registration and localized copy button feedback", async () => {
    const mockClient = createMockClient();
    const writeClipboardSpy = vi.spyOn(platform, "writeClipboard").mockResolvedValue(true);
    let callCount = 0;
    const client: CodeDenClient = {
      ...mockClient,
      kind: "http",
      afOp: vi.fn(async () => {
        callCount += 1;
        if (callCount === 1) {
          throw new ApiRequestError(
            502,
            "tools_lock_missing",
            "Missing tools.lock.json at /tmp/desk/tools.lock.json and AF_BIN is not set",
          );
        }
        return {
          code: 0,
          stdout: "",
          stderr: "",
          timedOut: false,
          registration: {
            project: { id: "p-blocked", path: "/work/repo" },
            added: false,
            kit: { action: "blocked" as const, version: "0.2.0", capabilities: [] },
          },
        };
      }),
      listDirectory: vi.fn(async () => ({
        path: "/work",
        parent: null,
        home: "/work",
        roots: [],
        truncated: false,
        entries: [{ name: "repo", path: "/work/repo", hidden: false, isGitRepo: true }],
      })),
    };

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setAddProjectOpen(true);
    });

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <AddProjectDialog />
        </QueryClientProvider>
      </ClientProvider>,
    );

    const folderInput = await screen.findByLabelText("Folder path");
    fireEvent.change(folderInput, { target: { value: "/work/repo" } });
    const form = folderInput.closest("form");
    if (!form) throw new Error("Expected form element");
    fireEvent.submit(form);

    const submitBtn = screen.getByTestId("add-project-submit");
    await waitFor(() => expect((submitBtn as HTMLButtonElement).disabled).toBe(false));
    await act(async () => fireEvent.click(submitBtn));

    const firstAlert = await screen.findByTestId("project-add-remediation-alert");
    expect(firstAlert.getAttribute("data-remediation-code")).toBe("tools_lock_missing");
    const copyBtn = screen.getByRole("button", { name: "복구 명령 복사" });
    await act(async () => fireEvent.click(copyBtn));
    expect(writeClipboardSpy).toHaveBeenCalledWith("af tools resolve");
    expect(toast.success).toHaveBeenCalledWith("복구 명령을 복사했습니다");

    await act(async () => fireEvent.click(submitBtn));
    const blockedAlert = await screen.findByTestId("project-add-remediation-alert");
    expect(blockedAlert.getAttribute("data-remediation-code")).toBe("kit_upgrade_blocked");
    expect(blockedAlert.textContent).toContain("af status --all");
    expect(toast.error).not.toHaveBeenCalled();
    expect(navigate).not.toHaveBeenCalled();
  });

  it("constrains DialogContent grid track and wraps long lock paths inside AddProjectDialog", async () => {
    const longPath =
      "/Users/tester/workspaces/very-long-organization-name/nested-monorepo-package/codebase-gardener-demo";
    const longLockPath = `${longPath}/.agent-flow/state/tools.lock.json`;
    const client = {
      ...createMockClient(),
      afOp: vi
        .fn()
        .mockRejectedValue(
          new ApiRequestError(
            502,
            "tools_lock_missing",
            `tools.lock.json missing at ${longLockPath}`,
          ),
        ),
      listDirectory: vi.fn(async () => ({
        path: longPath,
        parent: "/Users/tester/workspaces",
        home: "/Users/tester",
        roots: [],
        truncated: false,
        entries: [{ name: "repo", path: `${longPath}/repo`, hidden: false, isGitRepo: true }],
      })),
    };

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setAddProjectOpen(true);
    });

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <AddProjectDialog />
        </QueryClientProvider>
      </ClientProvider>,
    );

    const dialog = await screen.findByRole("dialog");
    expect(dialog.className).toContain("grid-cols-1");

    const folderInput = await screen.findByLabelText("Folder path");
    fireEvent.change(folderInput, { target: { value: longPath } });
    const form = folderInput.closest("form");
    if (!form) throw new Error("Expected form element");
    fireEvent.submit(form);

    const submitBtn = screen.getByTestId("add-project-submit");
    await waitFor(() => expect((submitBtn as HTMLButtonElement).disabled).toBe(false));
    await act(async () => fireEvent.click(submitBtn));

    const alert = await screen.findByTestId("project-add-remediation-alert");
    expect(alert.className).toContain("min-w-0");
    expect(alert.className).toContain("overflow-hidden");
    expect(alert.textContent).toContain(longLockPath);
    const lockCode = alert.querySelector("code.break-all");
    expect(lockCode).not.toBeNull();
  });
});
