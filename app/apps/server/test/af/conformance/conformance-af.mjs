#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";

const selfExe = realpathSync(process.argv[1]);
const selfSha = createHash("sha256").update(readFileSync(selfExe)).digest("hex");
const selfVersion = "0.7.9-conformance";

function fail(msg, code = 2) {
  process.stderr.write(`${msg}\n`);
  process.exit(code);
}

function getStateRoot() {
  if (process.env.AGENT_FLOW_STATE_ROOT) {
    return { resolved: resolve(process.env.AGENT_FLOW_STATE_ROOT), source: "env" };
  }
  if (process.env.XDG_STATE_HOME) {
    return { resolved: join(resolve(process.env.XDG_STATE_HOME), "agent-flow"), source: "xdg" };
  }
  const home = process.env.HOME || "/tmp";
  return { resolved: join(resolve(home), ".local", "state", "agent-flow"), source: "home" };
}

function nextRecordTs() {
  const clockPath = process.env.AF_TEST_CLOCK;
  if (clockPath && existsSync(clockPath)) {
    const raw = readFileSync(clockPath, "utf8").trim();
    const secs = Number.parseInt(raw, 10);
    if (Number.isFinite(secs)) {
      writeFileSync(clockPath, `${secs + 1}\n`);
      return new Date(secs * 1000).toISOString().replace(".000Z", "Z");
    }
  }
  return "2023-11-14T22:13:20Z";
}

function nextRunId(existingCount) {
  const seedPath = process.env.AF_TEST_ID_SEED;
  if (seedPath && existsSync(seedPath)) {
    const seed = readFileSync(seedPath, "utf8").trim();
    const digest = createHash("sha256")
      .update(`${seed}:run:${existingCount + 1}`)
      .digest("hex")
      .slice(0, 10);
    return `run-${digest}`;
  }
  return `run-${String(existingCount + 1).padStart(4, "0")}`;
}

function gitCommonDir(repoPath) {
  const dotGit = join(repoPath, ".git");
  if (!existsSync(dotGit)) {
    return dotGit;
  }
  const st = statSync(dotGit);
  if (st.isDirectory()) {
    return dotGit;
  }
  const raw = readFileSync(dotGit, "utf8").trim();
  const match = /^gitdir:\s*(.+)$/.exec(raw);
  if (match) {
    const gitDir = resolve(repoPath, match[1].trim());
    const commondirFile = join(gitDir, "commondir");
    if (existsSync(commondirFile)) {
      return resolve(gitDir, readFileSync(commondirFile, "utf8").trim());
    }
    return gitDir;
  }
  return dotGit;
}

function readJsonl(file) {
  if (!existsSync(file)) return [];
  const raw = readFileSync(file, "utf8").trim();
  if (!raw) return [];
  return raw.split("\n").map((line) => JSON.parse(line));
}

function appendJsonl(file, record) {
  mkdirSync(dirname(file), { recursive: true });
  const existing = readJsonl(file);
  const seq = existing.length + 1;
  const prevHash =
    existing.length > 0
      ? createHash("sha256")
          .update(JSON.stringify(existing[existing.length - 1]))
          .digest("hex")
      : "0".repeat(64);
  const full = { seq, ts: nextRecordTs(), prev: prevHash, ...record };
  appendFileSync(file, `${JSON.stringify(full)}\n`);
  return full;
}

function actorForCurrentCall() {
  const disabled = (process.env.AF_TEST_DISABLE || "").split(",");
  if (disabled.includes("surface_neutral") && process.env.AF_HUMAN_SURFACE === "1") {
    return { by: "human", surface: "app", host: "desktop-surface" };
  }
  return { by: "human" };
}

function projectIdForPath(repoPath) {
  const canon = existsSync(repoPath) ? realpathSync(repoPath) : resolve(repoPath);
  return `proj_${createHash("sha256").update(canon).digest("hex").slice(0, 12)}`;
}

function globalControlPath(stateRoot) {
  return join(stateRoot, "control.jsonl");
}

function repoAfDir(repoPath) {
  return join(gitCommonDir(repoPath), "agent-flow");
}

function repoControlPath(repoPath) {
  return join(repoAfDir(repoPath), "control.jsonl");
}

function runLedgerPath(repoPath, runId) {
  return join(repoAfDir(repoPath), "runs", runId, "ledger.jsonl");
}

function kitJsonPath(repoPath) {
  return join(repoAfDir(repoPath), "kit", "kit.json");
}

