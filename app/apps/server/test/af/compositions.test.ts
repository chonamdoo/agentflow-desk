import { createHash } from "node:crypto";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, sep } from "node:path";
import {
  AF_BUILTIN_COMPOSITION_IDS,
  AF_COMPOSITION_MAX_BYTES,
  AfCheckCompositionResponse,
  AfCompositionDetailResponse,
  AfCompositionListResponse,
  AfDeleteCompositionResponse,
  AfSaveCompositionResponse,
} from "@codeden/contracts";
import { Hono } from "hono";
import { afterEach, describe, expect, it } from "vitest";
import type { AfBoardKit } from "../../src/af/projection-types";
import type {
  AfCall,
  AfInvokeFn,
  AfResult,
  ProjectedProject,
  ProjectedRun,
  ProjectionReader,
} from "../../src/af/routes-table";
import { afCompositionsRoutes, type AfRouteDeps, afRoutes } from "../../src/routes/af";

const VALID_CUSTOM_YAML = [
  "id: two-phase",
  "version: 1",
  "kind: graph",
  "entry: spec",
  "nodes:",
  "  spec:       {kind: spec, phase: spec_pending}",
  "  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}",
  "  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}",
  "  verify:     {kind: verify, phase: verifying, scope: run}",
  "  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}",
  "  spec_check: {kind: spec_check, phase: verifying}",
  "  done:       {kind: done, disposition: pr}",
  "routes:",
  "  spec:       {baselined: plan}",
  "  plan:       {validated: work}",
  "  work:       {exited: verify}",
  "  verify:     {green: review, fail: work, error: '@blocked'}",
  "  review:     {approve: spec_check, request-changes: work}",
  "  spec_check: {met: done, unmet: plan}",
  "",
].join("\n");

const EXPANDED_SAMPLE = {
  entry: "spec",
  id: "two-phase",
  kind: "graph",
  loader_format: "1",
  version: 1,
  nodes: [
    { name: "spec", kind: "spec", phase: "spec_pending", scope: "run", collector: false, rounds_max: null, params: {} },
    { name: "work", kind: "agent_step", phase: "executing", scope: "run", collector: true, rounds_max: 2, params: { workspace: "integration", prompt_ref: "prompts/work.md" } },
    { name: "done", kind: "done", phase: null, scope: "run", collector: false, rounds_max: null, params: { disposition: "pr" } },
  ],
  edges: [
    { from: "spec", key: "baselined", to: "work", class: "forward", collector: null, generated: false },
    { from: "work", key: "exited", to: "done", class: "forward", collector: null, generated: false },
    { from: "done", key: "stale(spec)", to: "spec", class: "revision", collector: null, generated: true },
  ],
};

