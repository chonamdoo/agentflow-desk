import { type BrowserTab, MAX_FOCUS_TYPE_CHARS } from "@codeden/contracts";
import { z } from "zod";
import {
  assertDestinationAllowed,
  createSafeEgressGuard,
  type SafeEgressGuard,
} from "../../security/ssrf-policy";
import type { AppServices } from "../../services/container";
import { type AnyServerTool, defineTool, ToolError } from "../define";
import { dialogNote, withDialogNote } from "./browser-dialog";
import { type ComputerBrowserStep, computeBrowserTargetBinding } from "./computer-commit-gate";

/**
 * Agent browser tools (§12.2): agents drive the same session browser the user watches in the
 * panel. Every call acts on the caller's own session (taken from its MCP token), never on a
 * session named in the input.
 */

export const tabId = z
  .string()
  .min(1)
  .max(100)
  .optional()
  .describe("Tab id (t1, t2, ...); default: the active tab");
export const ref = z
  .string()
  .regex(/^(f\d+)?e\d+$/, "An element ref from browser_snapshot, e.g. e12")
  .describe("Element ref from the latest browser_snapshot, e.g. e12");
const approvalTokenSchema = z.string().min(1).max(256).optional();

const SELF_GUARDED_BROWSER_TOOL_NAMES = new Set<string>([
  "browser_navigate",
  "browser_click",
  "browser_type",
  "browser_press",
  "browser_evaluate",
]);

const GATED_MUTATING_BROWSER_TOOL_NAMES = new Set<string>([
  ...SELF_GUARDED_BROWSER_TOOL_NAMES,
  "browser_select",
  "browser_upload",
  "browser_mouse",
  "browser_dialog",
]);

function normalizeCandidateUrl(raw: string): string {
  const trimmed = raw.trim();
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)) return trimmed;
  return `http://${trimmed}`;
}

function isLoopbackOriginUrl(rawUrl: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return false;
  const host = parsed.hostname.toLowerCase();
  return (
    host === "localhost" ||
    host === "127.0.0.1" ||
    host === "::1" ||
    host === "[::1]" ||
    host.startsWith("127.")
  );
}

function hasBotSessionMarker(value: unknown): boolean {
  if (typeof value !== "string") return false;
  const lower = value.trim().toLowerCase();
  return (
    lower === "bot" ||
    lower === "automation" ||
    lower.startsWith("bot:") ||
    lower.startsWith("bot_")
  );
}

function isBotOrUntrustedSession(sessionId: string, services?: AppServices): boolean {
  if (hasBotSessionMarker(sessionId)) return true;
  const repo = (services as { sessionRepo?: { get?: (id: string) => unknown } } | undefined)
    ?.sessionRepo;
  if (!repo || typeof repo.get !== "function") return false;
  try {
    const session = repo.get(sessionId) as
      | {
          readonly automationRunId?: string | null;
          readonly startedBy?: string | null;
          readonly workKey?: string | null;
          readonly purpose?: string | null;
          readonly botId?: string | null;
        }
      | undefined;
    if (!session || typeof session !== "object") return false;
    if (session.automationRunId !== null && session.automationRunId !== undefined) return true;
    if (typeof session.botId === "string" && session.botId.trim().length > 0) return true;
    return (
      hasBotSessionMarker(session.startedBy) ||
      hasBotSessionMarker(session.workKey) ||
      hasBotSessionMarker(session.purpose)
    );
  } catch {
    return false;
  }
}

function tabLine(tabs: BrowserTab[]): string {
  return tabs
    .map((t) => `${t.active ? "*" : " "} ${t.tabId} ${t.title || "(untitled)"} - ${t.url}`)
    .join("\n");
}

