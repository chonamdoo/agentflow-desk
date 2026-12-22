import {
  CAPABILITIES_SCHEMA,
  type InboxItem,
  isWorkTaskSession,
  type Session,
  WORK_TASKS_ACTIVE_CODE,
  WORK_TASKS_CAPABILITY,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { useStartFresh } from "@/components/orchestration/start-fresh";
import { GeneralFeatureControls } from "@/components/settings/feature-controls";
import { WorkPreview } from "@/components/work/work-preview";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { type MessageParams, translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const t = (key: Parameters<typeof translate>[1], params?: MessageParams) =>
  translate("en", key, params);

async function splitClient() {
  const client = createMockClient();
  const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm" && s.projectId);
  if (!pm?.projectId) throw new Error("expected a PM conversation");
  await client.orchestration.send(
    "pm",
    pm.projectId,
    { text: `${t("work.splitRequest")}\n\nposter` },
    "queue",
  );
  const [batch] = (await client.orchestration.listBatches(pm.projectId)).batches;
  if (!batch) throw new Error("expected a plan");
  await client.orchestration.decideBatch(pm.projectId, batch.batchId, batch.planSha, "approve");
  return { client, pm };
}

function StartFreshProbe({ session }: { session: Session }) {
  const fresh = useStartFresh(session, false);
  return (
    <>
      <button type="button" onClick={fresh.open}>
        open
      </button>
      {fresh.dialog}
    </>
  );
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

describe("work tasks outside the panel", () => {
  it("answers a task's request from the review screen", async () => {
    const { client, pm } = await splitClient();
    const snapshot = await client.getSnapshot();
    const task = (await client.workTasks?.board(pm.id))?.tasks.find(
      (entry) => entry.ref === "copy",
    );
    const session = snapshot.sessions.find((entry) => entry.id === task?.sessionId);
    if (!session || !isWorkTaskSession(session)) throw new Error("expected a task session");
    const respond = vi.spyOn(client, "respond");
    const item = {
      ...snapshot.inbox[0],
      id: "inbox-work",
      kind: "question",
      title: "문구 확인",
      body: null,
      sessionId: session.id,
      projectId: session.projectId,
      itemId: null,
      pr: null,
      status: "open",
    } as unknown as InboxItem;
    renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: t("work.approve") }));
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith(session.id, task?.request?.id, {
        kind: "approval",
        decision: "allow_once",
      }),
    );
  });

  it.each([
    ["work.archiveKeep", "keep"],
    ["work.archiveStop", "stop"],
  ] as const)(
    "asks what to do with open tasks before a new conversation: %s",
    async (key, sent) => {
      const client = createMockClient();
      const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm") as Session;
      const startFresh = vi
        .spyOn(client.orchestration, "startFresh")
        .mockRejectedValueOnce(new ApiRequestError(409, WORK_TASKS_ACTIVE_CODE, "open tasks"))
        .mockResolvedValue({ session: { ...pm, id: "s-pm-next" }, archivedSessionId: pm.id });
      const idle = { ...pm, status: "idle" as const };
      renderWithClient(<StartFreshProbe session={idle} />, client, { withRouter: true });
      fireEvent.click(await screen.findByRole("button", { name: "open" }));
      fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
      fireEvent.click(await screen.findByRole("button", { name: t(key) }));
      await waitFor(() => expect(startFresh).toHaveBeenCalledTimes(2));
      expect(startFresh.mock.calls.map((call) => call[3])).toEqual([undefined, sent]);
    },
  );

  it("shows a task's page or picture without letting it run or load anything", () => {
    renderWithClient(
      <WorkPreview title="A" format="html" content="<script>top.location='//x'</script>" />,
    );
    const frame = screen.getByTitle(t("work.preview", { title: "A" }));
    expect(frame.getAttribute("sandbox")).toBe("");
    expect(frame.getAttribute("srcdoc")).toContain("default-src 'none'");
  });

  it("offers the setting only when the server knows the feature", async () => {
    const withCapability = (known: boolean): CodeDenClient => {
      const base = createMockClient();
      return {
        ...base,
        getSnapshot: async () => {
          const snapshot = await base.getSnapshot();
          const { [WORK_TASKS_CAPABILITY]: _known, ...items } = snapshot.capabilities?.items ?? {};
          const work = { [WORK_TASKS_CAPABILITY]: { state: "unavailable", reason: "disabled" } };
          return {
            ...snapshot,
            capabilities: {
              schema: CAPABILITIES_SCHEMA,
              items: known ? { ...items, ...work } : items,
            },
          } as typeof snapshot;
        },
      };
    };
    const old = renderWithClient(<GeneralFeatureControls />, withCapability(false));
    await screen.findByTestId("feature-toggle-sessions.approvedRecall");
    expect(screen.queryByTestId("feature-toggle-sessions.pmWorkTasks")).toBeNull();
    old.unmount();

    const client = withCapability(true);
    const update = vi.fn(client.updateSettings);
    client.updateSettings = update;
    renderWithClient(<GeneralFeatureControls />, client);
    const toggle = await screen.findByTestId("feature-toggle-sessions.pmWorkTasks");
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    await waitFor(() => expect(toggle.hasAttribute("disabled")).toBe(false));
    fireEvent.click(toggle);
    await waitFor(() => expect(update).toHaveBeenCalledWith({ sessions: { pmWorkTasks: true } }));
  });
});