function sha256(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

const tempRoots: string[] = [];

function createTempRepo(prefix = "af-comp-repo-"): string {
  const dir = mkdtempSync(join(realpathSync(tmpdir()), prefix));
  tempRoots.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of tempRoots.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function createCompositionsApp(opts: {
  projectRoot: string;
  kit?: AfBoardKit | null;
  runs?: ProjectedRun[];
  omitGetRuns?: boolean;
  responder?: (call: AfCall) => AfResult | Promise<AfResult>;
}) {
  const calls: AfCall[] = [];
  const defaultResponder = (call: AfCall): AfResult => {
    if (call.argv[0] === "decl" && call.argv[1] === "check" && call.argv[2] === "composition") {
      const filePath = call.argv[3] ?? "";
      const content = readFileSync(filePath, "utf8");
      if (content.includes("rounds_max: 11")) {
        return {
          code: 2,
          stdout: JSON.stringify({
            ok: false,
            kind: "composition",
            path: filePath,
            digest: sha256(content),
            errors: [
              {
                code: "V14",
                path: "nodes.work.rounds_max",
                message: "rounds_max 11 is outside 1..10",
                related: ["#178"],
              },
            ],
          }),
          stderr: "",
          timedOut: false,
        };
      }
      if (content.includes("invalid_yaml: [")) {
        return {
          code: 2,
          stdout: "",
          stderr: `af: ${filePath}:1: unclosed sequence\n`,
          timedOut: false,
        };
      }
      return {
        code: 0,
        stdout: JSON.stringify({
          ok: true,
          kind: "composition",
          path: filePath,
          digest: sha256(content),
          digest_expanded: "d".repeat(64),
          fuel_bound: 140,
          errors: [],
          expanded: EXPANDED_SAMPLE,
        }),
        stderr: "",
        timedOut: false,
      };
    }
    if (call.argv[0] === "status" && call.argv[1] === "--board") {
      return {
        code: 0,
        stdout: JSON.stringify({
          schema: "af-board/1",
          kit: opts.kit ?? {
            version: "2.0.0-alpha.2",
            digest: "abc",
            capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"],
            differs_from_machine: false,
          },
          runs: opts.runs ?? [],
        }),
        stderr: "",
        timedOut: false,
      };
    }
    return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
  };

  const invoke: AfInvokeFn = async (call) => {
    calls.push(call);
    return (opts.responder ?? defaultResponder)(call);
  };

  const projects: ProjectedProject[] = [
    { id: "proj-1", path: opts.projectRoot, ...(opts.kit !== undefined ? { kit: opts.kit } : {}) },
  ];
  const projection: ProjectionReader = {
    getProjects: () => projects,
    getRun: () => null,
    ...(opts.omitGetRuns ? {} : { getRuns: () => opts.runs ?? [] }),
  };

  const deps: AfRouteDeps = {
    af: invoke,
    projection,
    hostId: "host-desktop-1",
    homeDir: opts.projectRoot,
    testMode: true,
  };

  return {
    app: new Hono()
      .route("/api/af/compositions", afCompositionsRoutes(deps))
      .route("/api", afRoutes(deps)),
    calls,
  };
}

describe("AF compositions API", () => {
  it("lists all 7 built-in workflows, repo custom workflows, kit capabilities, and live run state", async () => {
    const repo = createTempRepo();
    const compDir = join(repo, ".agent-flow", "compositions");
    mkdirSync(compDir, { recursive: true });
    writeFileSync(join(compDir, "two-phase.yaml"), VALID_CUSTOM_YAML, "utf8");
    writeFileSync(join(compDir, ".hidden.tmp"), "ignore", "utf8");
    const outsideFile = join(createTempRepo("af-comp-outside-"), "secret.yaml");
    writeFileSync(outsideFile, "id: leaked\n", "utf8");
    symlinkSync(outsideFile, join(compDir, "linked.yaml"));

    const { app } = createCompositionsApp({
      projectRoot: repo,
      kit: {
        version: "2.0.0-alpha.2",
        digest: "kit-digest",
        capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"],
        differs_from_machine: false,
      },
      runs: [
        { run: "r-live", desired: "live", card_state: "WORKING" },
        { run: "r-done", desired: "done", card_state: "READY_TO_MERGE" },
      ],
    });

    const res = await app.request("/api/af/compositions?project=proj-1");
    expect(res.status).toBe(200);
    const body = AfCompositionListResponse.parse(await res.json());

    expect(body.kit.supportsCustomWorkflows).toBe(true);
    expect(body.hasLiveRuns).toBe(true);
    expect(body.activeRunCount).toBe(1);
    expect(body.builtins.map((b) => b.id)).toEqual([...AF_BUILTIN_COMPOSITION_IDS]);
    expect(body.builtins.find((b) => b.id === "core-stage1")?.cloneable).toBe(true);
    expect(body.builtins.find((b) => b.id === "figure-out")?.cloneable).toBe(false);
    expect(body.builtins.every((b) => b.readOnly && b.yaml && b.sha256)).toBe(true);

    expect(body.customs.map((c) => c.id)).toEqual(["linked", "two-phase"]);
    const linked = body.customs.find((c) => c.id === "linked");
    expect(linked?.valid).toBe(false);
    expect(linked?.yaml).toBeNull();

    const custom = body.customs.find((c) => c.id === "two-phase");
    expect(custom?.valid).toBe(true);
    expect(custom?.relPath).toBe(".agent-flow/compositions/two-phase.yaml");
    expect(custom?.selector).toBe(".agent-flow/compositions/two-phase.yaml");
    expect(custom?.sha256).toBe(sha256(VALID_CUSTOM_YAML));
    expect(custom?.digestExpanded).toBe("d".repeat(64));
    expect(custom?.fuelBound).toBe(140);
    expect(custom?.hasActiveRun).toBe(true);
  });

  it("reports supportsCustomWorkflows=false for afdesk/4 kits and falls back to status --board when getRuns is omitted", async () => {
    const repo = createTempRepo();
    const { app, calls } = createCompositionsApp({
      projectRoot: repo,
      kit: {
        version: "2.0.0-alpha.1",
        digest: "old",
        capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"],
        differs_from_machine: true,
      },
      runs: [{ run: "r-1", desired: "paused", card_state: "PAUSED" }],
      omitGetRuns: true,
    });

    const res = await app.request("/api/af/compositions?project=proj-1");
    expect(res.status).toBe(200);
    const body = AfCompositionListResponse.parse(await res.json());
    expect(body.kit.supportsCustomWorkflows).toBe(false);
    expect(body.hasLiveRuns).toBe(true);
    expect(body.activeRunCount).toBe(1);
    expect(calls.some((c) => c.argv[0] === "status" && c.argv[1] === "--board")).toBe(true);
  });

  it("reads individual built-in and custom compositions via GET /api/af/compositions/:id", async () => {
    const repo = createTempRepo();
    const compDir = join(repo, ".agent-flow", "compositions");
    mkdirSync(compDir, { recursive: true });
    writeFileSync(join(compDir, "two-phase.yaml"), VALID_CUSTOM_YAML, "utf8");
    const { app } = createCompositionsApp({ projectRoot: repo });

    const builtinRes = await app.request("/api/af/compositions/bugfix?project=proj-1");
    expect(builtinRes.status).toBe(200);
    const builtinBody = AfCompositionDetailResponse.parse(await builtinRes.json());
    expect(builtinBody.item.source).toBe("builtin");
    expect(builtinBody.item.id).toBe("bugfix");

    const customRes = await app.request("/api/af/compositions/two-phase?project=proj-1");
    expect(customRes.status).toBe(200);
    const customBody = AfCompositionDetailResponse.parse(await customRes.json());
    expect(customBody.item.source).toBe("custom");
    expect(customBody.item.yaml).toBe(VALID_CUSTOM_YAML);

    const missingRes = await app.request("/api/af/compositions/no-such-flow?project=proj-1");
    expect(missingRes.status).toBe(404);
  });

  it("checks draft YAML via a cleaned-up temp regular file outside .agent-flow/runs/ and sanitizes temp paths", async () => {
    const repo = createTempRepo();
    let seenPath = "";
    let seenIsRegularFile = false;

    const { app } = createCompositionsApp({
      projectRoot: repo,
      responder: (call) => {
        expect(call.argv.slice(0, 3)).toEqual(["decl", "check", "composition"]);
        seenPath = call.argv[3] ?? "";
        const st = lstatSync(seenPath);
        seenIsRegularFile = st.isFile() && !st.isSymbolicLink();
        expect(seenPath.startsWith(`${repo}${sep}`)).toBe(false);
        expect(seenPath.includes(".agent-flow")).toBe(false);
        const content = readFileSync(seenPath, "utf8");
        if (content.includes("invalid_yaml: [")) {
          return {
            code: 2,
            stdout: "",
            stderr: `af: ${seenPath}:1: syntax error\n`,
            timedOut: false,
          };
        }
        return {
          code: 0,
          stdout: JSON.stringify({
            ok: true,
            kind: "composition",
            path: seenPath,
            digest: sha256(content),
            digest_expanded: "e".repeat(64),
            fuel_bound: 110,
            errors: [],
            expanded: EXPANDED_SAMPLE,
          }),
          stderr: "",
          timedOut: false,
        };
      },
    });

    const okRes = await app.request("/api/af/compositions/check", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", yaml: VALID_CUSTOM_YAML }),
    });
    expect(okRes.status).toBe(200);
    const okBody = AfCheckCompositionResponse.parse(await okRes.json());
    expect(okBody.ok).toBe(true);
    expect(okBody.digestExpanded).toBe("e".repeat(64));
    expect(okBody.fuelBound).toBe(110);
    expect(okBody.nodes).toHaveLength(3);
    expect(okBody.edges?.filter((e) => !e.generated)).toHaveLength(2);
    expect(seenIsRegularFile).toBe(true);
    expect(existsSync(seenPath)).toBe(false);

    const errRes = await app.request("/api/af/compositions/check", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", yaml: "invalid_yaml: [\n" }),
    });
    expect(errRes.status).toBe(200);
    const errBody = AfCheckCompositionResponse.parse(await errRes.json());
    expect(errBody.ok).toBe(false);
    expect(errBody.errors[0]?.code).toBe("V01");
    expect(errBody.errors[0]?.message).not.toContain(seenPath);
    expect(existsSync(seenPath)).toBe(false);

    const tooLargeRes = await app.request("/api/af/compositions/check", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", yaml: "x".repeat(AF_COMPOSITION_MAX_BYTES + 1) }),
    });
    expect(tooLargeRes.status).toBe(413);
  });

  it("saves custom compositions atomically, enforces expectedSha256 drift conflict, and rejects unsafe targets", async () => {
    const repo = createTempRepo();
    const { app } = createCompositionsApp({ projectRoot: repo });

    const createRes = await app.request("/api/af/compositions/two-phase", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        yaml: VALID_CUSTOM_YAML,
        expectedSha256: null,
      }),
    });
    expect(createRes.status).toBe(200);
    const created = AfSaveCompositionResponse.parse(await createRes.json());
    expect(created.id).toBe("two-phase");
    expect(created.relPath).toBe(".agent-flow/compositions/two-phase.yaml");
    expect(created.sha256).toBe(sha256(VALID_CUSTOM_YAML));
    expect(created.check.ok).toBe(true);
    expect(readFileSync(join(repo, ".agent-flow", "compositions", "two-phase.yaml"), "utf8")).toBe(
      VALID_CUSTOM_YAML,
    );
    expect(existsSync(join(repo, ".agent-flow", "runs"))).toBe(false);
    expect(existsSync(join(repo, ".agent-flow", "ledger.jsonl"))).toBe(false);

    const dupCreateRes = await app.request("/api/af/compositions/two-phase", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        yaml: VALID_CUSTOM_YAML,
        expectedSha256: null,
      }),
    });
    expect(dupCreateRes.status).toBe(409);
    const dupBody = (await dupCreateRes.json()) as {
      error: { code: string };
      currentSha256: string | null;
    };
    expect(dupBody.error.code).toBe("composition_conflict");
    expect(dupBody.currentSha256).toBe(created.sha256);

    const staleRes = await app.request("/api/af/compositions/two-phase", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        yaml: VALID_CUSTOM_YAML.replace("rounds_max: 2", "rounds_max: 3"),
        expectedSha256: "f".repeat(64),
      }),
    });
    expect(staleRes.status).toBe(409);

    const updatedYaml = VALID_CUSTOM_YAML.replace("rounds_max: 2", "rounds_max: 11");
    const updateRes = await app.request("/api/af/compositions/two-phase", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        yaml: updatedYaml,
        expectedSha256: created.sha256,
      }),
    });
    expect(updateRes.status).toBe(200);
    const updated = AfSaveCompositionResponse.parse(await updateRes.json());
    expect(updated.check.ok).toBe(false);
    expect(updated.check.errors[0]?.code).toBe("V14");

    const builtinRes = await app.request("/api/af/compositions/core-stage1", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", yaml: VALID_CUSTOM_YAML }),
    });
    expect(builtinRes.status).toBe(403);

    const badFlagRes = await app.request("/api/af/compositions/-flag", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", yaml: VALID_CUSTOM_YAML }),
    });
    expect(badFlagRes.status).toBe(400);

    const oversizedRes = await app.request("/api/af/compositions/two-phase", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", yaml: "a".repeat(AF_COMPOSITION_MAX_BYTES + 1) }),
    });
    expect(oversizedRes.status).toBe(413);
  });

  it("rejects symlink directories and symlink target files on save and delete", async () => {
    const repo = createTempRepo();
    const outside = createTempRepo("af-comp-escape-");
    mkdirSync(join(repo, ".agent-flow"), { recursive: true });
    symlinkSync(outside, join(repo, ".agent-flow", "compositions"));

    const { app } = createCompositionsApp({ projectRoot: repo });
    const saveRes = await app.request("/api/af/compositions/escaped", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ project: "proj-1", yaml: VALID_CUSTOM_YAML }),
    });
    expect(saveRes.status).toBe(400);
    expect(existsSync(join(outside, "escaped.yaml"))).toBe(false);

    const delRes = await app.request("/api/af/compositions/escaped?project=proj-1", {
      method: "DELETE",
    });
    expect(delRes.status).toBe(400);
  });

  it("deletes custom compositions and rejects built-in or missing deletions", async () => {
    const repo = createTempRepo();
    const compDir = join(repo, ".agent-flow", "compositions");
    mkdirSync(compDir, { recursive: true });
    writeFileSync(join(compDir, "two-phase.yaml"), VALID_CUSTOM_YAML, "utf8");
    const { app } = createCompositionsApp({ projectRoot: repo });

    const builtinDel = await app.request("/api/af/compositions/bugfix?project=proj-1", {
      method: "DELETE",
    });
    expect(builtinDel.status).toBe(403);

    const missingDel = await app.request("/api/af/compositions/unknown-flow?project=proj-1", {
      method: "DELETE",
    });
    expect(missingDel.status).toBe(404);

    const okDel = await app.request("/api/af/compositions/two-phase?project=proj-1", {
      method: "DELETE",
    });
    expect(okDel.status).toBe(200);
    expect(AfDeleteCompositionResponse.parse(await okDel.json())).toEqual({
      deleted: true,
      id: "two-phase",
      relPath: ".agent-flow/compositions/two-phase.yaml",
    });
    expect(existsSync(join(compDir, "two-phase.yaml"))).toBe(false);
  });

  it("forwards optional --effort with --model and --managed on POST /api/af/start and rejects invalid effort pairings", async () => {
    const repo = createTempRepo();
    const { app, calls } = createCompositionsApp({
      projectRoot: repo,
      responder: (call) => {
        const reqIdx = call.argv.indexOf("--request-id");
        const originIdx = call.argv.indexOf("--origin");
        const requested = call.argv[reqIdx + 1] ?? "";
        const origin = call.argv[originIdx + 1] ?? "";
        const line = JSON.stringify({ requested, origin, run: "run-effort-1" });
        call.onLine?.(line);
        return { code: 0, stdout: `${line}\n`, stderr: "", timedOut: false };
      },
    });

    const okRes = await app.request("/api/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        card: "c-effort",
        title: "Effort test",
        provider: "claude",
        composition: ".agent-flow/compositions/two-phase.yaml",
        model: "worker=claude:claude-sonnet-4-5-20250929",
        effort: "worker=high",
        managed: true,
        task: "Implement feature",
      }),
    });
    expect(okRes.status).toBe(200);
    expect(calls[0]?.argv).toContain("--composition");
    expect(calls[0]?.argv).toContain(".agent-flow/compositions/two-phase.yaml");
    expect(calls[0]?.argv).toContain("--effort");
    expect(calls[0]?.argv).toContain("worker=high");

    const noModelRes = await app.request("/api/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        title: "No model",
        provider: "claude",
        composition: "core-stage1",
        effort: "worker=high",
        managed: true,
        task: "Test",
      }),
    });
    expect(noModelRes.status).toBe(400);

    const unmanagedRes = await app.request("/api/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        title: "Unmanaged effort",
        provider: "claude",
        composition: "core-stage1",
        model: "worker=sonnet",
        effort: "worker=high",
        task: "Test",
      }),
    });
    expect(unmanagedRes.status).toBe(400);

    const bareEffortRes = await app.request("/api/af/start", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        project: "proj-1",
        title: "Bare effort",
        provider: "claude",
        composition: "core-stage1",
        model: "worker=sonnet",
        effort: "high",
        managed: true,
        task: "Test",
      }),
    });
    expect(bareEffortRes.status).toBe(400);
  });
});
