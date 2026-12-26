import { execFileSync } from "node:child_process";
import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  watch,
  writeFileSync,
} from "node:fs";
import { basename, join } from "node:path";
import { isDeepStrictEqual } from "node:util";

const [, , fallbackRoot, command, ...args] = process.argv;
const stateRoot = process.env.AGENT_FLOW_STATE_ROOT || fallbackRoot;
const boardFile = join(stateRoot, "board.json");
const eventsFile = join(stateRoot, "events.log");
const hostId = process.env.AF_STUB_HOST_ID ?? "e2e-host-id";
const kitVersion = "0.2.0";

function flag(name) {
  const index = args.indexOf(name);
  return index === -1 ? undefined : args[index + 1];
}

function required(value, name) {
  if (!value) throw new Error(`${command}: missing ${name}`);
  return value;
}

function output(payload) {
  process.stdout.write(`${JSON.stringify(payload)}\n`);
}

function readBoard() {
  return existsSync(boardFile)
    ? JSON.parse(readFileSync(boardFile, "utf8"))
    : { schema: "af-board/1", host: hostId, projects: [] };
}

function writeBoard(board) {
  const tempFile = `${boardFile}.${process.pid}`;
  writeFileSync(tempFile, JSON.stringify(board));
  renameSync(tempFile, boardFile);
  appendFileSync(eventsFile, `${JSON.stringify({ event: "board", command })}\n`);
}

function watchBoard() {
  let offset = readFileSync(eventsFile).length;
  const emitNewEvents = () => {
    const events = readFileSync(eventsFile);
    if (offset > events.length) offset = 0;
    process.stdout.write(events.subarray(offset));
    offset = events.length;
  };
  watch(eventsFile, emitNewEvents);
  output({ event: "ready" });
  emitNewEvents();
}

function targetProject(board) {
  const target = flag("--project") ?? process.cwd();
  return required(
    board.projects.find((project) => project.id === target || project.path === target),
    `project ${target}`,
  );
}

function merge(project, run) {
  const pr = required(
    project.board.prs?.find((row) => row.run === run),
    "pull request",
  );
  const expected = required(flag("--expect"), "--expect");
  const github = JSON.parse(readFileSync(join(stateRoot, "github-pr.json"), "utf8"));
  if (github.head !== expected) {
    process.stderr.write("af: sha_mismatch: the PR head is not the confirmed commit\n");
    process.exit(2);
  }
  if (!github.confirmed) {
    process.stderr.write("af: merge_unconfirmed: could not confirm the merge\n");
    process.exit(4);
  }
  pr.merged = true;
}

function registerProject(board, projectPath) {
  const existing = board.projects.find((project) => project.path === projectPath);
  if (existing) return existing;
  const project = {
    id: projectPath === "/repo" ? "proj-c13" : `proj-${basename(projectPath)}`,
    path: projectPath,
    kit: { version: kitVersion, capabilities: [], differs_from_machine: false },
    board: { cards: [], runs: [] },
  };
  board.projects.push(project);
  return project;
}

