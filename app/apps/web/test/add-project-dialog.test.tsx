import type { Project, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ProjectSourcePicker } from "@/components/setup/add-project-dialog";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";

describe("ProjectSourcePicker", () => {
  it("polls snapshot until registered af project appears", async () => {
    const mockClient = createMockClient();
    const baseSnapshot = await mockClient.getSnapshot();
    const createdProj: Project = {
      ...(fixtureProjects[0] as Project),
      id: "p-delayed",
      name: "delayed-proj",
      path: "/work/delayed-proj",
    };

    let getSnapshotCalls = 0;
    const client = {
      ...mockClient,
      afOp: vi.fn(async (op: string) => {
        if (op === "project-add") {
          return {
            code: 0,
            project: { id: "p-delayed", path: "/work/delayed-proj" },
            kit: { action: "installed" },
          };
        }
        return mockClient.afOp(op as never, {} as never);
      }),
      getSnapshot: vi.fn(async (): Promise<Snapshot> => {
        getSnapshotCalls += 1;
        if (getSnapshotCalls === 1) {
          return { ...baseSnapshot, projects: [] };
        }
        return { ...baseSnapshot, projects: [createdProj] };
      }),
      listDirectory: vi.fn(async () => ({
        path: "/work",
        parent: null,
        home: "/work",
        roots: [],
        entries: [
          { name: "delayed-proj", path: "/work/delayed-proj", hidden: false, isGitRepo: true },
        ],
      })),
    } as unknown as CodeDenClient;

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

    const folderInput = await screen.findByLabelText("Folder path");
    fireEvent.change(folderInput, { target: { value: "/work/delayed-proj" } });
    const form = folderInput.closest("form");
    if (!form) throw new Error("Expected form element");
    fireEvent.submit(form);

    const submitBtn = screen.getByTestId("add-project-submit");
    await waitFor(() => expect((submitBtn as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(submitBtn);

    await waitFor(() => {
      expect(onCreated).toHaveBeenCalledWith("p-delayed");
    });
    expect(getSnapshotCalls).toBeGreaterThanOrEqual(2);
  });
});
