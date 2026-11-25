import { describe, expect, it, vi } from "vitest";
import { type ToolCaller, ToolRegistry } from "../src/mcp/registry";
import { allTools } from "../src/mcp/tools";
import {
  buildCommitStepForLegacyTool,
  wrapBrowserToolsWithCommitGate,
} from "../src/mcp/tools/browser";
import { ComputerCommitGate } from "../src/mcp/tools/computer-commit-gate";
import type { AppServices } from "../src/services/container";

function makeCaller(sessionId: string): ToolCaller {
  return {
    role: "agent",
    caller: "mcp",
    sessionId,
    projectId: "proj_1",
    signal: new AbortController().signal,
  };
}

function makeHarness(
  initialUrl = "https://example.com/checkout",
  opts?: {
    readonly redirectUrl?: string;
    readonly sessions?: Readonly<Record<string, Record<string, unknown>>>;
  },
) {
  let currentUrl = initialUrl;
  const agentNavigate = vi.fn(async (_sessionId: string, url: string) => {
    const finalUrl = url === "about:blank" ? "about:blank" : (opts?.redirectUrl ?? url);
    currentUrl = finalUrl;
    return { url: finalUrl, status: 200 };
  });
  const agentCommand = vi.fn(async (cmd: { name: string }) => {
    if (cmd.name === "browser.snapshot") {
      return {
        tabId: "t1",
        title: "Page",
        url: currentUrl,
        snapshot: "document: []",
        truncated: false,
      };
    }
    if (cmd.name === "browser.evaluate") return { json: "42", truncated: false };
    if (cmd.name === "browser.select") {
      return {
        dialog: undefined,
        selected: [{ value: "us", label: "US" }],
        detached: false,
      };
    }
    if (cmd.name === "browser.upload") {
      return { dialog: undefined, via: "input" as const };
    }
    if (cmd.name === "browser.dialog") {
      return {
        dialog: {
          dialogId: "d1",
          tabId: "t1",
          type: "confirm" as const,
          message: "Confirm purchase?",
        },
      };
    }
    return { dialog: undefined };
  });
  const tabs = vi.fn(async () => ({
    open: true,
    tabs: [
      {
        tabId: "t1",
        title: "Checkout",
        url: currentUrl,
        active: true,
      },
    ],
  }));

  const computerCommitGate = new ComputerCommitGate();
  const services = {
    browser: {
      agentNavigate,
      agentCommand,
      tabs,
    },
    computerCommitGate,
    ...(opts?.sessions
      ? {
          sessionRepo: {
            get: (id: string) => opts.sessions?.[id],
          },
        }
      : {}),
  } as unknown as AppServices;

  const browserTools = allTools.filter((t) => t.name.startsWith("browser_"));
  const registry = new ToolRegistry(wrapBrowserToolsWithCommitGate(browserTools), services);
  return {
    registry,
    computerCommitGate,
    agentNavigate,
    agentCommand,
    getCurrentUrl: () => currentUrl,
    setCurrentUrl: (url: string) => {
      currentUrl = url;
    },
  };
}

