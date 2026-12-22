import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("real server bot dashboard lifecycle (incl. 410 revoke) and bot memory CRUD/propose/approve/pack/expire", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);

    const created = await page.request.post(`${server.url}/api/bots`, {
      headers,
      data: {
        displayName: "Wave3 Parity Bot",
        slug: "wave3-parity-bot",
        role: "Tracks milestones and memory",
      },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const createdJson = (await created.json()) as { bot: { botId: string } };
    const botId = createdJson.bot.botId;

    const proposed = await page.request.post(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/memory/propose`,
      {
        headers,
        data: {
          sourceRunId: "run-e2e-1",
          title: "Proposed run note",
          body: "Learned from run-e2e-1",
          sourceTaint: 1,
          sourceRef: "run:run-e2e-1",
        },
      },
    );
    expect(proposed.status(), await proposed.text()).toBe(201);
    const proposedJson = (await proposed.json()) as { note: { noteId: string; status: string } };
    const proposedNoteId = proposedJson.note.noteId;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots`);
    await expect(page.getByText("Wave3 Parity Bot").first()).toBeVisible();
    await page.getByText("Wave3 Parity Bot").first().click();
    await page
      .getByRole("button", { name: /^설정( 열기)?$/ })
      .first()
      .click();

    await expect(page.getByTestId("bot-inspector")).toBeVisible();

    await expect(page.getByTestId("bot-dashboard-state")).toHaveText("empty");
    await expect(page.getByTestId("bot-dashboard-goal-input")).toBeHidden();
    await page.getByTestId("bot-dashboard-state").click();
    await page.getByTestId("bot-dashboard-goal-input").fill("Ship Wave 3 web parity");
    await page.getByTestId("bot-dashboard-milestone-input").fill("Wire dashboard and memory");
    await page.getByTestId("bot-dashboard-preview-btn").click();
    await expect(page.getByTestId("bot-dashboard-preview-box")).toBeVisible();

    await page.getByTestId("bot-dashboard-confirm-btn").click();
    await expect(page.getByTestId("bot-dashboard-state")).toHaveText("confirmed");

    await page.getByTestId("bot-dashboard-metric-id-input").fill("open_issues");
    await page.getByTestId("bot-dashboard-metric-label-input").fill("Open Issues");
    await page.getByTestId("bot-dashboard-metric-value-input").fill("0");
    await page.getByTestId("bot-dashboard-metric-submit-btn").click();
    await expect(page.getByTestId("bot-dashboard-metric-open_issues")).toContainText("0");

    await page.getByTestId("bot-dashboard-decision-title-input").fill("Keep strict Zod");
    await page.getByTestId("bot-dashboard-decision-submit-btn").click();
    await expect(page.getByTestId("bot-dashboard-decisions-section")).toContainText(
      "Keep strict Zod",
    );

    await page.getByTestId("bot-dashboard-diagnostics-btn").click();
    await expect(page.getByTestId("bot-dashboard-diagnostics-panel")).toContainText(
      "redacted=true",
    );

    await page.getByTestId("bot-dashboard-delete-btn").click();
    await expect(page.getByTestId("bot-dashboard-deleted")).toBeVisible();
    await page.getByTestId("bot-dashboard-restore-btn").click();
    await expect(page.getByTestId("bot-dashboard-state")).toHaveText("confirmed");

    await page.getByTestId("bot-dashboard-revoke-btn").click();
    await expect(page.getByTestId("bot-dashboard-revoke-confirm-box")).toBeVisible();
    await page.getByTestId("bot-dashboard-revoke-confirm-btn").click();
    await expect(page.getByTestId("bot-dashboard-revoked")).toBeVisible();

    const revokedResp = await page.request.get(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/dashboard`,
      { headers },
    );
    expect(revokedResp.status()).toBe(410);

    const memoryDisclosure = page.getByTestId("inspector-disclosure-memory");
    await expect(memoryDisclosure).toBeVisible();
    await memoryDisclosure.locator("summary").click();
    await page.getByTestId("bot-memory-include-inactive").check();

    await expect(page.getByTestId(`bot-memory-item-${proposedNoteId}`)).toBeVisible();
    await expect(page.getByTestId(`bot-memory-quarantined-badge-${proposedNoteId}`)).toBeVisible();
    await expect(page.getByTestId(`bot-memory-edit-btn-${proposedNoteId}`)).toHaveCount(0);
    await page.getByTestId(`bot-memory-approve-btn-${proposedNoteId}`).click();
    await expect(page.getByTestId(`bot-memory-approve-btn-${proposedNoteId}`)).toHaveCount(0);

    await page.getByTestId("bot-memory-title-input").fill("Deploy rule");
    await page.getByTestId("bot-memory-body-input").fill("Always run lint-diff before commit");
    await page.getByTestId("bot-memory-add-btn").click();
    await expect(page.getByTestId("bot-memory-list")).toContainText("Deploy rule");

    await page.getByTestId("bot-memory-pack-btn").click();
    await expect(page.getByTestId("bot-memory-pack-preview")).toContainText("Deploy rule");

    await page.getByTestId("bot-memory-expire-btn").click();
    await expect(page.getByTestId("bot-memory-notice")).toContainText("0");

    const memCheck = await page.request.get(
      `${server.url}/api/bots/${encodeURIComponent(botId)}/memory`,
      { headers },
    );
    expect(memCheck.ok(), await memCheck.text()).toBe(true);
    const memBody = (await memCheck.json()) as {
      notes: Array<{
        noteId: string;
        title: string;
        provenance: string;
        status: string;
        expiresAt: number | null;
      }>;
    };
    const approved = memBody.notes.find((n) => n.noteId === proposedNoteId);
    expect(approved).toBeDefined();
    expect(approved?.status).toBe("active");
    expect(approved?.provenance).toBe("verified");
    expect(approved?.expiresAt).not.toBeNull();
    expect(memBody.notes.some((n) => n.title === "Deploy rule")).toBe(true);
  } finally {
    await server.stop();
  }
});
