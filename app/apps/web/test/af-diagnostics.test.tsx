import type { Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import {
  recordUiBoardSnapshotSeen,
  recordUiCancelAfResponse,
  recordUiCancelClick,
  recordUiCardRendered,
  resetUiDiagnostics,
} from "@/lib/af-diagnostics";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  resetUiDiagnostics();
  vi.restoreAllMocks();
});

describe("Desk #77 UI monotonic diagnostic observer", () => {
  it("measures button -> af response -> snapshot -> UI render deltas with single-clock performance.now()", () => {
    let mono = 100;
    const target = { projectId: "proj-ui", runId: "run-ui-1", origin: "card:c-1" };

    recordUiCancelClick(target, () => mono);
    mono += 25;
    recordUiCancelAfResponse(target, () => mono);
    mono += 60;
    recordUiBoardSnapshotSeen(target, "CANCELLED", () => mono);
    mono += 12;
    const payload = recordUiCardRendered(target, "CANCELLED", () => mono);

    expect(payload).toEqual({
      projectId: "proj-ui",
      runId: "run-ui-1",
      requestId: null,
      origin: "card:c-1",
      uiCardState: "CANCELLED",
      buttonToAfResponseMs: 25,
      afResponseToBoardSnapshotMs: 60,
      boardSnapshotToUiRenderMs: 12,
    });
  });

  it("reports UI render transition telemetry when cancelling an active card via AfCardList", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    let currentState = "WORKING";

    vi.spyOn(client, "getSnapshot").mockImplementation(
      async (): Promise<Snapshot> => ({
        ...baseSnapshot,
        af: {
          state_root: "/tmp/state",
          host_state_root: "/tmp/state",
          state_root_mismatch: false,
          state_root_warning: null,
          hold: null,
          projects: [
            {
              id: "proj-ui",
              path: "/repos/proj-ui",
              cards: [
                {
                  key: "card:c-1",
                  origin: "card:c-1",
                  title: "Active work",
                  provider: "fake",
                  host: "h1",
                  request_id: "11111111-1111-4111-8111-111111111111",
                  run: null,
                  card_state: currentState,
                },
              ],
              runs: [],
            },
          ],
          cards: [],
          runs: [],
        },
      }),
    );

    vi.spyOn(client, "afOp").mockImplementation(async () => {
      currentState = "CANCELLED";
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });
    const renderSpy = vi.spyOn(client, "reportAfRender").mockResolvedValue();

    renderWithClient(<AfCardList projectId="proj-ui" />, client);

    const abortBtn = await screen.findByTestId("af-action-abort");
    expect(renderSpy).not.toHaveBeenCalled();

    fireEvent.click(abortBtn);

    await waitFor(() => {
      expect(renderSpy).toHaveBeenCalledTimes(1);
    });
    expect(renderSpy.mock.calls[0]?.[0]).toMatchObject({
      projectId: "proj-ui",
      origin: "card:c-1",
      uiCardState: "CANCELLED",
    });
    expect(renderSpy.mock.calls[0]?.[0]?.boardSnapshotToUiRenderMs).toBeGreaterThanOrEqual(0);
  });

  it("matches abort { project, card } click with real snapshot run/request_id/origin on non-null cards", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    let currentState = "WORKING";

    vi.spyOn(client, "getSnapshot").mockImplementation(
      async (): Promise<Snapshot> => ({
        ...baseSnapshot,
        af: {
          state_root: "/tmp/state",
          host_state_root: "/tmp/state",
          state_root_mismatch: false,
          state_root_warning: null,
          hold: null,
          projects: [
            {
              id: "proj-ui-real",
              path: "/repos/proj-ui-real",
              cards: [
                {
                  key: "card:real-1",
                  origin: "card:real-1",
                  title: "Real active work",
                  provider: "fake",
                  host: "h1",
                  request_id: "req-real-1",
                  run: "run-real-1",
                  card_state: currentState,
                },
              ],
              runs: [],
            },
          ],
          cards: [],
          runs: [],
        },
      }),
    );

    vi.spyOn(client, "afOp").mockImplementation(async () => {
      currentState = "ABORTING";
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });
    const renderSpy = vi.spyOn(client, "reportAfRender").mockResolvedValue();

    renderWithClient(<AfCardList projectId="proj-ui-real" />, client);

    const abortBtn = await screen.findByTestId("af-action-abort");
    fireEvent.click(abortBtn);

    await waitFor(() => {
      expect(renderSpy).toHaveBeenCalledTimes(1);
    });
    const payload = renderSpy.mock.calls[0]?.[0];
    expect(payload).toMatchObject({
      projectId: "proj-ui-real",
      runId: "run-real-1",
      requestId: "req-real-1",
      origin: "card:real-1",
      uiCardState: "ABORTING",
    });
    expect(payload?.buttonToAfResponseMs).not.toBeNull();
    expect(payload?.afResponseToBoardSnapshotMs).not.toBeNull();
    expect(payload?.boardSnapshotToUiRenderMs).toBeGreaterThanOrEqual(0);
  });

  it("tracks initial-mount ABORTING transition to CANCELLED without spamming unrelated initial mount", async () => {
    const target = {
      projectId: "proj-init",
      runId: "run-init-1",
      requestId: "req-init-1",
      origin: "card:init-1",
    };
    let mono = 500;
    recordUiBoardSnapshotSeen(target, "ABORTING", () => mono);
    expect(
      recordUiCardRendered(target, "ABORTING", () => mono + 5, { autoPostOnly: true }),
    ).toBeNull();
    expect(recordUiCardRendered(target, "ABORTING", () => mono + 5)).toMatchObject({
      uiCardState: "ABORTING",
      boardSnapshotToUiRenderMs: 5,
    });

    mono += 200;
    recordUiBoardSnapshotSeen(target, "CANCELLED", () => mono);
    mono += 8;
    expect(
      recordUiCardRendered(target, "CANCELLED", () => mono, { autoPostOnly: true }),
    ).toMatchObject({
      projectId: "proj-init",
      runId: "run-init-1",
      uiCardState: "CANCELLED",
      boardSnapshotToUiRenderMs: 8,
    });
  });
});