export async function guardLegacyBrowserToolCall(opts: {
  readonly toolName: string;
  readonly services: AppServices;
  readonly sessionId: string;
  readonly input: Record<string, unknown>;
}): Promise<SafeEgressGuard | undefined> {
  if (!GATED_MUTATING_BROWSER_TOOL_NAMES.has(opts.toolName)) return undefined;
  const untrustedSession = isBotOrUntrustedSession(opts.sessionId, opts.services);
  const approvalToken =
    typeof opts.input.approvalToken === "string" && opts.input.approvalToken.trim().length > 0
      ? opts.input.approvalToken.trim()
      : undefined;

  if (opts.toolName === "browser_navigate") {
    const rawUrl = typeof opts.input.url === "string" ? opts.input.url : "";
    const normalized = normalizeCandidateUrl(rawUrl);
    if (!untrustedSession && isLoopbackOriginUrl(normalized)) return undefined;
    const validated = await assertDestinationAllowed(normalized);
    const egressGuard = createSafeEgressGuard([validated]);
    await egressGuard.assertUrlAllowed(validated.url.toString());
    const step: ComputerBrowserStep = {
      action: "navigate",
      url: validated.url.toString(),
      method: untrustedSession ? "POST" : "GET",
    };
    opts.services.computerCommitGate.assertAndConsumeApproval(step, {
      sessionId: opts.sessionId,
      approvalToken,
      requireLiveTarget: false,
    });
    return egressGuard;
  }

  let activeTab: BrowserTab | undefined;
  try {
    const state = await opts.services.browser.tabs(opts.sessionId);
    if (state.open && state.tabs.length > 0) {
      const requestedTabId = typeof opts.input.tabId === "string" ? opts.input.tabId : undefined;
      activeTab =
        (requestedTabId ? state.tabs.find((t) => t.tabId === requestedTabId) : undefined) ??
        state.tabs.find((t) => t.active) ??
        state.tabs[0];
    }
  } catch {
    if (!untrustedSession) return undefined;
  }

  const liveUrl = activeTab?.url?.trim() ?? "";
  if (!liveUrl) {
    if (!untrustedSession) return undefined;
    throw new ToolError("External browser mutation requires an active validated tab");
  }
  if (!untrustedSession && (liveUrl === "about:blank" || isLoopbackOriginUrl(liveUrl))) {
    return undefined;
  }

  const validated = await assertDestinationAllowed(liveUrl);
  const egressGuard = createSafeEgressGuard([validated]);
  const rechecked = await egressGuard.assertUrlAllowed(liveUrl, validated.url);
  if (!untrustedSession && approvalToken === undefined) {
    return egressGuard;
  }
  const validatedUrl = rechecked.url.toString();
  const step = buildCommitStepForLegacyTool(opts.toolName, validatedUrl, opts.input);
  const liveBinding = computeBrowserTargetBinding(step);
  opts.services.computerCommitGate.assertAndConsumeApproval(step, {
    sessionId: opts.sessionId,
    approvalToken,
    liveTarget: {
      origin: liveBinding.origin,
      url: liveBinding.url,
      targetHash: liveBinding.targetHash,
      tabId: activeTab?.tabId,
    },
    requireLiveTarget: true,
  });
  return egressGuard;
}

export function buildCommitStepForLegacyTool(
  toolName: string,
  url: string,
  input: Record<string, unknown>,
): ComputerBrowserStep {
  const targetRef = typeof input.ref === "string" ? input.ref : undefined;
  switch (toolName) {
    case "browser_click":
      return {
        action: "click",
        url,
        ref: targetRef,
        args: {
          button: typeof input.button === "string" ? input.button : "left",
          doubleClick: input.doubleClick === true,
        },
      };
    case "browser_type":
      return {
        action: "type",
        url,
        method: "POST",
        ref: targetRef,
        text: typeof input.text === "string" ? input.text : "",
        submitsForm: input.submit === true,
      };
    case "browser_press":
      return {
        action: "press",
        url,
        key: typeof input.key === "string" ? input.key : "Enter",
      };
    case "browser_select":
      return { action: "select", url, ref: targetRef };
    case "browser_upload":
      return {
        action: "upload",
        url,
        ref: targetRef,
        fileNames: Array.isArray(input.paths)
          ? input.paths.filter((p): p is string => typeof p === "string")
          : undefined,
      };
    case "browser_mouse":
      return {
        action: input.action === "drag" ? "drag" : "click",
        url,
        args: {
          mouseAction: typeof input.action === "string" ? input.action : "click",
          x: typeof input.x === "number" ? input.x : 0,
          y: typeof input.y === "number" ? input.y : 0,
          ...(typeof input.toX === "number" ? { toX: input.toX } : {}),
          ...(typeof input.toY === "number" ? { toY: input.toY } : {}),
          ...(typeof input.button === "string" ? { button: input.button } : {}),
          ...(typeof input.clickCount === "number" ? { clickCount: input.clickCount } : {}),
        },
      };
    case "browser_dialog":
      return {
        action: "accept_dialog",
        url,
        dialogMessage: typeof input.dialogId === "string" ? input.dialogId : undefined,
        args: {
          accept: input.accept === true,
          ...(typeof input.promptText === "string" ? { promptText: input.promptText } : {}),
        },
      };
    case "browser_evaluate":
      return {
        action: "evaluate",
        url,
        args: {
          expression: typeof input.expression === "string" ? input.expression : "",
        },
      };
    default:
      return { action: "click", url, ref: targetRef };
  }
}