function start(board) {
  const project = targetProject(board);
  if (board.global?.hold || project.board.control?.hold)
    throw new Error("start: project is on hold");
  const requestId = flag("--request-id") ?? null;
  if (requestId !== null && !/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(requestId)) {
    process.stderr.write("invalid_request_id\n");
    process.exit(2);
  }
  const origin = flag("--origin") ?? null;
  const swarmConfigFile = join(stateRoot, "swarm-stub-config.json");
  const swarmConfig = existsSync(swarmConfigFile)
    ? JSON.parse(readFileSync(swarmConfigFile, "utf8"))
    : null;
  if (swarmConfig && Array.isArray(swarmConfig.failStartCalls)) {
    const callsFile = join(stateRoot, "af-calls.jsonl");
    const startCount = existsSync(callsFile)
      ? readFileSync(callsFile, "utf8")
          .split("\n")
          .filter((line) => line && JSON.parse(line).cmd === "start").length
      : 1;
    if (swarmConfig.failStartCalls.includes(startCount)) {
      if (swarmConfig.recordQueuedOnFail) {
        project.board.requests ??= [];
        project.board.requests.push({
          request_id: requestId,
          origin,
          state: "queued",
          run: null,
          refused: null,
        });
        writeBoard(board);
      }
      process.stderr.write("simulated_disconnect_on_start\n");
      process.exit(1);
    }
  }
  const previous = requestId && project.board.runs.find((row) => row.request_id === requestId);
  if (previous) {
    output({ requested: requestId, origin, run: previous.run });
    return;
  }

  const sequence = board.projects.reduce((count, item) => count + item.board.runs.length, 1);
  const run = origin
    ? `0190a1b2-c3d4-7e5f-8a9b-${String(sequence).padStart(12, "0")}`
    : project.board.runs.some((row) => row.run === "orphan-term")
      ? `orphan-term-${sequence}`
      : "orphan-term";
  const title = flag("--title") ?? args.at(-1);
  const provider = flag("--provider") ?? "claude";
  const host = flag("--host") ?? "host-1";
  const card = {
    key: origin ?? `run:${run}`,
    origin,
    title,
    provider,
    host,
    request_id: requestId,
    run,
    card_state: "WORKING",
  };
  project.board.cards = project.board.cards.filter((row) => row.key !== card.key);
  project.board.cards.push(card);
  let worktree = join(project.path, "wt", run);
  if (swarmConfig?.realWorktrees) {
    const wtRoot = join(stateRoot, "wt");
    mkdirSync(wtRoot, { recursive: true });
    worktree = join(wtRoot, run);
    if (!existsSync(worktree)) {
      execFileSync("git", ["-C", project.path, "worktree", "add", "--detach", worktree, "HEAD"], {
        stdio: "ignore",
      });
    }
  }
  project.board.runs.push({
    ...card,
    desired: "live",
    intent_pending: false,
    attempt: { task: origin ? "flow-task" : "term-task", n: 1 },
    waiting: { kind: "none" },
    waiting_on: "none",
    scope: {
      frozen: false,
      leaves: [{ leaf: `leaf-${run}`, members: 1, supervisor_alive: true }],
    },
    cleanup: { pending: origin ? [] : ["stale-dir"], recovery: [] },
    lock: { held: true, pid: origin ? 1234 : 9999, verb: origin ? "start" : "terminal" },
    worktree,
  });
  writeBoard(board);
  output(requestId ? { requested: requestId, origin, run } : { run });
}

function transition(project, run, desired, cardState) {
  run.desired = desired;
  run.card_state = cardState;
  const card = project.board.cards.find((row) => row.run === run.run);
  if (card) card.card_state = cardState;
  if (cardState !== "WORKING") {
    run.scope = { frozen: false, leaves: [] };
    run.lock = { held: false };
  }
}

function targetRun(project) {
  const runId = flag("--run");
  const origin = flag("--origin");
  const worktree = flag("--worktree");
  return required(
    project.board.runs.find(
      (row) =>
        row.run === runId ||
        (origin && row.origin === origin) ||
        (worktree && row.worktree === worktree),
    ),
    `run ${runId ?? origin ?? worktree}`,
  );
}

function abort(project) {
  const grade = project.board.scope?.grade ?? process.env.AF_STUB_GRADE ?? "A";
  const bestEffort = grade === "C" || grade === "D" ? { guarantee: "best_effort" } : {};
  const requestId = flag("--request");
  const origin = flag("--origin");
  const request = requestId
    ? project.board.requests?.find((row) => row.request_id === requestId)
    : origin
      ? project.board.requests?.findLast((row) => row.origin === origin)
      : undefined;
  const run = request
    ? project.board.runs.find((row) => row.run === request.run)
    : targetRun(project);
  if (request && !run) {
    request.state = "cancelled";
    const card = project.board.cards.find((row) => row.request_id === request.request_id);
    if (card) card.card_state = "CANCELLED";
    return { ok: true, accepted: true, ...bestEffort };
  }
  transition(project, run, "aborted", run.cleanup.pending.length > 0 ? "ABORTING" : "CANCELLED");
  return { ok: true, accepted: true, ...bestEffort };
}

function hold(project) {
  const previous = project.board.control?.hold;
  if (command === "unhold" || args.includes("--clear")) {
    project.board.control = { ...project.board.control, hold: null };
    for (const run of project.board.runs) {
      if (run.desired === "held") transition(project, run, "live", "IDLE");
    }
    return;
  }
  const mode = args.includes("--cancel") ? "cancel" : args.includes("--pause") ? "pause" : null;
  required(mode, "hold mode");
  project.board.control = {
    ...project.board.control,
    hold: { gen: (previous?.gen ?? 0) + 1, mode, scope: "repo" },
  };
  for (const run of project.board.runs) {
    if (mode === "cancel" && ["live", "paused", "held"].includes(run.desired)) {
      transition(
        project,
        run,
        "aborted",
        run.cleanup.pending.length > 0 ? "ABORTING" : "CANCELLED",
      );
    } else if (mode === "pause" && run.desired === "live") {
      transition(project, run, "held", "PAUSED");
    }
  }
}