function projectJsonPath(repoPath) {
  return join(repoAfDir(repoPath), "project.json");
}

function readGlobalHoldState(stateRoot) {
  const recs = readJsonl(globalControlPath(stateRoot));
  let hold = null;
  let holdGen = 0;
  for (const r of recs) {
    if (r.type === "hold.set") {
      holdGen = typeof r.gen === "number" ? r.gen : holdGen + 1;
      hold = { gen: holdGen, mode: r.mode, scope: "global", drained: false };
    } else if (r.type === "hold.drained") {
      if (hold && r.gen === hold.gen) hold.drained = true;
    } else if (r.type === "hold.cleared") {
      hold = null;
    }
  }
  return { hold, lastGen: holdGen };
}

function readGlobalHold(stateRoot) {
  return readGlobalHoldState(stateRoot).hold;
}

function listRegisteredProjects(stateRoot) {
  const recs = readJsonl(globalControlPath(stateRoot));
  const map = new Map();
  for (const r of recs) {
    if (r.type === "project.added") {
      map.set(r.id, { id: r.id, path: r.path });
    } else if (r.type === "project.removed") {
      map.delete(r.id);
    }
  }
  return Array.from(map.values());
}

function readKit(repoPath) {
  const kp = kitJsonPath(repoPath);
  if (!existsSync(kp)) {
    return { version: null, digest: null, capabilities: [], differs_from_machine: null };
  }
  const parsed = JSON.parse(readFileSync(kp, "utf8"));
  return {
    version: parsed.version ?? null,
    digest: parsed.digest ?? null,
    capabilities: Array.isArray(parsed.capabilities) ? parsed.capabilities : [],
    differs_from_machine: typeof parsed.digest === "string" ? parsed.digest !== selfSha : null,
  };
}

function writeKit(repoPath, version = selfVersion, digest = selfSha) {
  mkdirSync(dirname(kitJsonPath(repoPath)), { recursive: true });
  const kit = {
    version,
    digest,
    capabilities: ["afdesk/1", "afdesk/2"],
  };
  writeFileSync(kitJsonPath(repoPath), `${JSON.stringify(kit, null, 2)}\n`);
  return kit;
}

