import { rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  type DesktopPathBHandle,
  parseStartRunId,
  resetDeterministicWorkspace,
  runCliAf,
  startDesktopPathB,
  waitForRunInState,
} from "./conformance/harness";

const baseS6Root = join(tmpdir(), `afdesk-m3-s6-${process.pid}`);

interface AfOpBody {
  code?: number;
  stderr?: string;
}

interface AfStateHoldBody {
  hold: { gen: number; mode: string; scope: string; drained?: boolean } | null;
  projects: Array<{ id: string; path: string }>;
  cards: Array<{ key: string; card_state: string }>;
}

describe("M3 C22 conformance S6 (global hold terminal <-> desktop parity)", () => {
  const handles: DesktopPathBHandle[] = [];

  afterEach(async () => {
    while (handles.length > 0) {
      await handles.pop()?.close();
    }
    rmSync(baseS6Root, { recursive: true, force: true });
  });

  it("S6: terminal global hold surfaces in app and blocks app start; app global hold blocks terminal af start across projects and clears cleanly", async () => {
    const ws = resetDeterministicWorkspace(baseS6Root);
    const dataDir = join(ws.home, "data");
    const h = await startDesktopPathB(ws, { dataDir });
    handles.push(h);

    expect(runCliAf(ws, ["project", "add", ws.repo], { cwd: ws.home }).code).toBe(0);
    expect(runCliAf(ws, ["project", "add", ws.repo2], { cwd: ws.home }).code).toBe(0);
    await h.server.projector?.refresh();

    const initialState = (await h.api("GET", "/af/state")).body as AfStateHoldBody;
    expect(initialState.hold).toBeNull();
    expect(initialState.projects).toHaveLength(2);
    const project1 = initialState.projects.find((p) => p.path === ws.repo)?.id ?? "";
    expect(project1).toBeTruthy();

    const cliPause = runCliAf(ws, ["hold", "--global", "--pause"], { cwd: ws.home });
    expect(cliPause.code, cliPause.stderr).toBe(0);
    await h.server.projector?.refresh();

    const heldState = (await h.api("GET", "/af/state")).body as AfStateHoldBody;
    expect(heldState.hold).toMatchObject({
      mode: "pause",
      scope: "global",
      drained: true,
    });

    const blockedAppStart = await h.api("POST", "/af/start", {
      project: project1,
      card: "c-s6-blocked-app",
      title: "Blocked by terminal global hold",
      provider: "claude",
      composition: "core-stage1",
      spec: ws.specFile,
      profile: "fixture",
      task: "Must be blocked by terminal global hold",
    });
    const blockedBody = blockedAppStart.body as AfOpBody;
    expect(blockedAppStart.status).toBe(502);
    expect(blockedBody.code).toBe(2);
    expect(String(blockedBody.stderr ?? "")).toContain("on_hold");

    const appClear1 = await h.api("POST", "/af/hold-global", { mode: "clear" });
    expect(appClear1.status).toBe(200);
    expect((appClear1.body as AfOpBody).code).toBe(0);
    await h.server.projector?.refresh();
    expect(((await h.api("GET", "/af/state")).body as AfStateHoldBody).hold).toBeNull();

    const allowedAppStart = await h.api("POST", "/af/start", {
      project: project1,
      card: "c-s6-live-1",
      title: "Live run under S6",
      provider: "claude",
      composition: "core-stage1",
      spec: ws.specFile,
      profile: "fixture",
      task: "Run before app global hold",
    });
    expect(allowedAppStart.status).toBe(200);
    expect((allowedAppStart.body as AfOpBody).code).toBe(0);
    await waitForRunInState(h, "card:c-s6-live-1", { dataDir, expectedWriteCount: 2 });

    const appPause = await h.api("POST", "/af/hold-global", { mode: "pause" });
    expect(appPause.status).toBe(200);
    expect((appPause.body as AfOpBody).code).toBe(0);
    await h.server.projector?.refresh();
    expect(((await h.api("GET", "/af/state")).body as AfStateHoldBody).hold).toMatchObject({
      mode: "pause",
      scope: "global",
      drained: true,
    });

    const blockedCliStart = runCliAf(
      ws,
      [
        "start",
        "--origin",
        "card:c-s6-blocked-cli",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "--spec",
        ws.specFile,
        "--profile",
        "fixture",
      ],
      { cwd: ws.repo2 },
    );
    expect(blockedCliStart.code).toBe(2);
    expect(`${blockedCliStart.stderr}\n${blockedCliStart.stdout}`).toContain("on_hold");

    const appCancel = await h.api("POST", "/af/hold-global", { mode: "cancel" });
    expect(appCancel.status).toBe(200);
    expect((appCancel.body as AfOpBody).code).toBe(0);
    await h.server.projector?.refresh();

    const afterCancelState = (await h.api("GET", "/af/state")).body as AfStateHoldBody;
    expect(afterCancelState.hold).toMatchObject({
      mode: "cancel",
      scope: "global",
      drained: true,
    });
    expect(afterCancelState.cards.find((c) => c.key === "card:c-s6-live-1")?.card_state).toBe(
      "CANCELLED",
    );

    const appClear2 = await h.api("POST", "/af/hold-global", { mode: "clear" });
    expect(appClear2.status).toBe(200);
    expect((appClear2.body as AfOpBody).code).toBe(0);
    await h.server.projector?.refresh();
    expect(((await h.api("GET", "/af/state")).body as AfStateHoldBody).hold).toBeNull();

    const restoredCliStart = runCliAf(
      ws,
      [
        "start",
        "--provider",
        "claude",
        "--composition",
        "core-stage1",
        "--spec",
        ws.specFile,
        "--profile",
        "fixture",
      ],
      { cwd: ws.repo2 },
    );
    expect(restoredCliStart.code, restoredCliStart.stderr).toBe(0);
    const restoredRunId = parseStartRunId(restoredCliStart.stdout);
    const abortRestored = runCliAf(ws, ["abort", "--run", restoredRunId], { cwd: ws.repo2 });
    expect(abortRestored.code, abortRestored.stderr).toBe(0);
  }, 90_000);
});