function resolveAction(project, op) {
  const run = targetRun(project);
  const argv = [command, ...args];
  const action = required(
    run.actions?.find(
      (entry) =>
        entry.op === op &&
        (op === "decide"
          ? entry.choices.some((choice) => isDeepStrictEqual(choice.argv, argv))
          : isDeepStrictEqual(entry.argv, argv)),
    ),
    `open ${op} action`,
  );
  run.actions = run.actions.filter((entry) => entry !== action);
  if (run.actions.length === 0) {
    run.waiting_on = "none";
    transition(project, run, "live", "IDLE");
  }
}

function reconcile(project, run) {
  run.cleanup.pending = [];
  run.cleanup.recovery = [];
  if (run.desired === "aborted") transition(project, run, "aborted", "CANCELLED");
}

function applyGlobalHold(board) {
  const previous = board.global?.hold;
  if (command === "unhold" || args.includes("--clear")) {
    board.global = { ...board.global, hold: null };
    for (const project of board.projects) {
      if (project.board.control?.hold?.scope === "repo") continue;
      for (const run of project.board.runs) {
        if (run.desired === "held") transition(project, run, "live", "IDLE");
      }
    }
    return;
  }
  const mode = args.includes("--cancel") ? "cancel" : args.includes("--pause") ? "pause" : null;
  required(mode, "global hold mode");
  board.global = {
    ...board.global,
    hold: { gen: (previous?.gen ?? 0) + 1, mode, scope: "global", drained: true },
  };
  for (const project of board.projects) {
    for (const run of project.board.runs) {
      if (mode === "cancel" && ["live", "paused", "held"].includes(run.desired)) {
        transition(
          project,
          run,
          "aborted",
          run.cleanup.pending.length > 0 ? "ABORTING" : "CANCELLED",
        );
      } else if (mode === "pause" && run.desired === "live") {
        transition(project, run, "held", "PAUSED");
      }
    }
  }
}

function applyCommand(board) {
  if (command === "hold" && args.includes("--global")) {
    applyGlobalHold(board);
    return { ok: true };
  }
  if (command === "project" && args[0] === "add") {
    const projectPath = required(args[1], "project path");
    const added = !board.projects.some((project) => project.path === projectPath);
    const project = registerProject(board, projectPath);
    return {
      project: { id: project.id, path: project.path },
      added,
      kit: { action: "current", version: kitVersion, capabilities: [] },
    };
  }
  if (command === "project" && args[0] === "remove") {
    board.projects = board.projects.filter((project) => project.id !== args[1]);
    return { ok: true };
  }

  const project = targetProject(board);
  switch (command) {
    case "abort":
      return abort(project);
    case "pause":
      transition(project, targetRun(project), "paused", "PAUSED");
      break;
    case "resume":
      transition(project, targetRun(project), "live", "IDLE");
      break;
    case "merge":
      merge(project, targetRun(project).run);
      break;
    case "hold":
    case "unhold":
      hold(project);
      break;
    case "install":
      project.kit = { ...project.kit, version: kitVersion, differs_from_machine: false };
      return { ok: true, kit: project.kit };
    case "decision":
      if (args[0] !== "answer") throw new Error(`Unsupported af decision command: ${args[0]}`);
      resolveAction(project, "decide");
      break;
    case "continue":
      if (!flag("--approve")) throw new Error("Missing --approve flag");
      resolveAction(project, "approve");
      break;
    case "reconcile":
      reconcile(project, targetRun(project));
      break;
    case "host":
      if (args[0] !== "claim") throw new Error(`Unsupported af host command: ${args[0]}`);
      required(
        project.board.cards.find((card) => card.origin === flag("--origin")),
        "card",
      ).host = hostId;
      break;
    default:
      throw new Error(`Unsupported af command: ${command}`);
  }
  return { ok: true };
}

function reviewStateFile() {
  return join(stateRoot, "review-policies.json");
}

function readReviewStore() {
  const file = reviewStateFile();
  return existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
}

function writeReviewStore(store) {
  const file = reviewStateFile();
  const tempFile = `${file}.${process.pid}`;
  writeFileSync(tempFile, JSON.stringify(store, null, 2));
  renameSync(tempFile, file);
}

