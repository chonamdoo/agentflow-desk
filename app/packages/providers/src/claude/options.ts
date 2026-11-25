import type { ChildProcess } from "node:child_process";
import { readFileSync } from "node:fs";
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
import type { ResolvedCommand } from "../util/exec";
import {
  asExecutablePath,
  buildProviderEnv,
  type ExecutionEnvelope,
  isPinnedAfPath,
  spawnPreparedProcess,
} from "../util/execution-envelope";
import { explicitModel } from "../util/model";
import type { AfScope } from "../util/scope";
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

export function executableOptions(
  cmd: ResolvedCommand,
  scope?: AfScope,
  afPath?: string,
  workerLaunch?: ScopedWorkerLaunch,
): Pick<Options, "pathToClaudeCodeExecutable" | "executable"> {
  const resolvedScope = scope
    ? { ...scope, ...(afPath && !scope.afPath ? { afPath } : {}) }
    : undefined;
  const resolved = asExecutablePath({
    providerId: "claude",
    tier: "scoped",
    executable: cmd,
    afScope: resolvedScope,
    workerLaunch,
  });
  return {
    pathToClaudeCodeExecutable: resolved.path,
    ...(resolved.runtime ? { executable: resolved.runtime } : {}),
  };
}

export function claudeEnv(
  extra: Record<string, string> | undefined,
  opts?: { resume?: boolean },
): Record<string, string | undefined> {
  return {
    ...buildProviderEnv(extra),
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

export function buildQueryOptions(input: QueryOptionsInput): Options {
  const { session } = input;
  const permissionMode = permissionModeFor(session.autonomy, session.planMode);
  const bypass = permissionModeFor(session.autonomy, false) === "bypassPermissions";
  const effort = claudeEffort(session.effort);
  const pinnedPath = isPinnedAfPath(session.afScope);
  const envelope: ExecutionEnvelope = {
    providerId: "claude",
    tier: "scoped",
    executable: input.executable,
    afScope: session.afScope,
    sessionId: session.sessionId,
    cwd: session.cwd,
    env: session.env,
    workerLaunch: input.workerLaunch,
  };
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
    includeHookEvents: true,
    forwardSubagentText: true,
    ...(input.resume ? { resume: input.resume } : {}),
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
            const child = spawnPreparedProcess(
              envelope,
              {
                command: spawnOpts.command,
                args: spawnOpts.args,
                cwd: spawnOpts.cwd,
                env: spawnOpts.env,
                signal: spawnOpts.signal,
              },
              {
                stdio:
                  input.stderr || input.workerLaunch
                    ? ["pipe", "pipe", "pipe"]
                    : ["pipe", "pipe", "ignore"],
              },
            );
            if (input.stderr && child.stderr) {
              const stderrStream = child.stderr;
              const onData = (chunk: Buffer | string) => input.stderr?.(String(chunk));
              stderrStream.on("data", onData);
              child.once("close", () => stderrStream.off("data", onData));
            }
            input.onSpawn?.(child);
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