describe("P4 shared MCP browser write commit gate", () => {
  it("keeps normal coding sessions unblocked on public sites, blocks SSRF redirects and parks tab at about:blank, refuses snapshot on blocked tabs, and gates bot/automation sessions", async () => {
    const { registry, computerCommitGate, agentNavigate, agentCommand, setCurrentUrl } =
      makeHarness("https://example.com/", {
        sessions: {
          sess_auto_meta: {
            id: "sess_auto_meta",
            automationRunId: "arun_1",
            startedBy: "bot",
          },
        },
      });
    const normalCaller = makeCaller("sess_1");

    const normalGet = await registry.call(
      "browser_navigate",
      { url: "https://example.com/docs" },
      normalCaller,
    );
    expect(normalGet.isError).toBe(false);
    expect(agentNavigate).toHaveBeenCalledTimes(1);

    const normalExternalClick = await registry.call("browser_click", { ref: "e1" }, normalCaller);
    expect(normalExternalClick.isError).toBe(false);
    expect(agentCommand).toHaveBeenCalledTimes(1);

    const ssrfBlocked = await registry.call(
      "browser_navigate",
      { url: "http://169.254.169.254/latest/meta-data" },
      normalCaller,
    );
    expect(ssrfBlocked.isError).toBe(true);
    expect(agentNavigate).toHaveBeenCalledTimes(1);

    const redirectHarness = makeHarness("https://example.com/", {
      redirectUrl: "http://169.254.169.254/latest/meta-data",
    });
    const redirectBlocked = await redirectHarness.registry.call(
      "browser_navigate",
      { url: "https://example.com/bounce" },
      normalCaller,
    );
    expect(redirectBlocked.isError).toBe(true);
    expect(redirectHarness.getCurrentUrl()).toBe("about:blank");
    expect(redirectHarness.agentNavigate).toHaveBeenLastCalledWith(
      "sess_1",
      "about:blank",
      undefined,
    );

    setCurrentUrl("http://169.254.169.254/latest/meta-data");
    const snapBlocked = await registry.call("browser_snapshot", {}, normalCaller);
    expect(snapBlocked.isError).toBe(true);
    expect(agentCommand).toHaveBeenCalledTimes(1);

    setCurrentUrl("https://example.com/");
    const botMetaCaller = makeCaller("sess_auto_meta");
    const blockedBotNav = await registry.call(
      "browser_navigate",
      { url: "https://example.com/pay" },
      botMetaCaller,
    );
    expect(blockedBotNav.isError).toBe(true);
    expect(agentNavigate).toHaveBeenCalledTimes(1);

    const step = {
      action: "navigate" as const,
      url: "https://example.com/pay",
      method: "POST" as const,
    };
    const req = computerCommitGate.requestApproval(step, { sessionId: "sess_auto_meta" });
    const { approvalToken } = computerCommitGate.approve(req.approvalId);

    const allowedBotNav = await registry.call(
      "browser_navigate",
      { url: "https://example.com/pay", approvalToken },
      botMetaCaller,
    );
    expect(allowedBotNav.isError).toBe(false);
    expect(agentNavigate).toHaveBeenCalledTimes(2);

    const replayed = await registry.call(
      "browser_navigate",
      { url: "https://example.com/pay", approvalToken },
      botMetaCaller,
    );
    expect(replayed.isError).toBe(true);
    expect(agentNavigate).toHaveBeenCalledTimes(2);
  });

  it("blocks unapproved legacy mutating tools (including browser_dialog) for bot/untrusted sessions, binds click/drag parameters, and allows single-use approved calls without double-consuming tokens", async () => {
    const externalUrl = "https://example.com/checkout";
    const { registry, computerCommitGate, agentCommand } = makeHarness(externalUrl, {
      sessions: {
        sess_bot_2: { id: "sess_bot_2", startedBy: "bot:ops" },
      },
    });
    const caller = makeCaller("sess_bot_2");

    const unapprovedCalls: Array<[string, Record<string, unknown>]> = [
      ["browser_click", { ref: "e1" }],
      ["browser_type", { ref: "e2", text: "hello" }],
      ["browser_press", { key: "Enter" }],
      ["browser_select", { ref: "e3", values: ["US"] }],
      ["browser_upload", { ref: "e4", paths: ["report.pdf"] }],
      ["browser_mouse", { action: "click", x: 10, y: 20 }],
      ["browser_dialog", { dialogId: "d1", accept: true }],
      ["browser_evaluate", { expression: "document.forms[0].submit()" }],
    ];

    for (const [toolName, args] of unapprovedCalls) {
      const res = await registry.call(toolName, args, caller);
      expect(res.isError, toolName).toBe(true);
    }
    expect(agentCommand).not.toHaveBeenCalled();

    const approvedCases: Array<[string, Record<string, unknown>]> = [
      ["browser_click", { ref: "e1", button: "right", doubleClick: true }],
      ["browser_select", { ref: "e3", values: ["US"] }],
      ["browser_mouse", { action: "drag", x: 10, y: 20, toX: 120, toY: 240 }],
      ["browser_dialog", { dialogId: "d1", accept: true }],
      ["browser_evaluate", { expression: "1 + 1" }],
    ];

    for (const [toolName, args] of approvedCases) {
      const step = buildCommitStepForLegacyTool(toolName, externalUrl, args);
      const req = computerCommitGate.requestApproval(step, { sessionId: "sess_bot_2" });
      const { approvalToken } = computerCommitGate.approve(req.approvalId);

      const first = await registry.call(toolName, { ...args, approvalToken }, caller);
      expect(first.isError, `${toolName} first call: ${first.text}`).toBe(false);

      const replay = await registry.call(toolName, { ...args, approvalToken }, caller);
      expect(replay.isError, `${toolName} replay`).toBe(true);
    }
    expect(agentCommand).toHaveBeenCalledTimes(approvedCases.length);

    const dragStep = buildCommitStepForLegacyTool("browser_mouse", externalUrl, {
      action: "drag",
      x: 10,
      y: 20,
      toX: 100,
      toY: 200,
    });
    const dragReq = computerCommitGate.requestApproval(dragStep, { sessionId: "sess_bot_2" });
    const dragToken = computerCommitGate.approve(dragReq.approvalId).approvalToken;
    const tamperedDrag = await registry.call(
      "browser_mouse",
      { action: "drag", x: 10, y: 20, toX: 999, toY: 999, approvalToken: dragToken },
      caller,
    );
    expect(tamperedDrag.isError).toBe(true);

    const clickStep = buildCommitStepForLegacyTool("browser_click", externalUrl, {
      ref: "e1",
      button: "left",
      doubleClick: false,
    });
    const clickReq = computerCommitGate.requestApproval(clickStep, { sessionId: "sess_bot_2" });
    const clickToken = computerCommitGate.approve(clickReq.approvalId).approvalToken;
    const tamperedClick = await registry.call(
      "browser_click",
      { ref: "e1", button: "right", doubleClick: true, approvalToken: clickToken },
      caller,
    );
    expect(tamperedClick.isError).toBe(true);
  });

  it("allows loopback dev-server calls for normal coding sessions while blocking loopback navigation, mutation, and snapshot for bot sessions", async () => {
    const { registry, agentNavigate, agentCommand, setCurrentUrl } = makeHarness(
      "http://127.0.0.1:3000/",
      {
        sessions: {
          sess_meta_bot: { id: "sess_meta_bot", startedBy: "bot:chief" },
        },
      },
    );

    const normalNav = await registry.call(
      "browser_navigate",
      { url: "http://127.0.0.1:3000/dashboard" },
      makeCaller("sess_dev"),
    );
    expect(normalNav.isError).toBe(false);
    expect(agentNavigate).toHaveBeenCalledTimes(1);

    setCurrentUrl("http://localhost:3000/dashboard");
    const normalClick = await registry.call("browser_click", { ref: "e1" }, makeCaller("sess_dev"));
    expect(normalClick.isError).toBe(false);
    expect(agentCommand).toHaveBeenCalledTimes(1);

    const botNavLoopback = await registry.call(
      "browser_navigate",
      { url: "http://127.0.0.1:3000/admin" },
      makeCaller("bot:chief"),
    );
    expect(botNavLoopback.isError).toBe(true);
    expect(agentNavigate).toHaveBeenCalledTimes(1);

    const botMetaLoopback = await registry.call(
      "browser_click",
      { ref: "e1" },
      makeCaller("sess_meta_bot"),
    );
    expect(botMetaLoopback.isError).toBe(true);
    expect(agentCommand).toHaveBeenCalledTimes(1);

    const botSnapLoopback = await registry.call(
      "browser_snapshot",
      {},
      makeCaller("sess_meta_bot"),
    );
    expect(botSnapLoopback.isError).toBe(true);
    expect(agentCommand).toHaveBeenCalledTimes(1);
  });
});