function computeRepoBoard(repoPath, stateRoot, projectId) {
  const controlRecs = readJsonl(repoControlPath(repoPath));
  const globalHold = readGlobalHold(stateRoot);
  let hold = null;
  let holdGen = 0;
  const requests = new Map();
  const hostClaims = new Map();

  for (const r of controlRecs) {
    if (r.type === "hold.set") {
      holdGen += 1;
      hold = { gen: holdGen, mode: r.mode, scope: "repo" };
    } else if (r.type === "hold.cleared") {
      hold = null;
    } else if (r.type === "start.requested") {
      requests.set(r.request_id, {
        request_id: r.request_id,
        origin: r.origin,
        run: r.run ?? null,
        title: r.title ?? null,
        provider: r.provider ?? null,
        host: r.host ?? null,
        state: r.run ? "started" : "queued",
        cleanup: { pending: [], recovery: [] },
        start_args: r.start_args ?? [],
        exec_args: Array.isArray(r.exec_args) ? r.exec_args : [],
      });
    } else if (r.type === "start.cancelled") {
      const req = requests.get(r.request_id);
      if (req) {
        req.state = "cancelled";
        if (r.refused) req.refused = r.refused;
      }
    } else if (r.type === "host.claimed") {
      hostClaims.set(r.origin, r.host);
    }
  }

  const runsDir = join(repoAfDir(repoPath), "runs");
  const runIds = existsSync(runsDir) ? readdirSync(runsDir).sort() : [];
  const runs = [];
  const runMap = new Map();

  for (const runId of runIds) {
    const recs = readJsonl(runLedgerPath(repoPath, runId));
    if (recs.length === 0) continue;
    const genesis = recs[0];
    let desired = "live";
    let cardState = "IDLE";
    let attemptN = 1;
    let actions = [];
    let waitingOn = "none";

    if (genesis.composition === "needs-approval") {
      cardState = "NEEDS_YOU";
      waitingOn = "human";
      actions = [
        {
          op: "approve",
          label: "Approve",
          argv: ["continue", "--run", runId, "--approve", "--worktree", genesis.worktree],
        },
      ];
    }

    for (const rec of recs.slice(1)) {
      if (rec.type === "approval.requested") {
        cardState = "NEEDS_YOU";
        waitingOn = "human";
        actions = [
          {
            op: "approve",
            label: "Approve",
            argv: ["continue", "--worktree", genesis.worktree, "--approve", "0".repeat(64)],
          },
        ];
      } else if (rec.type === "approval.recorded") {
        cardState = "IDLE";
        waitingOn = "none";
        actions = [];
      } else if (rec.type === "run.paused") {
        desired = "paused";
        cardState = "PAUSED";
        waitingOn = "none";
      } else if (rec.type === "run.resumed") {
        desired = "live";
        cardState = "IDLE";
        attemptN += 1;
      } else if (rec.type === "run.aborted") {
        desired = "aborted";
        cardState = "CANCELLED";
        actions = [];
        waitingOn = "none";
      } else if (rec.type === "run.done") {
        desired = "done";
        cardState = "READY_TO_MERGE";
        actions = [];
        waitingOn = "none";
      }
    }

    if ((hold || globalHold) && desired === "live") {
      desired = "held";
      cardState = "PAUSED";
    }

    const effectiveHost =
      (genesis.origin && hostClaims.get(genesis.origin)) ?? genesis.host ?? null;
    const runRow = {
      run: runId,
      desired,
      intent_pending: false,
      origin: genesis.origin ?? null,
      request_id: genesis.request_id ?? null,
      attempt: { task: "t1", n: attemptN },
      waiting_on: waitingOn,
      scope: { frozen: desired === "paused" || desired === "held", leaves: [] },
      cleanup: { pending: [], recovery: [] },
      lock: { held: false },
      card_state: cardState,
      host: effectiveHost,
      worktree: genesis.worktree,
      exec_args: Array.isArray(genesis.exec_args) ? genesis.exec_args : [],
      actions,
      waiting: {
        kind: waitingOn === "human" ? "human" : "none",
        since: 1700000000,
        retry_at: null,
        retries: 0,
        argv: null,
      },
    };
    runs.push(runRow);
    runMap.set(runId, { row: runRow, genesis });
  }

  const cardsByKey = new Map();
  for (const req of requests.values()) {
    const linked = req.run ? runMap.get(req.run) : undefined;
    const key = req.origin;
    cardsByKey.set(key, {
      key,
      origin: req.origin,
      title: req.title,
      provider: req.provider,
      host: hostClaims.get(req.origin) ?? req.host ?? null,
      request_id: req.request_id,
      run: req.run,
      card_state: linked
        ? linked.row.card_state
        : req.state === "cancelled"
          ? "CANCELLED"
          : "QUEUED",
    });
  }
  for (const { row, genesis } of runMap.values()) {
    const key = row.origin ?? `run:${row.run}`;
    if (!cardsByKey.has(key)) {
      cardsByKey.set(key, {
        key,
        origin: row.origin,
        title: genesis.title ?? row.run,
        provider: genesis.provider ?? "claude",
        host: row.host,
        request_id: row.request_id,
        run: row.run,
        card_state: row.card_state,
      });
    }
  }

  const kit = readKit(repoPath);
  const pinnedRoot = existsSync(projectJsonPath(repoPath))
    ? JSON.parse(readFileSync(projectJsonPath(repoPath), "utf8")).state_root
    : stateRoot;

  return {
    schema: "af-board/1",
    self: {
      exe: selfExe,
      sha256: kit.digest ?? selfSha,
      version: kit.version ?? selfVersion,
    },
    project: {
      id: projectId,
      path: repoPath,
      registered: listRegisteredProjects(stateRoot).some((p) => p.id === projectId),
      state_root: pinnedRoot,
    },
    kit,
    control: { hold },
    scope: { grade: "A", root: "/sys/fs/cgroup/afdesk" },
    runs,
    requests: Array.from(requests.values()).filter((r) => r.state !== "started"),
    prs: [],
    cards: Array.from(cardsByKey.values()).sort((a, b) => a.key.localeCompare(b.key)),
    roles: [],
    capacity: {
      max_live_runs: 2,
      counted: runs.filter((r) => r.desired === "live" || r.desired === "paused").length,
    },
  };
}

function hasUnfinishedRuns(repoPath, stateRoot, projectId) {
  const board = computeRepoBoard(repoPath, stateRoot, projectId);
  const liveRun = board.runs.some((r) => r.desired !== "aborted" && r.desired !== "done");
  const queuedReq = board.requests.some((r) => r.state === "queued");
  return liveRun || queuedReq;
}