export function wrapBrowserToolsWithCommitGate(tools: readonly AnyServerTool[]): AnyServerTool[] {
  return tools.map((tool) => {
    if (
      !GATED_MUTATING_BROWSER_TOOL_NAMES.has(tool.name) ||
      SELF_GUARDED_BROWSER_TOOL_NAMES.has(tool.name)
    ) {
      return tool;
    }
    const extendedInput =
      tool.input instanceof z.ZodObject
        ? tool.input.safeExtend({ approvalToken: approvalTokenSchema })
        : tool.input;
    const wrapped: AnyServerTool = {
      ...tool,
      input: extendedInput,
      handler: async (input, ctx) => {
        const record = (input && typeof input === "object" ? input : {}) as Record<string, unknown>;
        if (ctx.sessionId) {
          await guardLegacyBrowserToolCall({
            toolName: tool.name,
            services: ctx.services,
            sessionId: ctx.sessionId,
            input: record,
          });
        }
        if ("approvalToken" in record) {
          const { approvalToken: _approvalToken, ...rest } = record;
          return tool.handler(rest, ctx);
        }
        return tool.handler(input, ctx);
      },
    };
    return wrapped;
  });
}

export const browserNavigate = defineTool({
  name: "browser_navigate",
  description:
    "Open a URL in your session's browser (the same browser the user sees in AgentFlow's browser panel). Opens the browser on first use. Bare host:port gets http://. Follow with browser_snapshot to read the page.",
  roles: ["agent"],
  scope: "session",
  input: z.object({
    url: z.string().min(1).max(8_000),
    tabId,
    approvalToken: approvalTokenSchema,
  }),
  handler: async (input, { services, sessionId }) => {
    const egressGuard = await guardLegacyBrowserToolCall({
      toolName: "browser_navigate",
      services,
      sessionId,
      input,
    });
    const result = await services.browser.agentNavigate(sessionId, input.url, input.tabId);
    if (egressGuard && result.url) {
      try {
        await egressGuard.assertUrlAllowed(result.url);
      } catch (err) {
        await services.browser
          .agentNavigate(sessionId, "about:blank", input.tabId)
          .catch(() => undefined);
        throw err;
      }
    }
    const { tabs } = await services.browser.tabs(sessionId);
    const status = result.status ? ` (HTTP ${result.status})` : "";
    return `Navigated to ${result.url ?? input.url}${status}.\nTabs:\n${tabLine(tabs)}`;
  },
});

async function assertSnapshotUrlAllowed(
  rawUrl: string | undefined,
  untrustedSession: boolean,
): Promise<void> {
  const trimmed = rawUrl?.trim() ?? "";
  if (!trimmed || trimmed === "about:blank") return;
  if (!untrustedSession && isLoopbackOriginUrl(trimmed)) return;
  const validated = await assertDestinationAllowed(trimmed);
  const egressGuard = createSafeEgressGuard([validated]);
  await egressGuard.assertUrlAllowed(trimmed, validated.url);
}

