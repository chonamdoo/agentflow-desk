import { type ChildProcess, spawn } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import type {
  CanUseTool,
  EffortLevel,
  HookCallbackMatcher,
  HookEvent,
  Options,
  SDKUserMessage,
  McpServerConfig as SdkMcpServerConfig,
} from "@anthropic-ai/claude-agent-sdk";
import {
  CODEDEN_VERSION,
  type McpServerConfig,
  type ReasoningEffort,
  type SessionOptions,
  type UserInput,
} from "@codeden/contracts";
import { agentEnv } from "../util/agent-env";
import { logSpawn, ownNodeEnv, type ResolvedCommand } from "../util/exec";
import { explicitModel } from "../util/model";
import { type AfScope, clearScopeStatus, wrapperScript } from "../util/scope";
import type { ScopedWorkerLaunch } from "../util/worker-launch";
import { permissionModeFor } from "./permissions";
import { EDIT_TOOLS } from "./tools";

/** Map a CodeDen effort to Claude's effort levels (`minimal` has no Claude equivalent). */
export function claudeEffort(effort: ReasoningEffort | undefined): EffortLevel | undefined {
  if (!effort) return undefined;
  return effort === "minimal" ? "low" : effort;
}

/** CodeDen MCP server configs -> Claude `mcpServers` (the private config file's content). */
export function claudeMcpServers(
  servers: readonly McpServerConfig[],
): Record<string, SdkMcpServerConfig> {
  const out: Record<string, SdkMcpServerConfig> = {};
  for (const server of servers) {
    out[server.name] =
      server.transport === "http"
        ? { type: "http", url: server.url, ...(server.headers ? { headers: server.headers } : {}) }
        : {
            type: "stdio",
            command: server.command,
            args: server.args,
            ...(server.env ? { env: server.env } : {}),
          };
  }
  return out;
}

/** Allow every tool of trusted MCP servers (CodeDen's own) without permission prompts. */
export function trustedMcpTools(
  servers: readonly McpServerConfig[],
): Pick<Options, "allowedTools"> {
  const allowed = servers
    .filter((s) => s.transport === "http" && s.trusted)
    .map((s) => `mcp__${s.name}`);
  return allowed.length > 0 ? { allowedTools: allowed } : {};
}

/** Point the SDK at the user's installed `claude` (native binary or JS entry point). */
export function executableOptions(
  cmd: ResolvedCommand,
  scope?: AfScope,
  afPath?: string,
  workerLaunch?: ScopedWorkerLaunch,
): Pick<Options, "pathToClaudeCodeExecutable" | "executable"> {
  if (scope) {
    const script = wrapperScript(
      scope,
      cmd.kind === "node-script" ? cmd.script : cmd.path,
      scope.afPath ?? afPath,
      workerLaunch,
    );
    const scopeLabel = scope.run ?? `${scope.role ?? "role"}-${scope.project ?? "global"}`;
    const safeRun = scopeLabel.replace(/[^a-zA-Z0-9_-]/g, "_");
    const safeTask = (scope.task ?? "default").replace(/[^a-zA-Z0-9_-]/g, "_");
    const wrapperDir = mkdtempSync(
      join(tmpdir(), `af-wrap-${safeRun}-${safeTask}-${scope.attempt ?? 0}-`),
    );
    const wrapperPath = join(wrapperDir, "wrapper.sh");
    writeFileSync(wrapperPath, script, { mode: 0o755 });
    chmodSync(wrapperPath, 0o755);
    return { pathToClaudeCodeExecutable: wrapperPath };
  }
  if (cmd.kind === "native") return { pathToClaudeCodeExecutable: cmd.path };
  if (cmd.kind === "node-script")
    return { pathToClaudeCodeExecutable: cmd.script, executable: "node" };
  throw new Error(
    `Cannot launch ${cmd.path} directly. Install Claude Code with its native installer or npm.`,
  );
}

/**
 * Environment for the Claude process: the user's env (`agentEnv`) plus session extras. The
 * entrypoint is always `sdk-ts`, which keeps CodeDen's sessions out of Claude Code's own
 * `/resume` pickers. The SDK only sets it when unset, so a CodeDen started from a Claude Code
 * terminal would otherwise pass on that terminal's `cli`.
 */
export function claudeEnv(
  extra: Record<string, string> | undefined,
  opts?: { resume?: boolean },
): Record<string, string | undefined> {
  return {
    ...agentEnv(extra),
    CLAUDE_AGENT_SDK_CLIENT_APP: `codeden/${CODEDEN_VERSION}`,
    CLAUDE_CODE_ENTRYPOINT: "sdk-ts",
    ...(opts?.resume ? { CLAUDE_CODE_RESUME_INTERRUPTED_TURN: "0" } : {}),
  };
}

export interface QueryOptionsInput {
  session: SessionOptions;
  executable: ResolvedCommand;
  canUseTool?: CanUseTool;
  hooks?: Partial<Record<HookEvent, HookCallbackMatcher[]>>;
  abortController?: AbortController;
  resume?: string;
  stderr?: (data: string) => void;
  onSpawn?: (child: ChildProcess) => void;
  workerLaunch?: ScopedWorkerLaunch;
  /**
   * The session's MCP servers as a private file (`writePrivateMcpConfig` with `{ mcpServers }`),
   * required when it has any.
   */
  mcpConfigFile?: string;
}

