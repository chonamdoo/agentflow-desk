import type { SetupStatus } from "@codeden/contracts";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AgyLogo,
  providerLogo,
  providerMark,
  providerTone,
} from "@/components/common/provider-logos";
import { SetupChecklist } from "@/components/setup/checklist";
import { PROVIDER_NAMES } from "@/components/usage/format";
import { colorSlots } from "@/components/usage/palette";
import { createMockClient } from "@/lib/api/mock";
import { parseSetupStatus } from "@/lib/setup-compat";
import { renderWithClient } from "./utils";

function makeSetupStatus(
  overrides?: Partial<Record<string, "ok" | "warning" | "missing">>,
): SetupStatus {
  const stateOf = (id: string, fallback: "ok" | "warning" | "missing") =>
    overrides?.[id] ?? fallback;
  const check = (
    id: SetupStatus["checks"][number]["id"],
    label: string,
    state: "ok" | "warning" | "missing",
    fix?: NonNullable<SetupStatus["checks"][number]["fix"]>,
  ): SetupStatus["checks"][number] => ({
    id,
    label,
    installed: state !== "missing",
    version: state === "missing" ? null : "1.0.0",
    executablePath: state === "missing" ? null : `/usr/local/bin/${id}`,
    loggedIn: state === "ok",
    authMethod: state === "ok" ? "cli" : null,
    account: null,
    loginExpiresAt: null,
    state,
    message:
      state === "ok"
        ? "Signed in"
        : state === "warning"
          ? "Installed but not signed in"
          : "Not installed",
    fix: fix && state !== "ok" ? fix : null,
    durationMs: 12,
  });

  return {
    ready: true,
    setupCompleted: false,
    checkedAt: "2026-11-25T00:00:00.000Z",
    warnings: [],
    checks: [
      check("claude", "Claude Code", stateOf("claude", "ok")),
      check("codex", "Codex", stateOf("codex", "warning"), {
        kind: "login",
        command: "codex login",
      }),
      check("agy", "Antigravity (agy)", stateOf("agy", "ok")),
      check("opencode", "OpenCode", stateOf("opencode", "missing"), {
        kind: "install",
        command: "npm i -g opencode-ai",
      }),
      check("cursor", "Cursor", stateOf("cursor", "missing"), {
        kind: "install",
        command: "curl cursor.sh",
      }),
      check("gh", "GitHub CLI", stateOf("gh", "ok")),
      check("git", "git identity", stateOf("git", "ok")),
      check("browser", "Browser for agents", stateOf("browser", "ok")),
    ],
  };
}

afterEach(() => vi.restoreAllMocks());

describe("AgyLogo and provider logo registry", () => {
  it("registers monochrome AgyLogo, mark path, and tone for agy", () => {
    expect(providerLogo("agy")).toBe(AgyLogo);
    const marks = providerMark("agy");
    expect(marks).toHaveLength(1);
    expect(marks?.[0]?.fill).toBeNull();
    expect(marks?.[0]?.d.length).toBeGreaterThan(10);
    expect(providerTone("agy")).toEqual({ l: 0.74, c: 0.12, h: 215 });

    const { container } = render(<AgyLogo className="size-5" />);
    const svg = container.querySelector('svg[data-provider-logo="agy"]');
    expect(svg).not.toBeNull();
    expect(svg?.getAttribute("viewBox")).toBe("0 0 24 24");
    expect(PROVIDER_NAMES.agy).toBe("Antigravity (agy)");
    expect(colorSlots(["agy"]).get("agy")).toBe(5);
  });
});