function ensureRegistered(repoPath, stateRoot, auto) {
  const canon = realpathSync(repoPath);
  const id = projectIdForPath(canon);
  const existing = listRegisteredProjects(stateRoot);
  if (!existing.some((p) => p.id === id)) {
    appendJsonl(globalControlPath(stateRoot), {
      type: "project.added",
      id,
      path: canon,
      auto,
      ...actorForCurrentCall(),
    });
  }
  mkdirSync(repoAfDir(canon), { recursive: true });
  if (!existsSync(projectJsonPath(canon))) {
    writeFileSync(
      projectJsonPath(canon),
      `${JSON.stringify({ id, path: canon, state_root: stateRoot }, null, 2)}\n`,
    );
  }
  return { id, path: canon };
}

function ensureKitOnRegisterOrStart(repoPath, stateRoot, projectId) {
  const kit = readKit(repoPath);
  if (kit.version === null) {
    const installed = writeKit(repoPath);
    return { action: "installed", ...installed };
  }
  const hasM1Cap = kit.capabilities.includes("afdesk/1");
  if (!hasM1Cap) {
    if (hasUnfinishedRuns(repoPath, stateRoot, projectId)) {
      fail(JSON.stringify({ code: "kit_upgrade_blocked", project: projectId }), 78);
    }
    const upgraded = writeKit(repoPath);
    return { action: "upgraded", ...upgraded };
  }
  return { action: "current", ...kit };
}

function parseArgs(rawArgs) {
  const flags = {};
  const positional = [];
  for (let i = 0; i < rawArgs.length; i += 1) {
    const arg = rawArgs[i];
    if (arg === "--") {
      positional.push(...rawArgs.slice(i + 1));
      break;
    }
    if (arg.startsWith("--")) {
      const name = arg.slice(2);
      const next = rawArgs[i + 1];
      if (
        [
          "all",
          "board",
          "watch",
          "events",
          "json",
          "pause",
          "cancel",
          "clear",
          "complete",
          "end-workers",
          "allow-dirty",
          "no-approval",
          "managed",
        ].includes(name)
      ) {
        flags[name] = true;
      } else if (next !== undefined && (!next.startsWith("--") || name === "exec-arg")) {
        if (flags[name] === undefined) flags[name] = next;
        else if (Array.isArray(flags[name])) flags[name].push(next);
        else flags[name] = [flags[name], next];
        i += 1;
      } else {
        flags[name] = true;
      }
    } else {
      positional.push(arg);
    }
  }
  return { flags, positional };
}

function resolveTargetRepo(flags, stateRoot) {
  if (typeof flags.project === "string" && flags.project.length > 0) {
    const projects = listRegisteredProjects(stateRoot);
    const byId = projects.find((p) => p.id === flags.project);
    if (byId) return byId.path;
    const resolved = resolve(flags.project);
    if (existsSync(resolved)) return realpathSync(resolved);
    fail(`unknown project: ${flags.project}`, 2);
  }
  return realpathSync(process.cwd());
}

const raw = process.argv.slice(2);
const verb = raw[0];
const { resolved: stateRoot, source: stateSource } = getStateRoot();

if (verb === "state-root") {
  process.stdout.write(`${JSON.stringify({ resolved: stateRoot, source: stateSource })}\n`);
  process.exit(0);
}

if (verb === "host" && raw[1] === "id") {
  const hostFile = join(stateRoot, "host-id");
  if (!existsSync(hostFile)) {
    mkdirSync(stateRoot, { recursive: true });
    writeFileSync(hostFile, "01900000-0000-7000-8000-000000000001\n");
  }
  process.stdout.write(`${readFileSync(hostFile, "utf8").trim()}\n`);
  process.exit(0);
}

if (verb === "host" && raw[1] === "claim") {
  const { flags } = parseArgs(raw.slice(2));
  const repo = resolveTargetRepo(flags, stateRoot);
  const hostFile = join(stateRoot, "host-id");
  const hostId = existsSync(hostFile)
    ? readFileSync(hostFile, "utf8").trim()
    : "01900000-0000-7000-8000-000000000001";
  appendJsonl(repoControlPath(repo), {
    type: "host.claimed",
    origin: flags.origin,
    host: hostId,
    ...actorForCurrentCall(),
  });
  process.stdout.write(`${JSON.stringify({ claimed: flags.origin, host: hostId })}\n`);
  process.exit(0);
}

