import { screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { InboxPage } from "@/routes/inbox";
import { approvalItem } from "./support/realtime";
import { renderWithClient } from "./utils";

it.each([
  {
    kind: "approval",
    title: "Review the CLI run changes",
    body: "Action required for CLI changes",
  },
  {
    kind: "question",
    title: "Action needed: CLI run",
    body: "Which configuration should this run use?",
  },
] as const)("renders a CLI $kind title and body in the inbox", async ({ kind, title, body }) => {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  vi.spyOn(client, "getSnapshot").mockResolvedValue({
    ...snapshot,
    inbox: [
      {
        ...approvalItem(snapshot.generatedAt),
        id: `af:p-storefront:c2:${kind}:0`,
        kind,
        title,
        body,
      },
    ],
  });

  renderWithClient(<InboxPage />, client, { withRouter: true });
  expect(await screen.findByRole("heading", { name: title })).toBeTruthy();
  expect(screen.getByText(body)).toBeTruthy();
});

it.each(["run_failed", "cleanup_failed"] as const)(
  "keeps the AF %s message visible without legacy session action buttons",
  async (kind) => {
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const title = `CLI problem: ${kind}`;
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      inbox: [
        {
          ...approvalItem(snapshot.generatedAt),
          id: `af:p-storefront:run:1:${kind}`,
          kind,
          title,
          body: "Inspect this run in AgentFlow.",
          sessionId: null,
        },
      ],
    });

    renderWithClient(<InboxPage />, client, { withRouter: true });
    expect(await screen.findByRole("heading", { name: title })).toBeTruthy();
    expect(screen.getByText("Inspect this run in AgentFlow.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^(dismiss|retry|try again)$/i })).toBeNull();
  },
);
