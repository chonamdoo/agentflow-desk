import { realpathSync } from "node:fs";
import { isAbsolute, relative, resolve } from "node:path";
import type {
  McpLinkResponse,
  RunnerBackendId,
  RunnerCommand,
  RunnerCommandResult,
  RunnerEvent,
  RunnerStream,
} from "@codeden/contracts";
import {
  FORK_POINT_MISSING,
  type ProviderRegistry,
  refreshProcessPath,
  withSession,
} from "@codeden/providers";
import { buildAccountCallEnv, scrubAccountSecrets } from "./account-env";
import type { BrowserCommandHandlers } from "./browser";
import { CommandError } from "./errors";
import {
  createCheckpoint,
  diffCheckpoints,
  listCheckpoints,
  restoreFiles,
} from "./git/checkpoints";
import * as gitOps from "./git/ops";
import { unpushed } from "./git/unpushed";
import type { Journal } from "./journal";
import type { McpLinkChannel } from "./mcp/link-upstream";
import { abortOneShot, runAdapterOneShot } from "./one-shot";
import { listPorts } from "./ports";
import type { ProcessSupervisor } from "./process/supervisor";
import type { TerminalHost } from "./pty/terminal-host";
import type { SessionHost } from "./session-host";
import { scanNestedProtectedRepos } from "./workspace/bot-worktrees/nested-repo-guard";
import type { CheckRunner } from "./workspace/checks";
import type { WorkspaceFsHost } from "./workspace/fs";
import { removeWithLeftovers, stopWithLeftovers } from "./workspace/leftover-processes";
import { prepareWorkspace } from "./workspace/worktree";

/** Everything command handlers need; owned by `startRunner`. */
export interface RunnerCore {
  home: string;
  /** Where this runner runs, reported in `welcome` (`docs/remote-runners.md` §5). */
  backend: RunnerBackendId;
  version: string;
  journal: Journal;
  host: SessionHost;
  terminals: TerminalHost;
  supervisor: ProcessSupervisor;
  registry: ProviderRegistry;
  /** `browser.*` handlers over the runner's `BrowserManager` (§12.2). */
  browser: BrowserCommandHandlers;
  /** `fs.*` and `transfer.*`: workspace files for a server that doesn't share this disk. */
  files: WorkspaceFsHost;
  /** `check.*`: a session's project checks (§9 Project checks). */
  checks: CheckRunner;
  startedAt: string;
  emit: (event: RunnerEvent) => void;
  stream?: (data: RunnerStream) => void;
  /** The runner's log (background work such as emptying the worktree trash). */
  log?: (message: string) => void;
  isDraining: () => boolean;
  isShuttingDown?: () => boolean;
  drain: (opts: { reason: string; timeoutMs?: number; exitWhenDrained?: boolean }) => void;
  /** Point the MCP proxy at an upstream; returns the agent-facing proxy URL. */
  configureMcp: (upstream: { url: string | null; link: boolean }) => string | null;
  /** An `mcp.response` frame from a server connection, for the proxy's link upstream. */
  mcpResponse: (from: McpLinkChannel, frame: McpLinkResponse) => void;
  /** Exit the process shortly after the current result is sent. */
  shutdown: () => void;
}

type AnyResult = RunnerCommandResult<RunnerCommand["name"]>;

/** Execute one server command (§4.3). Throws `CommandError` for expected failures. */
export async function executeCommand(core: RunnerCore, command: RunnerCommand): Promise<AnyResult> {
  const sessionId =
    "sessionId" in command && typeof command.sessionId === "string" ? command.sessionId : undefined;
  if (sessionId) {
    return withSession(sessionId, () => executeCommandInner(core, command));
  }
  return executeCommandInner(core, command);
}