if (verb === "project") {
  const sub = raw[1];
  const { positional } = parseArgs(raw.slice(2));
  if (sub === "add") {
    mkdirSync(stateRoot, { recursive: true });
    const targetPath = realpathSync(resolve(positional[0] || process.cwd()));
    const id = projectIdForPath(targetPath);
    const alreadyRegistered = listRegisteredProjects(stateRoot).some((p) => p.id === id);
    const kitResult = ensureKitOnRegisterOrStart(targetPath, stateRoot, id);
    ensureRegistered(targetPath, stateRoot, false);
    process.stdout.write(
      `${JSON.stringify({ project: { id, path: targetPath }, added: !alreadyRegistered, kit: kitResult })}\n`,
    );
    process.exit(0);
  }
  if (sub === "list") {
    const projects = listRegisteredProjects(stateRoot).map((p) => ({
      id: p.id,
      path: p.path,
      kit: readKit(p.path),
    }));
    process.stdout.write(`${JSON.stringify({ projects })}\n`);
    process.exit(0);
  }
  if (sub === "remove") {
    const id = positional[0];
    const projects = listRegisteredProjects(stateRoot);
    const found = projects.find((p) => p.id === id);
    if (!found) fail(`project not found: ${id}`, 2);
    if (hasUnfinishedRuns(found.path, stateRoot, found.id)) {
      fail("project_busy", 2);
    }
    appendJsonl(globalControlPath(stateRoot), {
      type: "project.removed",
      id: found.id,
      ...actorForCurrentCall(),
    });
    process.stdout.write(`${JSON.stringify({ removed: found.id })}\n`);
    process.exit(0);
  }
  fail(`unknown project subcommand: ${sub}`, 2);
}

if (verb === "install") {
  const { flags } = parseArgs(raw.slice(1));
  const repo = resolveTargetRepo(flags, stateRoot);
  const id = projectIdForPath(repo);
  if (hasUnfinishedRuns(repo, stateRoot, id)) {
    fail(JSON.stringify({ code: "kit_upgrade_blocked", project: id }), 78);
  }
  const installed = writeKit(repo);
  process.stdout.write(
    `${JSON.stringify({ project: id, kit: { action: "upgraded", ...installed } })}\n`,
  );
  process.exit(0);
}

if (verb === "status") {
  const { flags } = parseArgs(raw.slice(1));
  if (flags.watch) {
    setInterval(() => {}, 60_000);
    process.on("SIGTERM", () => process.exit(0));
    process.on("SIGINT", () => process.exit(0));
  } else if (flags.all && flags.board) {
    const projects = listRegisteredProjects(stateRoot).map((p) => {
      const board = computeRepoBoard(p.path, stateRoot, p.id);
      return { id: p.id, path: p.path, kit: board.kit, board };
    });
    process.stdout.write(
      `${JSON.stringify({ schema: "af-board/1", state_root: stateRoot, projects, global: { hold: readGlobalHold(stateRoot), roles: [] } })}\n`,
    );
    process.exit(0);
  } else if (flags.board) {
    const repo = resolveTargetRepo(flags, stateRoot);
    const id = projectIdForPath(repo);
    const board = computeRepoBoard(repo, stateRoot, id);
    process.stdout.write(`${JSON.stringify(board)}\n`);
    process.exit(0);
  } else {
    process.stdout.write('{"ok":true}\n');
    process.exit(0);
  }
}

if (verb === "doctor") {
  const { flags } = parseArgs(raw.slice(1));
  const projects = flags.all
    ? listRegisteredProjects(stateRoot).map((p) => ({
        id: p.id,
        path: p.path,
        kit: readKit(p.path),
      }))
    : [];
  process.stdout.write(
    `${JSON.stringify({
      self: { exe: selfExe, sha256: selfSha, version: selfVersion },
      state_root: stateRoot,
      doctor: {
        scope: { grade: "A", containment: "landlock", root: "/sys/fs/cgroup/afdesk" },
        recovery: { timer: true },
      },
      projects,
    })}\n`,
  );
  process.exit(0);
}

