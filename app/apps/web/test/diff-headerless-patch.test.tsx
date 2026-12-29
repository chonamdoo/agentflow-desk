import type { DiffFile } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { render, screen, waitFor } from "@testing-library/react";
import { expect, it } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { createAppRouter } from "@/router";
import { useLayoutStore } from "@/stores/layout";
import "./focused-deeplink-setup";

const hunk = "@@ -1,1 +1,1 @@\n-const total = 0;\n+const total = 1;\n";

const oneFile = (name: string) =>
  `diff --git a/${name} b/${name}\n--- a/${name}\n+++ b/${name}\n${hunk}`;

const file = (path: string, change: DiffFile["change"], patch: string): DiffFile => ({
  path,
  change,
  patch,
  additions: patch ? 1 : 0,
  deletions: change === "modify" ? 1 : 0,
});

const card = (path: string) => document.querySelector(`[data-file="${path}"]`);

it("헤더 없는 패치가 있어도 대화가 열린다", async () => {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: 1440,
  });
  const base = createMockClient();
  const client = {
    ...base,
    getDiff: async (...[, scope]: Parameters<typeof base.getDiff>) => ({
      scope,
      turns: [],
      files: [
        file("src/total.ts", "modify", hunk),
        file("src/empty.ts", "add", ""),
        file("src/bare.ts", "add", "+export const bare = true;"),
        file("src/new.ts", "add", "diff --git a/n b/n\n--- /dev/null\n+++ b/n"),
        file("src/moved.ts", "rename", "diff --git a/m b/m\n--- a/m\n+++ b/m"),
        file("src/logo.png", "modify", "diff --git a/l b/l\nBinary files a/l and b/l differ\n"),
        file("src/run.sh", "modify", "diff --git a/r b/r\nold mode 100644\nnew mode 100755\n"),
        file("src/two.ts", "modify", oneFile("a.ts") + oneFile("b.ts")),
        file("src/blank.ts", "modify", `--- \n+++ \n${hunk}`),
        file("src/query.sql", "modify", "--- old comment\n+++ new value"),
        file("", "modify", "@@ -1,1 +1,1 @@\n-old unnamed line\n+new unnamed line\n"),
      ],
    }),
  };
  useLayoutStore.getState().openRightTab("diff");
  render(
    <ClientProvider client={client}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <TooltipProvider>
          <RouterProvider
            router={createAppRouter(
              createMemoryHistory({ initialEntries: ["/sessions/s-checkout"] }),
            )}
          />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );

  await waitFor(() => expect(card("src/total.ts")).not.toBeNull(), { timeout: 10_000 });
  const drawn = (path: string) =>
    card(path)?.querySelector("diffs-container")?.shadowRoot?.textContent;
  await waitFor(() => expect(drawn("src/total.ts")).toContain("const total = 1;"));
  expect(drawn("src/total.ts")).toContain("src/total.ts");
  await waitFor(() => expect(drawn("src/blank.ts")).toContain("src/blank.ts"));
  expect(screen.getByText(/the checkout e2e test fails about 1 in 5 runs/)).toBeTruthy();
  expect(card("src/empty.ts")?.textContent).toContain("src/empty.ts");
  expect(card("src/bare.ts")?.textContent).toContain("+export const bare = true;");
  expect(card("src/new.ts")?.textContent).toContain("No changed lines to show");
  expect(card("src/moved.ts")?.textContent).not.toContain("No changed lines to show");
  expect(card("src/logo.png")?.textContent).not.toContain("No changed lines to show");
  expect(card("src/run.sh")?.textContent).not.toContain("No changed lines to show");
  expect(card("src/two.ts")?.textContent).toContain("+const total = 1;");
  expect(card("src/two.ts")?.textContent).not.toContain("+++ b/a.ts");
  expect(card("src/query.sql")?.textContent).toContain("--- old comment");
  expect(card("src/query.sql")?.textContent).toContain("+++ new value");
  expect(card("")?.textContent).toContain("-old unnamed line");
  expect(card("")?.textContent).toContain("+new unnamed line");
});
