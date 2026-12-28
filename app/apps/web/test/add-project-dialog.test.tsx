import type { Project, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AddProjectDialog, ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { ApiRequestError, ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";

vi.mock("sonner", () => ({ toast: { error: vi.fn(), info: vi.fn(), success: vi.fn() } }));
const { navigate } = vi.hoisted(() => ({ navigate: vi.fn() }));
vi.mock("@tanstack/react-router", () => ({ useNavigate: () => navigate }));

afterEach(() => {
  act(() => {
    useUiStore.getState().setAddProjectOpen(false);
    useConnectionStore.setState({ viewOnly: false, disconnected: false });
    useLocaleStore.getState().setLanguage("en");
  });
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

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
          fireEvent.click(screen.getByRole("button", { name: /^(Close|닫기)$/ }));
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
        "Repository is registered under a different Nara state root",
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

    const folderInput = await screen.findByLabelText("폴더 경로");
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

    const folderInput = await screen.findByLabelText("폴더 경로");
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

  it("creates an empty project, blocks double submit, rejects non-zero code, and shows the created path", async () => {
    const mockClient = createMockClient();
    const baseSnapshot = await mockClient.getSnapshot();
    const createdProj: Project = {
      ...(fixtureProjects[0] as Project),
      id: "p-empty",
      name: "our-map",
      path: "/home/alice/AgentFlow/our-map",
    };
    const projectedSnapshot: Snapshot = {
      ...baseSnapshot,
      projects: [createdProj],
      af: {
        projects: [{ id: createdProj.id, path: createdProj.path, cards: [], runs: [] }],
        cards: [],
        runs: [],
      },
    };
    let resolveFirst: (value: Awaited<ReturnType<CodeDenClient["createEmptyProject"]>>) => void =
      () => {};
    let resolveSnapshot: (value: Snapshot) => void = () => {};
    const createEmptyProject = vi
      .fn<CodeDenClient["createEmptyProject"]>()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveFirst = resolve;
          }),
      )
      .mockResolvedValueOnce({
        code: 0,
        stdout: "",
        stderr: "",
        timedOut: false,
        registration: {
          project: { id: createdProj.id, path: createdProj.path },
          added: true,
          kit: { action: "installed", version: "0.2.0", capabilities: [] },
        },
      });
    const client: CodeDenClient = {
      ...mockClient,
      kind: "http",
      createEmptyProject,
      getSnapshot: vi.fn(
        () =>
          new Promise<Snapshot>((resolve) => {
            resolveSnapshot = resolve;
          }),
      ),
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const onCreated = vi.fn();
    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <ProjectSourcePicker onCreated={onCreated} />
        </QueryClientProvider>
      </ClientProvider>,
    );

    const nameInput = screen.getByTestId<HTMLInputElement>("empty-project-name-input");
    const submitBtn = screen.getByTestId<HTMLButtonElement>("create-empty-project-submit");
    fireEvent.change(nameInput, { target: { value: "  our-map  " } });
    fireEvent.click(submitBtn);
    fireEvent.click(submitBtn);
    await waitFor(() => expect(createEmptyProject).toHaveBeenCalled());
    expect(createEmptyProject).toHaveBeenCalledTimes(1);
    expect(createEmptyProject).toHaveBeenCalledWith({ name: "our-map" });

    await act(async () => {
      resolveFirst({
        code: 2,
        stdout: "",
        stderr: "project_moved",
        timedOut: false,
      });
    });

    const errAlert = await screen.findByTestId("empty-project-error");
    expect(errAlert.getAttribute("data-error-code")).toBe("af_failed");
    expect(nameInput.value.trim()).toBe("our-map");
    expect(onCreated).not.toHaveBeenCalled();

    await act(async () => {
      fireEvent.click(submitBtn);
    });
    expect(toast.success).toHaveBeenCalledWith("Created our-map", {
      description: createdProj.path,
    });
    expect(screen.getByTestId("empty-project-created-path").textContent).toContain(
      createdProj.path,
    );
    await act(async () => {
      resolveSnapshot(projectedSnapshot);
    });
    await waitFor(() => expect(onCreated).toHaveBeenCalledExactlyOnceWith(createdProj.id));
  });

  it.each([
    ["git_not_found", "no git", "Git"],
    ["af_failed", "af project-add failed (exit 1): add failed", "add failed"],
    ["offline", "오프라인 상태입니다.", "오프라인"],
  ])(
    "says why an empty project failed with %s after the dialog was closed",
    async (code, message, shown) => {
      let fail: (error: Error) => void = () => undefined;
      const client: CodeDenClient = {
        ...createMockClient(),
        kind: "http",
        createEmptyProject: () =>
          new Promise<never>((_, reject) => {
            fail = reject;
          }),
      };
      act(() => {
        useLocaleStore.getState().setLanguage("ko");
        useUiStore.getState().setAddProjectOpen(true);
      });
      render(
        <QueryClientProvider client={new QueryClient()}>
          <ClientProvider client={client}>
            <AddProjectDialog />
          </ClientProvider>
        </QueryClientProvider>,
      );
      fireEvent.change(await screen.findByTestId("empty-project-name-input"), {
        target: { value: "notes" },
      });
      fireEvent.click(screen.getByTestId("create-empty-project-submit"));
      await screen.findByText("만드는 중…");
      act(() => useUiStore.getState().setAddProjectOpen(false));
      await waitFor(() => expect(screen.queryByTestId("create-empty-project-submit")).toBeNull());
      await act(async () => fail(new ApiRequestError(503, code, message)));
      expect(toast.error).toHaveBeenCalledTimes(1);
      expect(vi.mocked(toast.error).mock.calls[0]?.[1]?.description).toContain(shown);
    },
  );

  it("includes both title and reason in the toast when a classified failure arrives after closing the dialog", async () => {
    let fail: (error: Error) => void = () => undefined;
    const client: CodeDenClient = {
      ...createMockClient(),
      kind: "http",
      afOp: vi.fn(
        () =>
          new Promise<never>((_, reject) => {
            fail = reject;
          }),
      ),
      listDirectory: vi.fn(async () => ({
        path: "/work",
        parent: null,
        home: "/work",
        roots: [],
        truncated: false,
        entries: [{ name: "repo", path: "/work/repo", hidden: false, isGitRepo: true }],
      })),
    };
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setAddProjectOpen(true);
    });
    render(
      <ClientProvider client={client}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <AddProjectDialog />
        </QueryClientProvider>
      </ClientProvider>,
    );
    const folderInput = await screen.findByLabelText("폴더 경로");
    fireEvent.change(folderInput, { target: { value: "/work/repo" } });
    const form = folderInput.closest("form");
    if (!form) throw new Error("Expected form element");
    fireEvent.submit(form);
    const submitBtn = screen.getByTestId("add-project-submit");
    await waitFor(() => expect((submitBtn as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(submitBtn);
    await waitFor(() => expect(client.afOp).toHaveBeenCalledTimes(1));
    act(() => useUiStore.getState().setAddProjectOpen(false));
    await waitFor(() => expect(screen.queryByTestId("add-project-submit")).toBeNull());
    await act(async () =>
      fail(new ApiRequestError(502, "tools_lock_missing", "Missing tools.lock.json")),
    );
    expect(toast.error).toHaveBeenCalledTimes(1);
    const description = vi.mocked(toast.error).mock.calls[0]?.[1]?.description;
    expect(description).toContain("Nara 실행 설정(tools.lock.json)이 없습니다");
    expect(description).toContain(
      "터미널에서 아래 명령으로 tools.lock.json을 생성하거나 AF_BIN 환경 변수를 설정한 뒤 다시 시도해 주세요.",
    );
    expect(description).toContain("af tools resolve");
  });

  it("maps empty project errors to Korean guidance, keeps the typed name, and reveals an existing project on conflict", async () => {
    const mockClient = createMockClient();
    const baseSnapshot = await mockClient.getSnapshot();
    const existingProj: Project = {
      ...(fixtureProjects[0] as Project),
      id: "p-existing",
      name: "우리: 지도",
      path: "/home/alice/AgentFlow/우리: 지도",
    };
    const cases: ReadonlyArray<[string, string]> = [
      ["invalid_project_name", "bad name"],
      ["project_folder_unavailable", "no folder"],
      [
        "project_folder_exists",
        `같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: ${existingProj.path}`,
      ],
      ["git_not_found", "no git"],
      ["git_init_failed", "init failed"],
      ["project_add_restricted", "restricted"],
      ["forbidden", "forbidden"],
      ["readonly_forbidden", "read only"],
      ["owner_approval_required", "owner only"],
      ["mystery_error", "unexpected"],
    ];
    let idx = 0;
    const createEmptyProject = vi.fn<CodeDenClient["createEmptyProject"]>(async () => {
      const entry = cases[idx];
      idx += 1;
      if (!entry) throw new Error("unexpected extra call");
      throw new ApiRequestError(400, entry[0], entry[1]);
    });
    const getSnapshot = vi.fn(async () => ({
      ...baseSnapshot,
      projects: [existingProj],
    }));
    const client: CodeDenClient = {
      ...mockClient,
      kind: "http",
      createEmptyProject,
      getSnapshot,
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const onCreated = vi.fn();
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <ProjectSourcePicker onCreated={onCreated} />
        </QueryClientProvider>
      </ClientProvider>,
    );

    const nameInput = screen.getByTestId<HTMLInputElement>("empty-project-name-input");
    const submitBtn = screen.getByTestId<HTMLButtonElement>("create-empty-project-submit");
    fireEvent.change(nameInput, { target: { value: existingProj.name } });

    const sameAsForbidden = new Set(["readonly_forbidden", "owner_approval_required"]);
    const seenTitles = new Set<string>();
    for (const [code] of cases) {
      await act(async () => {
        fireEvent.click(submitBtn);
      });
      const alert = await screen.findByTestId("empty-project-error");
      expect(alert.getAttribute("data-error-code")).toBe(code);
      expect(nameInput.value).toBe(existingProj.name);
      const title = alert.querySelector(".font-semibold")?.textContent ?? "";
      expect(title.length).toBeGreaterThan(0);
      expect(seenTitles.has(title)).toBe(sameAsForbidden.has(code));
      seenTitles.add(title);
      if (code === "project_folder_exists") {
        const openBtn = await screen.findByTestId("empty-project-open-existing");
        expect(getSnapshot).toHaveBeenCalled();
        fireEvent.click(openBtn);
        expect(onCreated).toHaveBeenCalledWith(existingProj.id);
      }
    }
  });

  it.each([
    ["add-project-view-only", { viewOnly: true }],
    ["add-project-offline", { disconnected: true }],
  ] as const)("locks creating an empty project and says why (%s)", async (notice, connection) => {
    const mockClient = createMockClient();
    const createEmptyProject = vi.fn<CodeDenClient["createEmptyProject"]>();
    act(() => useConnectionStore.setState(connection));
    render(
      <ClientProvider client={{ ...mockClient, kind: "http", createEmptyProject }}>
        <QueryClientProvider client={new QueryClient()}>
          <ProjectSourcePicker onCreated={vi.fn()} />
        </QueryClientProvider>
      </ClientProvider>,
    );
    const name = screen.getByTestId<HTMLInputElement>("empty-project-name-input");
    fireEvent.change(name, { target: { value: "우리-지도" } });
    const submit = screen.getByTestId<HTMLButtonElement>("create-empty-project-submit");
    expect(submit.disabled).toBe(true);
    await act(async () => {
      fireEvent.submit(submit.closest("form") as HTMLFormElement);
    });
    expect(createEmptyProject).not.toHaveBeenCalled();
    expect(screen.getByTestId(notice).textContent).toBeTruthy();
    expect(name.value).toBe("우리-지도");
    act(() => useConnectionStore.setState({ viewOnly: false, disconnected: false }));
    expect(submit.disabled).toBe(false);
  });

  it("hides project mode selector when projects.modes is unavailable and creates general 201 project without registration when available", async () => {
    const mockClient = createMockClient();
    const baseSnapshot = await mockClient.getSnapshot();
    const onCreated = vi.fn();

    const hiddenClient: CodeDenClient = {
      ...mockClient,
      kind: "http",
      getSnapshot: async () => ({
        ...baseSnapshot,
        capabilities: { schema: 1, items: {} },
      }),
    };
    const hiddenQueryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    hiddenQueryClient.setQueryData(snapshotKey, {
      ...baseSnapshot,
      capabilities: { schema: 1, items: {} },
    });
    const hiddenView = render(
      <ClientProvider client={hiddenClient}>
        <QueryClientProvider client={hiddenQueryClient}>
          <ProjectSourcePicker onCreated={onCreated} />
        </QueryClientProvider>
      </ClientProvider>,
    );
    await waitFor(() => expect(screen.getByTestId("empty-project-name-input")).toBeTruthy());
    expect(screen.queryByTestId("empty-project-mode-group")).toBeNull();
    hiddenView.unmount();

    const createdId = "proj-general-201";
    const createdPath = "/Users/me/AgentFlow/notes";
    let created = false;
    const generalProject = {
      ...(baseSnapshot.projects[0] as (typeof baseSnapshot.projects)[number]),
      id: createdId,
      name: "notes",
      slug: "notes",
      path: createdPath,
      kind: "local" as const,
      isGitRepo: false,
      projectMode: "general" as const,
      codeScopeGlobs: null,
      archivedAt: null,
    };
    const createEmptyProject = vi.fn<CodeDenClient["createEmptyProject"]>(async () => {
      created = true;
      return {
        project: {
          id: createdId,
          path: createdPath,
          isGitRepo: false,
          projectMode: "general",
          codeScopeGlobs: null,
        },
        created: true,
      };
    });
    const enabledSnapshot = {
      ...baseSnapshot,
      capabilities: {
        schema: 1,
        items: { "projects.modes": { state: "available" as const } },
      },
      af: undefined,
    };
    const enabledClient: CodeDenClient = {
      ...mockClient,
      kind: "http",
      createEmptyProject,
      getSnapshot: async () => ({
        ...enabledSnapshot,
        projects: created ? [...baseSnapshot.projects, generalProject] : baseSnapshot.projects,
      }),
    };
    const enabledQueryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    enabledQueryClient.setQueryData(snapshotKey, enabledSnapshot);
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    render(
      <ClientProvider client={enabledClient}>
        <QueryClientProvider client={enabledQueryClient}>
          <ProjectSourcePicker onCreated={onCreated} />
        </QueryClientProvider>
      </ClientProvider>,
    );

    const generalRadio = await screen.findByRole<HTMLInputElement>("radio", {
      name: "일반 프로젝트",
    });
    fireEvent.click(generalRadio);
    expect(generalRadio.checked).toBe(true);
    fireEvent.change(screen.getByTestId("empty-project-name-input"), {
      target: { value: "notes" },
    });
    fireEvent.click(screen.getByTestId("create-empty-project-submit"));

    await waitFor(() =>
      expect(createEmptyProject).toHaveBeenCalledWith({ name: "notes", projectMode: "general" }),
    );
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith(createdId));
  });
});