export const browserSnapshot = defineTool({
  name: "browser_snapshot",
  description:
    "Accessibility snapshot of the page as YAML, with element refs (e12) to use in browser_click, browser_type, browser_select and browser_upload. Take a new snapshot after the page changes.",
  roles: ["agent"],
  scope: "session",
  input: z.object({ tabId }),
  handler: async (input, { services, sessionId }) => {
    const untrustedSession = isBotOrUntrustedSession(sessionId, services);
    try {
      const state = await services.browser.tabs(sessionId);
      if (state.open && state.tabs.length > 0) {
        const activeTab =
          (input.tabId ? state.tabs.find((t) => t.tabId === input.tabId) : undefined) ??
          state.tabs.find((t) => t.active) ??
          state.tabs[0];
        await assertSnapshotUrlAllowed(activeTab?.url, untrustedSession);
      }
    } catch (err) {
      if (err instanceof Error && err.name === "SsrfBlockedError") {
        throw err;
      }
    }
    const snap = await services.browser.agentCommand({
      name: "browser.snapshot",
      sessionId,
      tabId: input.tabId,
    });
    await assertSnapshotUrlAllowed(snap.url, untrustedSession);
    const head = `Tab ${snap.tabId}: ${snap.title} - ${snap.url}`;
    // The page is paused under a dialog: there is nothing else to read until it is answered.
    if (snap.dialog) return `${head}\n\n${dialogNote(snap.dialog)}`;
    const note = snap.truncated ? "\n(snapshot truncated)" : "";
    return `${head}\n\n${snap.snapshot}${note}`;
  },
});

export const browserClick = defineTool({
  name: "browser_click",
  description:
    "Click an element by its ref from browser_snapshot. For things without a useful ref (canvas, map, drag handle), click at screenshot coordinates with browser_mouse. To pick an option of a <select> menu (a combobox, or a listbox, in the snapshot) use browser_select, and to upload files (a file input, or a button or drop zone that opens a file chooser) use browser_upload: their popups can't be clicked.",
  roles: ["agent"],
  scope: "session",
  input: z.object({
    ref,
    button: z.enum(["left", "middle", "right"]).optional(),
    doubleClick: z.boolean().optional(),
    tabId,
    approvalToken: approvalTokenSchema,
  }),
  handler: async (input, { services, sessionId }) => {
    await guardLegacyBrowserToolCall({
      toolName: "browser_click",
      services,
      sessionId,
      input,
    });
    const { approvalToken: _approvalToken, ...commandInput } = input;
    const { dialog } = await services.browser.agentCommand({
      name: "browser.click",
      sessionId,
      ...commandInput,
    });
    return withDialogNote(`Clicked ${input.ref}.`, dialog);
  },
});

export const browserType = defineTool({
  name: "browser_type",
  description: `Fill an editable element (input, textarea, contenteditable) by ref, replacing its value (for a <select> menu use browser_select, for a file input browser_upload). Without a ref, types the text as key presses into whatever has focus (at most ${MAX_FOCUS_TYPE_CHARS} characters), e.g. after clicking into a canvas editor with browser_mouse. \`submit: true\` presses Enter afterwards.`,
  roles: ["agent"],
  scope: "session",
  input: z
    .object({
      ref: ref.optional(),
      text: z.string().max(100_000),
      submit: z.boolean().optional(),
      tabId,
      approvalToken: approvalTokenSchema,
    })
    .refine((v) => v.ref !== undefined || v.text.length <= MAX_FOCUS_TYPE_CHARS, {
      message: `Without a ref, type at most ${MAX_FOCUS_TYPE_CHARS} characters`,
      path: ["text"],
    }),
  handler: async (input, { services, sessionId }) => {
    await guardLegacyBrowserToolCall({
      toolName: "browser_type",
      services,
      sessionId,
      input,
    });
    const { approvalToken: _approvalToken, ...commandInput } = input;
    const { dialog } = await services.browser.agentCommand({
      name: "browser.type",
      sessionId,
      ...commandInput,
    });
    const where = input.ref ? `into ${input.ref}` : "at the focused element";
    return withDialogNote(`Typed ${where}${input.submit ? " and pressed Enter" : ""}.`, dialog);
  },
});

export const browserPress = defineTool({
  name: "browser_press",
  description: "Press a key or chord on the focused element, e.g. Enter, Escape, Control+A.",
  roles: ["agent"],
  scope: "session",
  input: z.object({
    key: z.string().min(1).max(60),
    tabId,
    approvalToken: approvalTokenSchema,
  }),
  handler: async (input, { services, sessionId }) => {
    await guardLegacyBrowserToolCall({
      toolName: "browser_press",
      services,
      sessionId,
      input,
    });
    const { approvalToken: _approvalToken, ...commandInput } = input;
    const { dialog } = await services.browser.agentCommand({
      name: "browser.press",
      sessionId,
      ...commandInput,
    });
    return withDialogNote(`Pressed ${input.key}.`, dialog);
  },
});