if (verb === "start") {
  mkdirSync(stateRoot, { recursive: true });
  const { flags, positional } = parseArgs(raw.slice(1));
  const repo = resolveTargetRepo(flags, stateRoot);
  const id = projectIdForPath(repo);
  const kitCheck = ensureKitOnRegisterOrStart(repo, stateRoot, id);
  if (kitCheck.action === "installed") {
    process.stderr.write(`kit installed (${kitCheck.version})\n`);
  }
  ensureRegistered(repo, stateRoot, true);

  const boardBefore = computeRepoBoard(repo, stateRoot, id);
  if (boardBefore.control.hold || readGlobalHold(stateRoot)) {
    fail("on_hold", 2);
  }

  const runsDir = join(repoAfDir(repo), "runs");
  const existingRuns = existsSync(runsDir) ? readdirSync(runsDir).sort() : [];
  const runId = nextRunId(existingRuns.length);
  const worktree = join(repoAfDir(repo), "worktrees", runId);
  mkdirSync(worktree, { recursive: true });

  const requestId = typeof flags["request-id"] === "string" ? flags["request-id"] : null;
  const origin = typeof flags.origin === "string" ? flags.origin : null;
  const host = typeof flags.host === "string" ? flags.host : null;
  const title = typeof flags.title === "string" ? flags.title : positional[0] || runId;
  const provider = typeof flags.provider === "string" ? flags.provider : "claude";
  const composition = typeof flags.composition === "string" ? flags.composition : "core-stage1";
  const task = positional[0] || title;
  const rawExecArgs = flags["exec-arg"];
  const execArgs = Array.isArray(rawExecArgs)
    ? rawExecArgs
    : typeof rawExecArgs === "string"
      ? [rawExecArgs]
      : [];

  if (requestId && origin) {
    appendJsonl(repoControlPath(repo), {
      type: "start.requested",
      request_id: requestId,
      origin,
      run: runId,
      title,
      provider,
      host,
      exec_args: execArgs,
      ...actorForCurrentCall(),
    });
  }

  appendJsonl(runLedgerPath(repo, runId), {
    type: "run.genesis",
    run: runId,
    request_id: requestId,
    origin,
    title,
    provider,
    host,
    composition,
    task,
    worktree,
    exec_args: execArgs,
    ...actorForCurrentCall(),
  });

  if (requestId) {
    process.stdout.write(`${JSON.stringify({ requested: requestId, origin, run: runId })}\n`);
  } else {
    process.stdout.write(`${JSON.stringify({ run: runId, worktree })}\n`);
  }
  process.exit(0);
}

if (verb === "abort") {
  const { flags } = parseArgs(raw.slice(1));
  const repo = resolveTargetRepo(flags, stateRoot);
  const id = projectIdForPath(repo);
  const board = computeRepoBoard(repo, stateRoot, id);
  let targetRun = null;
  if (typeof flags.run === "string") {
    targetRun = board.runs.find((r) => r.run === flags.run);
  } else if (typeof flags.origin === "string") {
    targetRun = [...board.runs].reverse().find((r) => r.origin === flags.origin);
  }
  if (!targetRun) fail("run not found", 2);
  appendJsonl(runLedgerPath(repo, targetRun.run), {
    type: "run.aborted",
    run: targetRun.run,
    cause: "abort",
    ...actorForCurrentCall(),
  });
  if (targetRun.request_id) {
    appendJsonl(repoControlPath(repo), {
      type: "start.cancelled",
      request_id: targetRun.request_id,
      origin: targetRun.origin,
      ...actorForCurrentCall(),
    });
  }
  process.stdout.write(`${JSON.stringify({ aborted: targetRun.run })}\n`);
  process.exit(0);
}

if (verb === "pause") {
  const { flags } = parseArgs(raw.slice(1));
  const repo = resolveTargetRepo(flags, stateRoot);
  if (typeof flags.run !== "string") fail("--run required", 2);
  appendJsonl(runLedgerPath(repo, flags.run), {
    type: "run.paused",
    run: flags.run,
    ...actorForCurrentCall(),
  });
  process.stdout.write(`${JSON.stringify({ paused: flags.run })}\n`);
  process.exit(0);
}

if (verb === "resume") {
  const { flags } = parseArgs(raw.slice(1));
  const repo = resolveTargetRepo(flags, stateRoot);
  if (typeof flags.run !== "string") fail("--run required", 2);
  appendJsonl(runLedgerPath(repo, flags.run), {
    type: "run.resumed",
    run: flags.run,
    ...actorForCurrentCall(),
  });
  process.stdout.write(`${JSON.stringify({ resumed: flags.run })}\n`);
  process.exit(0);
}

