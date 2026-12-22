import type { BringItOverSource } from "@codeden/contracts";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotImportPanel } from "@/components/bots/bot-import-panel";

const OPTIONS_PATH = "/api/bots/create-options";
const LOCAL_PREVIEW_PATH = "/api/bots/import/local/preview";
const LINK_PREVIEW_PATH = "/api/bots/templates/link/preview";
const APPROVALS_PATH = "/api/bots/packs/install-approvals";

const LOAD_ERROR = "로컬 봇 후보를 확인하지 못했습니다. 로컬 환경 탭을 다시 눌러 주세요.";
const LOADING_HINT = "로컬 봇을 확인하는 중입니다...";
const EMPTY_HINT = "감지된 로컬 봇 디렉터리가 없습니다.";
const DETECTED_BUTTON = "내 마크다운 봇 안전 미리보기";

const DETECTED: BringItOverSource = {
  sourceId: "local_markdown",
  label: "내 마크다운 봇",
  detected: true,
};
const NOT_DETECTED: BringItOverSource = {
  sourceId: "custom_dir",
  label: "사용자 지정 폴더",
  detected: false,
};

const SERVER_MISMATCH = { kinds: ["custom"], autonomyLevels: [0, 1, 2, 3] };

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

function localSection() {
  return within(screen.getByTestId("local-import-sources"));
}

function submitLink() {
  fireEvent.change(screen.getByLabelText("링크 URL"), {
    target: { value: "https://example.com/BOT.md" },
  });
  fireEvent.click(screen.getByRole("button", { name: "안전 미리보기" }));
}