export const browserLogs = defineTool({
  name: "browser_logs",
  description:
    "Console messages (including page errors) and network requests captured in your browser. Pass `since` (the last id you saw) to get only new entries.",
  roles: ["agent"],
  scope: "session",
  input: z.object({
    kind: z.enum(["console", "network", "all"]).optional(),
    since: z.int().nonnegative().optional(),
    limit: z.int().min(1).max(500).optional(),
    tabId,
  }),
  handler: async (input, { services, sessionId }) => {
    // Reads captured buffers only: not shown as the agent acting on the page.
    const logs = await services.browser.command({
      name: "browser.logs",
      sessionId,
      ...input,
      limit: input.limit ?? 100,
    });
    const lines: string[] = [];
    if (input.kind !== "network") {
      lines.push(`Console (${logs.console.length}):`);
      for (const e of logs.console) {
        const where = e.url ? ` (${e.url}${e.line !== undefined ? `:${e.line}` : ""})` : "";
        lines.push(`#${e.id} [${e.level}] ${e.text}${where}`);
      }
    }
    if (input.kind !== "console") {
      lines.push(`Network (${logs.network.length}):`);
      for (const e of logs.network) {
        const result = e.failure ?? (e.status === null ? "pending" : String(e.status));
        lines.push(`#${e.id} ${e.method} ${e.url} -> ${result} (${e.resourceType})`);
      }
    }
    return lines.join("\n");
  },
});

export const browserWait = defineTool({
  name: "browser_wait",
  description:
    "Wait until a CSS selector is visible, some text appears, or the network is idle (pass exactly one).",
  roles: ["agent"],
  scope: "session",
  input: z
    .object({
      selector: z.string().min(1).optional(),
      text: z.string().min(1).optional(),
      networkIdle: z.boolean().optional(),
      timeoutMs: z.int().min(1).max(60_000).optional(),
      tabId,
    })
    .refine((v) => [v.selector, v.text, v.networkIdle || undefined].filter(Boolean).length === 1, {
      message: "Pass exactly one of selector, text or networkIdle",
    }),
  handler: async (input, { services, sessionId }) => {
    const { matched } = await services.browser.agentCommand({
      name: "browser.wait",
      sessionId,
      ...input,
    });
    return matched ? "Matched." : "Timed out before it matched.";
  },
});

export const browserEvaluate = defineTool({
  name: "browser_evaluate",
  description:
    "Evaluate a JavaScript expression or function source in the page and return its JSON result. Use it to read page state that the snapshot does not show; prefer browser_click and browser_type for interaction. Runs with a 5 second timeout and a result size cap.",
  roles: ["agent"],
  scope: "session",
  input: z.object({
    expression: z.string().min(1).max(20_000),
    tabId,
    approvalToken: approvalTokenSchema,
  }),
  handler: async (input, { services, sessionId }) => {
    await guardLegacyBrowserToolCall({
      toolName: "browser_evaluate",
      services,
      sessionId,
      input,
    });
    const { approvalToken: _approvalToken, ...commandInput } = input;
    const result = await services.browser.agentCommand({
      name: "browser.evaluate",
      sessionId,
      ...commandInput,
    });
    return result.truncated ? `${result.json}\n(result truncated)` : result.json;
  },
});

export const browserOpenDevServer = defineTool({
  name: "browser_open_dev_server",
  description:
    "Open a local dev server (http://localhost:<port>) in a new tab of your browser. Without a port, AgentFlow looks for dev servers you started and opens the only one, or lists them.",
  roles: ["agent"],
  scope: "session",
  input: z.object({
    port: z.int().min(1).max(65535).optional(),
    path: z.string().startsWith("/").max(2_000).optional(),
  }),
  handler: async (input, { services, sessionId }) => {
    let port = input.port;
    if (port === undefined) {
      const servers = await services.browser.devServers();
      if (servers.length === 0) {
        throw new ToolError("No dev server found. Start one, then pass its port.");
      }
      if (servers.length > 1) {
        return `Several dev servers are running; call again with a port:\n${servers
          .map((s) => `- ${s.url}${s.pid ? ` (pid ${s.pid})` : ""}`)
          .join("\n")}`;
      }
      port = servers[0]?.port as number;
    }
    const { tab } = await services.browser.agentOpenDevServer(sessionId, port, input.path);
    return `Opened ${tab.url} in tab ${tab.tabId}. Use browser_snapshot to read it.`;
  },
});
