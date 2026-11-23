import type { Project, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { snapshotKey } from "@/lib/queries";

describe("ProjectSourcePicker", () => {
  it.each(["folder", "clone"] as const)(
    "%s waits for the authoritative AF project before navigating",
    async (source) => {
      const mockClient = createMockClient();
      const baseSnapshot = await mockClient.getSnapshot();
      const createdProj: Project = {
        ...(fixtureProjects[0] as Project),
        id: "p-delayed",
        name: "delayed-proj",
        path: "/work/delayed-proj",
      };

      const sqliteProject = { ...createdProj, id: "sqlite-project" };
      let getSnapshotCalls = 0;
      const client: CodeDenClient = {
        ...mockClient,
        kind: "http",
        cloneProject: vi.fn(async () => ({ path: createdProj.path })),
        afOp: vi.fn(async () => ({
          code: 0,
          stdout: "",
          stderr: "",
          timedOut: false,
          registration: {
            project: { id: createdProj.id, path: createdProj.path },
            added: true,
            kit: { action: "installed" as const, version: "0.2.0", capabilities: [] },
          },
        })),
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
          getSnapshotCalls += 1;
          if (getSnapshotCalls === 1) {
            return { ...baseSnapshot, projects: [sqliteProject] };
          }
          return {
            ...baseSnapshot,
            projects: [createdProj],
            af: {
              projects: [{ id: createdProj.id, path: createdProj.path, cards: [], runs: [] }],
              cards: [],
              runs: [],
            },
          };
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
      render(
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>
            <ProjectSourcePicker onCreated={onCreated} />
          </QueryClientProvider>
        </ClientProvider>,
      );

      if (source === "folder") {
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
      fireEvent.click(submitBtn);

      await waitFor(() => {
        expect(onCreated).toHaveBeenCalledWith("p-delayed");
      });
      expect(getSnapshotCalls).toBeGreaterThanOrEqual(2);
      expect(client.createProject).not.toHaveBeenCalled();
      if (source === "clone") {
        expect(client.cloneProject).toHaveBeenCalledExactlyOnceWith({ url: "owner/repo" });
      } else {
        expect(client.cloneProject).not.toHaveBeenCalled();
      }
      expect(client.afOp).toHaveBeenCalledWith("project-add", { path: createdProj.path });
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.projects).toEqual([createdProj]);
    },
  );
});