function handleReviewCommand() {
  const sub = args[0];
  const projectKey = flag("--project") ?? process.cwd();
  const store = readReviewStore();
  const entry = store[projectKey] ?? {
    revision: "rev-1",
    floor: "cross_provider",
    runner_max_parallel: 3,
    policy: {
      revision: "rev-1",
      parallel: false,
      max_rounds: 3,
      slots: [
        {
          id: "slot-1",
          primary: {
            provider: "claude",
            account_id: "default",
            model: "claude-opus-4-6",
            effort: "high",
          },
          backups: [
            { provider: "codex", account_id: "default", model: "gpt-5.4", effort: "medium" },
          ],
        },
        {
          id: "slot-2",
          primary: { provider: "codex", account_id: "default", model: "gpt-5.4", effort: "high" },
          backups: [],
        },
      ],
    },
    units: [
      {
        provider: "claude",
        pinned: true,
        version: "2.1.300",
        launcher: "/usr/local/bin/claude",
        sandbox: true,
        credential: "host_session",
        accounts: [{ id: "default", label: "Claude Default" }],
        models: [
          {
            id: "claude-opus-4-6",
            label: "Claude Opus 4.6",
            efforts: ["low", "medium", "high"],
            defaultEffort: "high",
          },
          {
            id: "claude-sonnet-4-6",
            label: "Claude Sonnet 4.6",
            efforts: ["low", "medium", "high"],
            defaultEffort: "medium",
          },
        ],
      },
      {
        provider: "codex",
        pinned: true,
        version: "0.160.0",
        launcher: "/usr/local/bin/codex",
        sandbox: true,
        credential: "seeded_login",
        accounts: [{ id: "default", label: "Codex Default" }],
        models: [
          {
            id: "gpt-5.4",
            label: "GPT-5.4",
            efforts: ["low", "medium", "high"],
            defaultEffort: "high",
          },
        ],
      },
    ],
  };

  if (sub === "show") {
    output({
      profile: "default",
      backend: "sandbox",
      floor: entry.floor,
      runner_max_parallel: entry.runner_max_parallel,
      revision: entry.revision,
      policy: entry.policy,
      declared: {
        slots: entry.policy.slots.map((s) => ({
          provider: s.primary.provider,
          ...(s.primary.model ? { model: s.primary.model } : {}),
          ...(s.primary.effort ? { effort: s.primary.effort } : {}),
        })),
        max_parallel:
          entry.policy.parallel && entry.policy.slots.length > 1
            ? Math.min(entry.policy.slots.length, entry.runner_max_parallel)
            : 1,
      },
      units: entry.units,
    });
    return;
  }

  if (sub === "set" && args.includes("--policy-stdin")) {
    const rawStdin = readFileSync(0, "utf8").trim();
    appendFileSync(
      join(stateRoot, "af-review-invocations.jsonl"),
      `${JSON.stringify({ sub, project: projectKey, args, stdin: rawStdin })}\n`,
    );
    const incoming = JSON.parse(rawStdin);
    if (incoming.revision && incoming.revision !== entry.revision) {
      output({
        refused: "review_revision_conflict",
        message: `revision mismatch: expected ${entry.revision}, got ${incoming.revision}`,
      });
      process.exit(2);
    }
    const currentNum = Number.parseInt(String(entry.revision).replace(/^rev-/, ""), 10) || 1;
    const nextRev = `rev-${currentNum + 1}`;
    entry.revision = nextRev;
    entry.policy = {
      ...incoming,
      revision: nextRev,
    };
    store[projectKey] = entry;
    writeReviewStore(store);
    output({ ok: true, revision: nextRev });
    return;
  }

  if (sub === "floor") {
    const nextFloor = args.includes("--single") ? "single" : "cross_provider";
    entry.floor = nextFloor;
    store[projectKey] = entry;
    writeReviewStore(store);
    appendFileSync(
      join(stateRoot, "af-review-invocations.jsonl"),
      `${JSON.stringify({ sub, project: projectKey, args, floor: nextFloor })}\n`,
    );
    output({ ok: true, floor: nextFloor });
    return;
  }

  throw new Error(`Unsupported af review command: ${args.join(" ")}`);
}

appendFileSync(join(stateRoot, "af-calls.jsonl"), `${JSON.stringify({ cmd: command, args })}\n`);

