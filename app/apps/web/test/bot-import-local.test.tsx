import type { BringItOverSource } from "@codeden/contracts";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotImportPanel } from "@/components/bots/bot-import-panel";

const OPTIONS_PATH = "/api/bots/create-options";
const LOCAL_PREVIEW_PATH = "/api/bots/import/local/preview";
const LINK_PREVIEW_PATH = "/api/bots/templates/link/preview";

const DETECTED_BUTTON = "내 마크다운 봇 안전 미리보기";

const DETECTED: BringItOverSource = {
  sourceId: "local_markdown",
  label: "내 마크다운 봇",
  detected: true,
};

const LOCAL_PREVIEW = {
  ok: true,
  sourceId: "local_markdown",
  intentId: "intent-local",
  bundleSha256: "a".repeat(64),
  previewSha256: "b".repeat(64),
  suggestedName: "로컬에서 온 봇",
  files: [],
};

const LINK_PREVIEW = {
  ok: true,
  intentId: "intent-link",
  packId: "link-bot",
  packVersion: 1,
  bundleSha256: "c".repeat(64),
  previewSha256: "d".repeat(64),
  policyEpoch: 1,
  titleKo: "링크에서 온 봇",
  summaryKo: "링크 봇 요약",
  autonomyLevel: 0,
  routinesPaused: true,
  scriptsInert: true,
  warnings: [],
};

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function createOptions(importCandidates: readonly unknown[]) {
  return {
    asOf: 1,
    hosts: [],
    agents: [{ harness: "sample", label: "예시", tier: "scoped", installed: true }],
    importCandidates,
  };
}

function deferredResponse() {
  let settle: (response: Response) => void = () => {};
  const promise = new Promise<Response>((resolve) => {
    settle = resolve;
  });
  return { promise, resolve: (response: Response) => settle(response) };
}

function stubFetch(routes: Readonly<Record<string, () => Promise<Response>>>) {
  const requested: string[] = [];
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = String(input);
    const path = Object.keys(routes).find((candidate) => url.includes(candidate));
    const reply = path ? routes[path] : undefined;
    if (!path || !reply) return jsonResponse({}, 404);
    requested.push(path);
    return reply();
  });
  return (path: string) => requested.filter((entry) => entry === path).length;
}

function openTab(tab: "link" | "bundle" | "local") {
  fireEvent.click(screen.getByTestId(`import-source-${tab}-tab`));
}

function submitLink() {
  fireEvent.change(screen.getByLabelText("링크 URL"), {
    target: { value: "https://example.com/BOT.md" },
  });
  fireEvent.click(screen.getByRole("button", { name: "안전 미리보기" }));
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("BotImportPanel tab isolation (#2493)", () => {
  it("drops a local install intent when leaving and returning to the tab", async () => {
    stubFetch({ [LOCAL_PREVIEW_PATH]: async () => jsonResponse(LOCAL_PREVIEW) });
    render(<BotImportPanel open initialCandidates={[DETECTED]} onClose={() => {}} />);

    openTab("local");
    fireEvent.click(screen.getByRole("button", { name: DETECTED_BUTTON }));
    await screen.findByTestId("import-approve-btn");
    expect(screen.getByTestId("import-authority-summary").textContent).toContain("로컬에서 온 봇");

    openTab("link");
    expect(screen.queryByTestId("import-approve-btn")).toBeNull();
    openTab("local");
    expect(screen.queryByTestId("import-approve-btn")).toBeNull();
    expect(screen.getByRole("button", { name: DETECTED_BUTTON })).toBeTruthy();
  });

  it("ignores a link preview that finishes after switching to the local tab", async () => {
    const linkPreview = deferredResponse();
    const options = deferredResponse();
    const requestCount = stubFetch({
      [LINK_PREVIEW_PATH]: () => linkPreview.promise,
      [OPTIONS_PATH]: () => options.promise,
    });
    render(<BotImportPanel open onClose={() => {}} />);

    submitLink();
    await waitFor(() => expect(requestCount(LINK_PREVIEW_PATH)).toBe(1));
    openTab("local");
    await waitFor(() => expect(requestCount(OPTIONS_PATH)).toBe(1));

    linkPreview.resolve(jsonResponse(LINK_PREVIEW));
    options.resolve(jsonResponse(createOptions([DETECTED])));

    const candidate = await screen.findByRole("button", { name: DETECTED_BUTTON });
    expect((candidate as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByTestId("import-approve-btn")).toBeNull();
    expect(screen.queryByText(/링크에서 온 봇/)).toBeNull();
  });
});