describe("SetupChecklist primary vs optional providers", () => {
  it("renders claude, codex, and agy in main setup-checklist and keeps non-ok opencode/cursor collapsed in setup-optional-providers", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(makeSetupStatus());

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    await within(mainList).findByText("Antigravity (agy)");

    expect(mainList.querySelector('[data-check="claude"]')).not.toBeNull();
    expect(mainList.querySelector('[data-check="codex"]')).not.toBeNull();
    expect(mainList.querySelector('[data-check="agy"]')).not.toBeNull();
    expect(mainList.querySelector('[data-check="gh"]')).not.toBeNull();
    expect(mainList.querySelector('[data-check="git"]')).not.toBeNull();
    expect(mainList.querySelector('[data-check="browser"]')).not.toBeNull();

    expect(mainList.querySelector('[data-check="opencode"]')).toBeNull();
    expect(mainList.querySelector('[data-check="cursor"]')).toBeNull();

    const optionalDetails = screen.getByTestId("setup-optional-providers") as HTMLDetailsElement;
    expect(optionalDetails.open).toBe(false);
    expect(optionalDetails.textContent).toContain("Optional providers (OpenCode, Cursor)");
    expect(screen.getByTestId("setup-optional-providers-count").textContent).toBe("2");
    expect(optionalDetails.querySelector('[data-check="opencode"]')).not.toBeNull();
    expect(optionalDetails.querySelector('[data-check="cursor"]')).not.toBeNull();

    const installBtn = within(
      optionalDetails.querySelector('[data-check="opencode"]') as HTMLElement,
    ).getByRole("button", { name: "Install" });
    fireEvent.click(installBtn);
    expect(await screen.findByText(/Install · OpenCode/)).toBeTruthy();
  });

  it("promotes optional providers to setup-checklist when state is ok", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(makeSetupStatus({ cursor: "ok" }));

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    await within(mainList).findByText("Cursor");

    expect(mainList.querySelector('[data-check="cursor"]')).not.toBeNull();
    expect(mainList.querySelector('[data-check="opencode"]')).toBeNull();

    const optionalDetails = screen.getByTestId("setup-optional-providers") as HTMLDetailsElement;
    expect(optionalDetails.open).toBe(false);
    expect(screen.getByTestId("setup-optional-providers-count").textContent).toBe("1");
    expect(optionalDetails.querySelector('[data-check="cursor"]')).toBeNull();
    expect(optionalDetails.querySelector('[data-check="opencode"]')).not.toBeNull();
  });

  it("omits setup-optional-providers when all optional providers are ok", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(
      makeSetupStatus({ opencode: "ok", cursor: "ok" }),
    );

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    await within(mainList).findByText("OpenCode");
    expect(mainList.querySelector('[data-check="opencode"]')).not.toBeNull();
    expect(mainList.querySelector('[data-check="cursor"]')).not.toBeNull();
    expect(screen.queryByTestId("setup-optional-providers")).toBeNull();
  });

  it("renders wlist/wrow/mk status attributes, terminal hint banner, and no-provider failure notice", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(makeSetupStatus());

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    await within(mainList).findByText("Codex");
    expect(mainList.classList.contains("wlist")).toBe(true);
    expect(mainList.querySelector('[data-check="claude"] .mk')?.getAttribute("data-r")).toBe("ok");
    expect(mainList.querySelector('[data-check="codex"] .mk')?.getAttribute("data-r")).toBe("warn");
    const hint = await screen.findByTestId("setup-terminal-hint");
    expect(hint.textContent).toContain("codex login");
  });

  it("shows no-provider guidance card when setup status is not ready", async () => {
    const client = createMockClient();
    const unready: SetupStatus = {
      ...makeSetupStatus({ claude: "missing", codex: "missing", agy: "missing" }),
      ready: false,
    };
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(unready);

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    await within(mainList).findByText("Claude Code");
    expect(mainList.querySelector('[data-check="claude"] .mk')?.getAttribute("data-r")).toBe("no");
    const notice = await screen.findByTestId("setup-no-providers-notice");
    expect(notice.textContent).toMatch(/Skip setup/i);
  });
});

describe("SetupChecklist broken installs (§31)", () => {
  it("shows a broken install apart from not installed, with paths, codes, and reinstall guidance", async () => {
    const status = makeSetupStatus({ claude: "missing" });
    const claude = status.checks.find((c) => c.id === "claude");
    if (!claude) throw new Error("claude check missing");
    Object.assign(claude, {
      state: "error",
      installed: false,
      message:
        "Claude Code가 설치되어 있지만 깨졌습니다: `/fake/bin/claude` 없는 파일을 가리킵니다. 다시 설치하거나 남은 shim을 지우세요",
      broken: [
        {
          path: "/fake/bin/claude",
          code: "dangling_link",
          reason: "없는 파일을 가리킵니다",
          target: "/fake/lib/cli.js",
        },
        { path: "/other/claude", code: "future_code", reason: "알 수 없음" },
      ],
      fix: { kind: "install", command: "npm install -g @anthropic-ai/claude-code" },
    });
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(
      parseSetupStatus(status),
    );

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    const row = (await within(mainList).findByText("Claude Code")).closest(
      '[data-check="claude"]',
    ) as HTMLElement;
    expect(within(row).getByTestId("setup-broken-badge").textContent).toContain(
      "Installed but broken",
    );
    expect(row.textContent).toContain("`/fake/bin/claude` 없는 파일을 가리킵니다");
    expect(row.textContent).not.toMatch(/sign in|login state/i);
    expect(within(row).getByRole("button", { name: "Install" })).toBeTruthy();
    expect(within(row).queryByRole("button", { name: "Sign in" })).toBeNull();
    const details = within(row).getByTestId("check-details");
    expect(within(details).getByTestId("check-broken-guide").textContent).toContain(
      "delete the leftover shims",
    );
    const items = within(details).getByTestId("check-broken-list").querySelectorAll("li");
    expect([...items].map((li) => li.getAttribute("data-code"))).toEqual([
      "dangling_link",
      "unknown",
    ]);
    expect(items[0]?.textContent).toContain("Dangling link");
    expect(items[0]?.textContent).toContain("/fake/bin/claude");
    expect(items[0]?.textContent).toContain("/fake/lib/cli.js");
    expect(items[1]?.textContent).toContain("Broken copy");

    const missing = mainList.querySelector('[data-check="codex"]') as HTMLElement;
    expect(within(missing).queryByTestId("setup-broken-badge")).toBeNull();
  });

  it("notes shadowed broken copies on a working install without flagging it", async () => {
    const status = makeSetupStatus();
    const claude = status.checks.find((c) => c.id === "claude");
    if (!claude) throw new Error("claude check missing");
    claude.broken = [
      { path: "/early/bin/claude", code: "not_executable", reason: "실행 권한이 없습니다" },
    ];
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(status);

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    const row = (await within(mainList).findByText("Claude Code")).closest(
      '[data-check="claude"]',
    ) as HTMLElement;
    expect(row.querySelector(".mk")?.getAttribute("data-r")).toBe("ok");
    expect(within(row).queryByTestId("setup-broken-badge")).toBeNull();
    expect(within(row).getByTestId("setup-broken-shadowed").textContent).toContain(
      "Broken copies skipped earlier on PATH: 1",
    );
    const details = within(row).getByTestId("check-details");
    expect(within(details).getByTestId("check-broken-guide").textContent).toContain(
      "A working copy is in use",
    );
    expect(details.textContent).toContain("/early/bin/claude");
    expect(details.textContent).toContain("Not executable");
  });
});