if (command === "review") {
  handleReviewCommand();
} else if (command === "state-root") {
  process.stdout.write(`${stateRoot}\n`);
} else if (command === "cost" && existsSync(join(stateRoot, "cost.json"))) {
  const summary = JSON.parse(readFileSync(join(stateRoot, "cost.json"), "utf8"));
  output({ format: "af-cost/1", by: "run", groups: [], summary });
} else if (command === "host" && args[0] === "id") {
  process.stdout.write(`${hostId}\n`);
} else if (
  command === "status" &&
  args.includes("--watch") &&
  args.includes("--events") &&
  flag("--run")
) {
  const project = targetProject(readBoard());
  const run = targetRun(project);
  if (run.desired === "done") {
    output({
      schema: "af-events/1",
      trace_id: "0192f3a45b6c70008000000000000001",
      span_id: "bf31c492df405b0c",
      parent_span_id: null,
      name: "run.done",
      time: "2026-12-22T00:00:06Z",
      attributes: {
        "agent_flow.run_id": run.run,
        "agent_flow.seq": 6,
        "agent_flow.record.hash":
          "ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b",
        "agent_flow.actor.kind": "controller",
        "agent_flow.span.kind": "run",
      },
    });
  }
} else if (command === "status" && args.includes("--summary") && flag("--run")) {
  const holdVerifyFile = join(stateRoot, "hold-verify");
  while (existsSync(holdVerifyFile)) {
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 50);
  }
  const project = targetProject(readBoard());
  const run = targetRun(project);
  output({
    project: { id: project.id, path: project.path },
    run: run.run,
    summary: {
      run: run.run,
      sha: run.summary_sha ?? null,
      base_oid: run.summary_base_oid ?? null,
      verify: run.summary_verify ?? [],
    },
  });
} else if (command === "status" && args.includes("--watch")) {
  watchBoard();
} else if (command === "status" && args.includes("--board") && flag("--project")) {
  const project = targetProject(readBoard());
  const runId = flag("--run");
  output({
    schema: "af-board/1",
    project: { id: project.id, path: project.path },
    prs: [],
    requests: [],
    ...project.board,
    ...(runId ? { runs: project.board.runs.filter((row) => row.run === runId) } : {}),
  });
} else if (command === "status") {
  if (existsSync(boardFile)) output(readBoard());
  else process.exitCode = 1;
} else if (
  command === "doctor" &&
  (args.length === 0 || (args.length === 2 && args[0] === "--project" && args[1]))
) {
  const project = targetProject(readBoard());
  const grade = project.board.scope?.grade ?? process.env.AF_STUB_GRADE ?? "A";
  const isLimited = grade === "C" || grade === "D";
  output({
    doctor: {
      project: { id: project.id, registered: true },
      state_root: { resolved: stateRoot, mismatch: false },
      kit_version: kitVersion,
      installed: true,
      conformance: { schema: 1, hosts: [] },
      checks: [],
      summary: { warning: 0, info: 0 },
      warnings: [],
      scope: {
        grade,
        root: project.board.scope?.root ?? null,
        can_freeze: !isLimited,
        can_kill: !isLimited,
        lock_evidence: !isLimited,
        containment: isLimited ? "none" : "landlock",
      },
      recovery: { timer: false },
      self: { exe: process.execPath, sha256: "stub-digest", version: kitVersion },
      limits: [],
      pending_cleanup: [],
    },
  });
} else if (command === "decl" && args[0] === "check" && args[1] === "composition") {
  const yaml = readFileSync(required(args[2], "composition path"), "utf8");
  const approvals = [...yaml.matchAll(/min_approvals:\s*(\d+)/g)].map((match) => Number(match[1]));
  const errors = approvals.some((count) => count < 2)
    ? [{ code: "V10", message: "min_approvals must be at least 2" }]
    : [];
  const expanded = {
    nodes: [
      { name: "work", kind: "agent_step" },
      { name: "done", kind: "done", params: { disposition: "pr" } },
    ],
    edges: [],
  };
  output(errors.length === 0 ? { ok: true, expanded, errors } : { ok: false, errors });
  if (errors.length > 0) process.exitCode = 1;
} else if (command === "start") {
  start(readBoard());
} else if (command === "reconcile" && args.includes("--all") && flag("--timeout")) {
  const waiting = readBoard().projects.some((project) =>
    project.board.runs.some((run) => run.desired === "aborted" && run.cleanup.pending.length > 0),
  );
  output({ ok: true });
  process.exitCode = waiting ? 4 : 0;
} else if (command === "reconcile" && args.includes("--all")) {
  const board = readBoard();
  const projectFilter = flag("--project");
  const targets = projectFilter ? [targetProject(board)] : board.projects;
  let changed = false;
  for (const project of targets) {
    for (const run of project.board.runs) {
      if (run.desired !== "aborted" || run.cleanup.pending.length === 0) continue;
      reconcile(project, run);
      changed = true;
    }
  }
  if (changed) writeBoard(board);
  output({ ok: true });
} else {
  const board = readBoard();
  const result = applyCommand(board);
  writeBoard(board);
  output(result);
}