/**
 * The session's MCP servers for the CLI: `--mcp-config <file>`. Never the SDK's `mcpServers`,
 * which it passes inline (`--mcp-config <json>`), bearer tokens included, on the command line any
 * local process can read (§15).
 */
function mcpConfigArgs(input: QueryOptionsInput): Pick<Options, "extraArgs"> {
  if (input.session.mcpServers.length === 0) return {};
  if (!input.mcpConfigFile) {
    throw new Error("A Claude session's MCP servers must be passed as a private config file");
  }
  return { extraArgs: { "mcp-config": input.mcpConfigFile } };
}

type SpawnOptionsLike = Parameters<NonNullable<Options["spawnClaudeCodeProcess"]>>[0];

function withoutPath(env: SpawnOptionsLike["env"]): SpawnOptionsLike["env"] {
  const rest = { ...env };
  delete rest.PATH;
  return rest;
}

/** Build the `query()` options for a session (§7.2). */
export function buildQueryOptions(input: QueryOptionsInput): Options {
  const { session } = input;
  const permissionMode = permissionModeFor(session.autonomy, session.planMode);
  // Under Full, a session that starts in plan mode switches to `bypassPermissions` once the
  // plan is approved, which the CLI only accepts when it was launched allowing it.
  const bypass = permissionModeFor(session.autonomy, false) === "bypassPermissions";
  const effort = claudeEffort(session.effort);
  const pinnedPath = Boolean(session.afScope?.afPath && isAbsolute(session.afScope.afPath));
  return {
    ...executableOptions(
      input.executable,
      session.afScope,
      session.afScope?.afPath,
      input.workerLaunch,
    ),
    cwd: session.cwd,
    additionalDirectories: session.additionalDirectories,
    ...(explicitModel(session.model) ? { model: explicitModel(session.model) } : {}),
    ...(effort ? { effort } : {}),
    permissionMode,
    ...(bypass ? { allowDangerouslySkipPermissions: true } : {}),
    includePartialMessages: true,
    // Hook runs from the user's settings show in the transcript (`hook_run` items, §12.4).
    includeHookEvents: true,
    forwardSubagentText: true,
    ...(input.resume ? { resume: input.resume } : {}),
    // Read-only sessions (orchestrator, PMs) never get the edit tools (§11.2).
    ...(session.readOnly ? { disallowedTools: [...EDIT_TOOLS] } : {}),
    ...mcpConfigArgs(input),
    ...trustedMcpTools(session.mcpServers),
    systemPrompt: {
      type: "preset",
      preset: "claude_code",
      ...(session.systemPrompt ? { append: session.systemPrompt } : {}),
    },
    env: claudeEnv(session.env, { resume: Boolean(input.resume) }),
    ...(input.workerLaunch || pinnedPath || process.env.AFDESK_TEST === "1" || input.onSpawn
      ? {
          spawnClaudeCodeProcess: (spawnOpts: SpawnOptionsLike) => {
            if (session.afScope) clearScopeStatus(session.afScope);
            const env = pinnedPath ? withoutPath(spawnOpts.env) : spawnOpts.env;
            const child: ChildProcess = spawn(spawnOpts.command, spawnOpts.args, {
              cwd: spawnOpts.cwd,
              env: input.workerLaunch ? ownNodeEnv(env) : env,
              signal: spawnOpts.signal,
              stdio:
                input.stderr || input.workerLaunch
                  ? ["pipe", "pipe", "pipe"]
                  : ["pipe", "pipe", "ignore"],
            });
            input.workerLaunch?.observe(child);
            if (input.stderr) {
              child.stderr?.on("data", (chunk: Buffer | string) => input.stderr?.(String(chunk)));
            }
            input.onSpawn?.(child);
            logSpawn(child.pid, spawnOpts.command, session.sessionId);
            return child as unknown as ReturnType<NonNullable<Options["spawnClaudeCodeProcess"]>>;
          },
        }
      : {}),
    canUseTool: input.canUseTool,
    hooks: input.hooks,
    abortController: input.abortController,
    ...(input.stderr ? { stderr: input.stderr } : {}),
  };
}

type ContentBlock =
  | { type: "text"; text: string }
  | { type: "image"; source: { type: "base64"; media_type: string; data: string } };

/** Convert CodeDen `UserInput` (text, images, file references) to an SDK user message. */
export function toSdkUserMessage(input: UserInput): SDKUserMessage {
  const blocks: ContentBlock[] = [];
  const fileRefs: string[] = [];
  for (const attachment of input.attachments) {
    if (attachment.source?.type === "artifact") {
      throw new Error("Artifact attachments must be resolved to a path or base64 before sending");
    }
    if (attachment.type === "file") {
      fileRefs.push(attachment.path);
      continue;
    }
    const source = attachment.source;
    if (source.type === "base64") {
      blocks.push({
        type: "image",
        source: { type: "base64", media_type: attachment.mediaType, data: source.data },
      });
    } else {
      const data = readFileSync(source.path).toString("base64");
      blocks.push({
        type: "image",
        source: { type: "base64", media_type: attachment.mediaType, data },
      });
    }
  }
  const text = fileRefs.length
    ? `${input.text}\n\nAttached files:\n${fileRefs.map((p) => `- ${p}`).join("\n")}`
    : input.text;
  const content = blocks.length ? [{ type: "text" as const, text }, ...blocks] : text;
  return {
    type: "user",
    message: { role: "user", content: content as SDKUserMessage["message"]["content"] },
    parent_tool_use_id: null,
  };
}