function submitButtonDisabled() {
  return (screen.getByRole("button", { name: "안전 미리보기" }) as HTMLButtonElement).disabled;
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("BotImportPanel local candidates (#2493)", () => {
  it.each([
    { name: "mismatched server payload", body: SERVER_MISMATCH },
    { name: "null payload", body: null },
    { name: "non-array candidates", body: { ...createOptions([]), importCandidates: {} } },
    {
      name: "unknown candidate source",
      body: createOptions([DETECTED, { ...DETECTED, sourceId: "unknown_source" }]),
    },
  ])("keeps the panel usable and reports a safe error for $name", async ({ body }) => {
    stubFetch({ [OPTIONS_PATH]: async () => jsonResponse(body) });
    render(<BotImportPanel open onClose={() => {}} />);

    openTab("local");

    expect((await localSection().findByRole("alert")).textContent).toBe(LOAD_ERROR);
    expect(screen.queryByText(EMPTY_HINT)).toBeNull();
    expect(screen.queryByText(LOADING_HINT)).toBeNull();
    expect(screen.queryByRole("button", { name: DETECTED_BUTTON })).toBeNull();

    openTab("link");
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.change(screen.getByLabelText("링크 URL"), {
      target: { value: "https://example.com/BOT.md" },
    });
    expect(submitButtonDisabled()).toBe(false);

    openTab("bundle");
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.change(screen.getByLabelText("봇 설정 붙여넣기"), { target: { value: "# 봇" } });
    expect(submitButtonDisabled()).toBe(false);
  });

  it.each([
    {
      name: "network failure",
      reply: async (): Promise<Response> => {
        throw new TypeError("connect ECONNREFUSED /private/detail");
      },
    },
    {
      name: "server failure",
      reply: async () =>
        jsonResponse({ error: { code: "internal", message: "crash at /private/detail" } }, 500),
    },
  ])("hides raw details on $name", async ({ reply }) => {
    stubFetch({ [OPTIONS_PATH]: reply });
    const { container } = render(<BotImportPanel open onClose={() => {}} />);

    openTab("local");

    expect((await localSection().findByRole("alert")).textContent).toBe(LOAD_ERROR);
    expect(container.textContent).not.toContain("/private/detail");
    expect(screen.queryByText(EMPTY_HINT)).toBeNull();
  });

  it("recovers when the local tab is pressed again and shows only detected candidates", async () => {
    const replies = [
      jsonResponse(SERVER_MISMATCH),
      jsonResponse(createOptions([DETECTED, NOT_DETECTED])),
    ];
    const requestCount = stubFetch({
      [OPTIONS_PATH]: async () => replies.shift() ?? jsonResponse({}, 500),
    });
    render(<BotImportPanel open onClose={() => {}} />);

    openTab("local");
    await localSection().findByRole("alert");
    openTab("local");

    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText(LOADING_HINT)).toBeTruthy();
    await screen.findByRole("button", { name: DETECTED_BUTTON });
    expect(localSection().getAllByRole("button")).toHaveLength(1);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText(EMPTY_HINT)).toBeNull();
    expect(requestCount(OPTIONS_PATH)).toBe(2);
  });

  it.each([
    { name: "an empty list", candidates: [] },
    { name: "only undetected candidates", candidates: [NOT_DETECTED] },
  ])("shows the empty hint without an error for $name", async ({ candidates }) => {
    stubFetch({ [OPTIONS_PATH]: async () => jsonResponse(createOptions(candidates)) });
    render(<BotImportPanel open onClose={() => {}} />);

    openTab("local");

    expect(await screen.findByText(EMPTY_HINT)).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(localSection().queryAllByRole("button")).toHaveLength(0);
  });

  it("shows loading and shares one request while tabs are switched", async () => {
    const pending = deferredResponse();
    const requestCount = stubFetch({ [OPTIONS_PATH]: () => pending.promise });
    render(<BotImportPanel open onClose={() => {}} />);

    openTab("local");
    expect(screen.getByText(LOADING_HINT)).toBeTruthy();
    expect(screen.queryByText(EMPTY_HINT)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();

    openTab("local");
    openTab("link");
    openTab("local");
    expect(screen.getByText(LOADING_HINT)).toBeTruthy();

    pending.resolve(jsonResponse(createOptions([DETECTED])));
    await screen.findByRole("button", { name: DETECTED_BUTTON });
    expect(screen.queryByText(LOADING_HINT)).toBeNull();
    expect(requestCount(OPTIONS_PATH)).toBe(1);
  });

  it("uses initial candidates without a request", () => {
    const requestCount = stubFetch({
      [OPTIONS_PATH]: async () => jsonResponse(createOptions([])),
    });
    render(<BotImportPanel open initialCandidates={[DETECTED]} onClose={() => {}} />);

    openTab("local");

    expect(screen.getByRole("button", { name: DETECTED_BUTTON })).toBeTruthy();
    expect(requestCount(OPTIONS_PATH)).toBe(0);
  });

  it.each([
    {
      name: "network failure",
      reply: async (): Promise<Response> => {
        throw new TypeError("connect ECONNREFUSED /private/detail");
      },
    },
    { name: "incomplete preview", reply: async () => jsonResponse({ ok: true }) },
  ])("reports a safe local preview error on $name", async ({ reply }) => {
    stubFetch({ [LOCAL_PREVIEW_PATH]: reply });
    render(<BotImportPanel open initialCandidates={[DETECTED]} onClose={() => {}} />);

    openTab("local");
    fireEvent.click(screen.getByRole("button", { name: DETECTED_BUTTON }));

    expect((await screen.findByRole("alert")).textContent).toBe("로컬 가져오기에 실패했습니다.");
    expect(screen.queryByTestId("import-approve-btn")).toBeNull();
  });
});

describe("BotImportPanel tab isolation (#2493)", () => {
  it("clears a link error when switching to the local tab", async () => {
    stubFetch({
      [LINK_PREVIEW_PATH]: async () =>
        jsonResponse({ ok: false, code: "invalid_pack", messageKo: "링크를 거절했습니다." }, 400),
    });
    render(<BotImportPanel open initialCandidates={[DETECTED]} onClose={() => {}} />);

    submitLink();
    expect((await screen.findByRole("alert")).textContent).toBe("링크를 거절했습니다.");

    openTab("local");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: DETECTED_BUTTON })).toBeTruthy();
  });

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

  it("keeps the current tab while an approved install is being committed", async () => {
    const approval = deferredResponse();
    stubFetch({
      [LOCAL_PREVIEW_PATH]: async () => jsonResponse(LOCAL_PREVIEW),
      [APPROVALS_PATH]: () => approval.promise,
    });
    render(<BotImportPanel open initialCandidates={[DETECTED]} onClose={() => {}} />);

    openTab("local");
    fireEvent.click(screen.getByRole("button", { name: DETECTED_BUTTON }));
    fireEvent.click(await screen.findByTestId("import-approve-btn"));
    expect(screen.getByTestId("import-approve-btn").textContent).toBe("추가 중...");

    openTab("link");
    expect(screen.getByTestId("import-source-local-tab").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("import-authority-summary").textContent).toContain("로컬에서 온 봇");
  });
});