if (verb === "hold") {
  const { flags } = parseArgs(raw.slice(1));
  if (flags.global) {
    mkdirSync(stateRoot, { recursive: true });
    if (flags.clear) {
      appendJsonl(globalControlPath(stateRoot), {
        type: "hold.cleared",
        ...actorForCurrentCall(),
      });
      process.stdout.write('{"hold":null}\n');
      process.exit(0);
    }
    const mode = flags.cancel ? "cancel" : "pause";
    const nextGen = readGlobalHoldState(stateRoot).lastGen + 1;
    appendJsonl(globalControlPath(stateRoot), {
      type: "hold.set",
      gen: nextGen,
      mode,
      scope: "global",
      ...actorForCurrentCall(),
    });
    if (mode === "cancel") {
      for (const proj of listRegisteredProjects(stateRoot)) {
        const board = computeRepoBoard(proj.path, stateRoot, proj.id);
        for (const r of board.runs) {
          if (r.desired !== "aborted" && r.desired !== "done") {
            appendJsonl(runLedgerPath(proj.path, r.run), {
              type: "run.aborted",
              run: r.run,
              cause: "hold",
              ...actorForCurrentCall(),
            });
          }
        }
      }
    }
    appendJsonl(globalControlPath(stateRoot), {
      type: "hold.drained",
      gen: nextGen,
      ...actorForCurrentCall(),
    });
    process.stdout.write(
      `${JSON.stringify({ hold: { gen: nextGen, mode, scope: "global", drained: true } })}\n`,
    );
    process.exit(0);
  }
  const repo = resolveTargetRepo(flags, stateRoot);
  if (flags.clear) {
    appendJsonl(repoControlPath(repo), {
      type: "hold.cleared",
      ...actorForCurrentCall(),
    });
    process.stdout.write('{"hold":null}\n');
    process.exit(0);
  }
  const mode = flags.cancel ? "cancel" : "pause";
  appendJsonl(repoControlPath(repo), {
    type: "hold.set",
    mode,
    ...actorForCurrentCall(),
  });
  if (mode === "cancel") {
    const id = projectIdForPath(repo);
    const board = computeRepoBoard(repo, stateRoot, id);
    for (const r of board.runs) {
      if (r.desired !== "aborted" && r.desired !== "done") {
        appendJsonl(runLedgerPath(repo, r.run), {
          type: "run.aborted",
          run: r.run,
          cause: "hold",
          ...actorForCurrentCall(),
        });
      }
    }
  }
  process.stdout.write(`${JSON.stringify({ hold: { mode } })}\n`);
  process.exit(0);
}

if (verb === "continue") {
  const { flags } = parseArgs(raw.slice(1));
  const repo = resolveTargetRepo(flags, stateRoot);
  let targetRun = typeof flags.run === "string" ? flags.run : null;
  if (!targetRun && typeof flags.worktree === "string") {
    const board = computeRepoBoard(repo, stateRoot, projectIdForPath(repo));
    targetRun = board.runs.find((r) => r.worktree === flags.worktree)?.run ?? null;
  }
  if (!targetRun) fail("--run or --worktree required", 2);
  if (flags.approve) {
    appendJsonl(runLedgerPath(repo, targetRun), {
      type: "approval.recorded",
      run: targetRun,
      ...actorForCurrentCall(),
    });
    process.stdout.write(`${JSON.stringify({ approved: targetRun })}\n`);
    process.exit(0);
  }
  const readmePath = join(repo, "README.md");
  const recs = readJsonl(runLedgerPath(repo, targetRun));
  const alreadyApproved = recs.some((r) => r.type === "approval.recorded");
  if (
    !alreadyApproved &&
    existsSync(readmePath) &&
    readFileSync(readmePath, "utf8").includes("drift")
  ) {
    if (!recs.some((r) => r.type === "approval.requested")) {
      appendJsonl(runLedgerPath(repo, targetRun), {
        type: "approval.requested",
        run: targetRun,
        ...actorForCurrentCall(),
      });
    }
    fail("approval required", 2);
  }
  appendJsonl(runLedgerPath(repo, targetRun), {
    type: "run.done",
    run: targetRun,
    ...actorForCurrentCall(),
  });
  process.stdout.write(`${JSON.stringify({ done: targetRun })}\n`);
  process.exit(0);
}

if (verb === "reconcile") {
  process.stdout.write('{"reconciled":true}\n');
  process.exit(0);
}