async function executeCommandInner(core: RunnerCore, command: RunnerCommand): Promise<AnyResult> {
  const { host, journal, registry, terminals } = core;
  switch (command.name) {
    case "runner.status":
      return {
        sessions: host.list(),
        ptys: terminals.ids(),
        journal: { lastSeq: journal.lastSeq, unacked: journal.unacked },
        draining: core.isDraining(),
      };
    case "runner.drain":
      core.drain(command);
      return {};
    case "runner.configure":
      return {
        mcpProxyUrl: core.configureMcp({
          url: command.mcpUpstreamUrl,
          link: command.mcpLink ?? false,
        }),
      };
    case "runner.shutdown":
      core.shutdown();
      return {};
    case "provider.detect": {
      // A long-lived runner would otherwise keep the PATH it started with; tools installed
      // since then are found, and agents and terminals started afterwards see them too.
      const added = await refreshProcessPath();
      if (added.length > 0) core.log?.(`PATH: picked up ${added.join(", ")}`);
      const adapters = command.providerId
        ? registry.list().filter((a) => a.id === command.providerId)
        : registry.list();
      const accountBundle =
        command.profileEnv || command.secretEnv
          ? buildAccountCallEnv(command.providerId, command.profileEnv, command.secretEnv)
          : undefined;
      const statuses = await Promise.all(
        adapters.map(async (a) => {
          const perAdapterBundle =
            command.providerId || !(command.profileEnv || command.secretEnv)
              ? accountBundle
              : buildAccountCallEnv(a.id, command.profileEnv, command.secretEnv);
          const status = await a.detect(
            perAdapterBundle?.env ? { env: perAdapterBundle.env } : undefined,
          );
          if (!perAdapterBundle?.secretValues.length || status.issues.length === 0) return status;
          return {
            ...status,
            issues: status.issues.map((issue) => ({
              ...issue,
              message: scrubAccountSecrets(issue.message, perAdapterBundle.secretValues),
            })),
          };
        }),
      );
      if (command.accountId || command.profileEnv || command.secretEnv) {
        return { statuses };
      }
      // A periodic availability check (the factory) only wants to know who is signed in.
      if (command.refreshModels === false) return { statuses };
      // A re-detect (after an install or a login, or "Refresh models") also refreshes model
      // lists; changes reach the server as a `providers` message as well.
      const refreshed = registry.refreshModels(adapters.map((a) => a.id));
      if (!command.waitForModels) return { statuses };
      await refreshed;
      return { statuses, providers: registry.info() };
    }

    case "provider.oneShot":
      return runAdapterOneShot(core, command);
    case "provider.oneShot.abort":
      return { aborted: abortOneShot(core, command.oneShotRequestId) };
    case "provider.fork": {
      const adapter = registry.get(command.providerId);
      if (!adapter?.capabilities().fork || !adapter.forkConversation) {
        throw new CommandError("unsupported", `Provider ${command.providerId} cannot fork`);
      }
      const bundle = buildAccountCallEnv(command.providerId, command.profileEnv, command.secretEnv);
      try {
        const resumeToken = await adapter.forkConversation(command.resumeToken, {
          cwd: command.cwd,
          ...(command.upTo ? { upTo: command.upTo } : {}),
          ...(bundle.env ? { env: bundle.env } : {}),
        });
        return { resumeToken };
      } catch (error) {
        // The conversation no longer holds the fork point: say so, apart from other failures.
        const missing = (error as { code?: unknown }).code === FORK_POINT_MISSING;
        throw new CommandError(
          missing ? FORK_POINT_MISSING : "fork_failed",
          scrubAccountSecrets((error as Error).message, bundle.secretValues),
        );
      }
    }
    // Only the conversations the server names (from its own record) are looked at or hidden.
    case "provider.history.list": {
      const adapter = registry.get(command.providerId);
      if (!adapter?.capabilities().vendorHistory || !adapter.listVendorHistory) {
        throw new CommandError("unsupported", `Provider ${command.providerId} has no own history`);
      }
      return { entries: await adapter.listVendorHistory(command.resumeTokens) };
    }
    case "provider.history.hide": {
      const adapter = registry.get(command.providerId);
      if (!adapter?.capabilities().vendorHistory || !adapter.hideVendorHistory) {
        throw new CommandError("unsupported", `Provider ${command.providerId} has no own history`);
      }
      return adapter.hideVendorHistory(command.resumeTokens);
    }

    case "workspace.prepare":
      if (core.isDraining()) throw new CommandError("draining", "Runner is draining");
      return prepareWorkspace(command, {
        home: core.home,
        supervisor: core.supervisor,
        emit: core.emit,
        isAfSession: (id) => host.isAfSession(id),
        isAfWorktree: (p) => host.isAfWorktree(p),
      });
    case "workspace.remove":
      return removeWithLeftovers(command, {
        home: core.home,
        supervisor: core.supervisor,
        terminals,
        log: core.log,
      });

    case "session.start":
      if (core.isDraining()) throw new CommandError("draining", "Runner is draining");
      return host.start(command);
    case "session.send":
      await host.send(command);
      return {};
    case "session.steer":
      await host.steer(command);
      return {};
    case "session.interrupt":
      await host.interrupt(command.sessionId);
      return {};
    case "session.compact":
      await host.compact(command.sessionId);
      return {};
    case "session.respond":
      await host.respond(command);
      return {};
    case "session.configure":
      await host.configure(command);
      return {};
    case "session.stop": {
      core.checks.cancel(command.sessionId);
      const ctx = { home: core.home, supervisor: core.supervisor, cwds: () => host.cwds() };
      await stopWithLeftovers({ ...ctx, log: core.log }, command.sessionId, async () => {
        await host.stop(command.sessionId);
        // The session's browser context (cookies, tabs) ends with the session.
        await core.browser.closeSession(command.sessionId);
      });
      return {};
    }

    case "pty.open":
      if (core.isShuttingDown?.()) throw new CommandError("draining", "Runner is shutting down");
      return terminals.open(command);
    case "pty.input":
      terminals.input(command.ptyId, command.data);
      return {};
    case "pty.resize":
      terminals.resize(command.ptyId, command.cols, command.rows);
      return {};
    case "pty.attach":
      return terminals.attach(command.ptyId);
    case "pty.close":
      await terminals.close(command.ptyId);
      return {};

    case "check.run": {
      if (core.isShuttingDown?.()) throw new CommandError("draining", "Runner is shutting down");
      if (host.isAfSession(command.sessionId) || host.isAfWorktree(command.cwd)) {
        throw new CommandError("unsupported", "Checks are disabled for af sessions");
      }
      return core.checks.run(command);
    }
    case "check.cancel":
      return { cancelled: core.checks.cancel(command.sessionId) };

    case "git.checkpoint": {
      const cp = await createCheckpoint(command.cwd, command.sessionId, command.index);
      const { index, ref, commit } = cp;
      core.emit({ kind: "checkpoint.created", sessionId: command.sessionId, index, ref, commit });
      return { ref: cp.ref, commit: cp.commit };
    }
    case "git.status":
      return gitOps.status(command.cwd);
    case "git.unpushed":
      return unpushed(command.cwd);
    case "git.diff":
      return gitOps.diff(command);
    case "git.branches":
      return gitOps.branches(command);
    case "git.commit":
      return gitOps.commit(command);
    case "git.push":
      return gitOps.push(command);

    case "checkpoint.list":
      if (command.settled) await host.settled(command.sessionId);
      return { checkpoints: await listCheckpoints(command.cwd, command.sessionId) };
    case "checkpoint.diff":
      return diffCheckpoints(command.cwd, command.sessionId, command.from, command.to);
    case "checkpoint.restoreFiles":
      return restoreFiles(command.cwd, command.sessionId, command.index, command.paths);

    case "ports.list":
      return { ports: await listPorts(command.probe) };

    case "mcp.test": {
      // Loaded on first use: the MCP client adds about 300 ms to every runner start otherwise.
      const { testMcpServer } = await import("./mcp/server-test");
      return testMcpServer({
        spec: command.spec,
        cwd: command.cwd,
        expandEnv: command.expandEnv,
        stdioEnv: command.stdioEnv,
        timeoutMs: command.timeoutMs,
        blockLoopback: command.blockLoopback,
        redactSecrets: command.redactSecrets,
        clientVersion: core.version,
        supervisor: core.supervisor,
      });
    }

    case "fs.list":
    case "fs.stat":
    case "fs.read":
    case "fs.write":
    case "transfer.open":
    case "transfer.read":
    case "transfer.write":
    case "transfer.close":
      return core.files.execute(command);

    case "botWorkspace.scanNestedRepos": {
      const resolveRealOrNormalized = (rawPath: string): string => {
        const abs = resolve(rawPath);
        try {
          return realpathSync(abs);
        } catch {
          return abs;
        }
      };
      const isSameOrInside = (parentPath: string, childPath: string): boolean => {
        const rel = relative(parentPath, childPath);
        return rel === "" || (!rel.startsWith("..") && !isAbsolute(rel));
      };
      const normalizedTarget = resolveRealOrNormalized(command.workspaceRoot);
      const blocked = command.forbiddenCodingRoots ?? [];
      for (const root of blocked) {
        const normalizedBlocked = resolveRealOrNormalized(root);
        if (isSameOrInside(normalizedBlocked, normalizedTarget)) {
          throw new CommandError(
            "invalid",
            "botWorkspace command refused: target overlaps forbidden coding common root",
          );
        }
      }
      if (host.isAfWorktree(normalizedTarget)) {
        throw new CommandError(
          "invalid",
          "botWorkspace command refused: target is inside an af coding worktree",
        );
      }
      return scanNestedProtectedRepos(normalizedTarget, { maxDepth: command.maxDepth });
    }

    default: {
      // Only `browser.*` commands reach here (checked by the type below).
      const browserCommand: Extract<RunnerCommand, { name: `browser.${string}` }> = command;
      const sessionId =
        "sessionId" in browserCommand && typeof browserCommand.sessionId === "string"
          ? browserCommand.sessionId
          : undefined;
      const cwd =
        "cwd" in browserCommand && typeof browserCommand.cwd === "string"
          ? browserCommand.cwd
          : undefined;
      if ((sessionId && host.isAfSession(sessionId)) || (cwd && host.isAfWorktree(cwd))) {
        throw new CommandError("unsupported", "Browser is disabled for af sessions");
      }
      return core.browser.execute(browserCommand);
    }
  }
}