if (verb === "scope" && raw[1] === "init") {
  process.stdout.write('{"grade":"A","root":"/sys/fs/cgroup/afdesk","schema":1}\n');
  process.exit(0);
}

if (verb === "tools" && raw[1] === "resolve") {
  const { flags } = parseArgs(raw.slice(2));
  const lockPath = join(stateRoot, "tools.lock.json");
  const existing = existsSync(lockPath)
    ? JSON.parse(readFileSync(lockPath, "utf8"))
    : { schema: 1 };
  const providers = { ...(existing.providers ?? {}) };
  for (const name of ["claude", "codex"]) {
    if (typeof flags[name] === "string" && flags[name].length > 0) {
      const target = realpathSync(flags[name]);
      providers[name] = {
        path: target,
        sha256: createHash("sha256").update(readFileSync(target)).digest("hex"),
      };
    }
  }
  const updated = {
    ...existing,
    schema: 1,
    providers,
  };
  mkdirSync(stateRoot, { recursive: true });
  writeFileSync(lockPath, JSON.stringify(updated, null, 2));
  process.stdout.write(`${JSON.stringify(updated)}\n`);
  process.exit(0);
}

if (verb === "work") {
  const { flags } = parseArgs(raw.slice(1));
  const repo = resolveTargetRepo(flags, stateRoot);
  if (typeof flags.run !== "string") fail("--run required", 2);
  const recs = readJsonl(runLedgerPath(repo, flags.run));
  if (recs.length === 0) fail("run not found", 2);
  const genesis = recs[0];
  const board = computeRepoBoard(repo, stateRoot, projectIdForPath(repo));
  const row = board.runs.find((r) => r.run === flags.run);
  if (row?.desired !== "live") fail("run_not_live", 2);
  const lockPath = join(stateRoot, "tools.lock.json");
  const lock = existsSync(lockPath) ? JSON.parse(readFileSync(lockPath, "utf8")) : {};
  const providerName = genesis.provider || "claude";
  const providerExe = lock.providers?.[providerName]?.path || providerName;
  const execArgs = Array.isArray(genesis.exec_args) ? genesis.exec_args : [];
  const child = spawnSync(providerExe, execArgs, {
    cwd: genesis.worktree,
    stdio: "inherit",
    env: process.env,
  });
  process.exit(child.status ?? 1);
}

if (verb === "scope" && raw[1] === "exec") {
  const dash = raw.indexOf("--");
  const flagSlice = dash >= 0 ? raw.slice(2, dash) : raw.slice(2);
  const childCmd = dash >= 0 ? raw.slice(dash + 1) : [];
  const { flags } = parseArgs(flagSlice);
  const statusFile = typeof flags["status-file"] === "string" ? flags["status-file"] : null;
  const runId = typeof flags.run === "string" ? flags.run : null;
  const lockPath = join(stateRoot, "tools.lock.json");
  let pinnedPath = process.env.PATH || "";
  if (existsSync(lockPath)) {
    const lock = JSON.parse(readFileSync(lockPath, "utf8"));
    if (typeof lock.path_env === "string" && lock.path_env.length > 0) {
      pinnedPath = `${dirname(selfExe)}:${lock.path_env}`;
    }
  }
  if (runId) {
    const cwdRepo = resolveTargetRepo(flags, stateRoot);
    const candidates = existsSync(repoAfDir(cwdRepo))
      ? [{ id: projectIdForPath(cwdRepo), path: cwdRepo }]
      : listRegisteredProjects(stateRoot);
    for (const p of candidates) {
      const board = computeRepoBoard(p.path, stateRoot, p.id);
      const found = board.runs.find((r) => r.run === runId);
      if (found && found.desired !== "live") {
        if (statusFile) {
          writeFileSync(
            statusFile,
            JSON.stringify({
              scope: "refused",
              code: found.desired === "held" ? "on_hold" : "run_not_live",
            }),
          );
        }
        process.exit(2);
      }
    }
  }
  if (statusFile) {
    writeFileSync(
      statusFile,
      JSON.stringify({ scope: "admitted", run: runId, leaf: "worker-1", pid: process.pid }),
    );
  }
  if (childCmd.length === 0) process.exit(0);
  const child = spawnSync(childCmd[0], childCmd.slice(1), {
    stdio: "inherit",
    env: { ...process.env, PATH: pinnedPath },
  });
  process.exit(child.status ?? 1);
}

fail(`unsupported af verb: ${verb}`, 2);
