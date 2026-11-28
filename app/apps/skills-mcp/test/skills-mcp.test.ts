import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { extname, join, relative } from "node:path";
import { PassThrough } from "node:stream";
import { fileURLToPath } from "node:url";
import { McpSkillManifestWireSchema } from "@codeden/contracts";
import {
  classifySkillFileRole,
  computeSkillTreeSha256,
  deskBodyDigest,
  type EmbeddedReviewedRelease,
  REVIEWED_RELEASES,
  sha256Hex,
} from "@codeden/skill-bundle";
import { afterEach, describe, expect, it } from "vitest";
import {
  AllowlistStartupError,
  buildAllowlist,
  createSkillsWire,
  parseCliArgs,
  parseRawSkillFrontmatter,
  startSkillsMcpStdioServer,
} from "../src";

const REPO_ROOT = fileURLToPath(new URL("../../../../", import.meta.url));
const APP_ROOT = join(REPO_ROOT, "app");
const BIN_PATH = join(APP_ROOT, "apps/skills-mcp/src/bin.ts");
const TSX_IMPORT = fileURLToPath(import.meta.resolve("tsx"));

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

interface JsonRpcResponseMsg {
  jsonrpc: "2.0";
  id: string | number;
  result?: Record<string, unknown>;
  error?: {
    code: number;
    message: string;
    data?: unknown;
  };
}

class StdioHarness {
  readonly stdin = new PassThrough();
  readonly stdout = new PassThrough();
  private buffer = "";
  private readonly messages: JsonRpcResponseMsg[] = [];
  private readonly waiters: Array<(msg: JsonRpcResponseMsg) => void> = [];
  private rawStdoutChunks = "";
  private readonly errors: Error[] = [];

  constructor() {
    this.stdout.setEncoding("utf8");
    this.stdout.on("data", (chunk: string) => {
      this.rawStdoutChunks += chunk;
      this.buffer += chunk;
      while (true) {
        const nl = this.buffer.indexOf("\n");
        if (nl === -1) break;
        const line = this.buffer.slice(0, nl).replace(/\r$/, "");
        this.buffer = this.buffer.slice(nl + 1);
        if (line.trim().length === 0) continue;
        const parsed = JSON.parse(line) as JsonRpcResponseMsg;
        const waiter = this.waiters.shift();
        if (waiter) {
          waiter(parsed);
        } else {
          this.messages.push(parsed);
        }
      }
    });
  }

  recordError(err: Error): void {
    this.errors.push(err);
  }

  get recordedErrors(): readonly Error[] {
    return this.errors;
  }

  get rawStdout(): string {
    return this.rawStdoutChunks;
  }

  sendRaw(chunk: string | Buffer): void {
    this.stdin.write(chunk);
  }

  sendMessage(msg: Record<string, unknown>): void {
    this.stdin.write(`${JSON.stringify(msg)}\n`);
  }

  async nextResponse(timeoutMs = 3000): Promise<JsonRpcResponseMsg> {
    const queued = this.messages.shift();
    if (queued) return queued;
    return await new Promise<JsonRpcResponseMsg>((resolve, reject) => {
      const timer = setTimeout(() => {
        const idx = this.waiters.indexOf(onMsg);
        if (idx !== -1) this.waiters.splice(idx, 1);
        reject(new Error(`Timed out waiting for JSON-RPC response after ${timeoutMs}ms`));
      }, timeoutMs);
      const onMsg = (msg: JsonRpcResponseMsg) => {
        clearTimeout(timer);
        resolve(msg);
      };
      this.waiters.push(onMsg);
    });
  }

  async request(
    id: string | number,
    method: string,
    params?: Record<string, unknown>,
  ): Promise<JsonRpcResponseMsg> {
    this.sendMessage({
      jsonrpc: "2.0",
      id,
      method,
      ...(params !== undefined ? { params } : {}),
    });
    return await this.nextResponse();
  }
}

async function startInMemoryServer(options?: {
  pageSize?: number;
  embeddedReleases?: readonly EmbeddedReviewedRelease[];
  publishConfig?: unknown;
  onlyId?: string;
}) {
  const allowlist = buildAllowlist({
    onlyId: options?.onlyId,
    publishConfig: options?.publishConfig,
    embeddedReleases: options?.embeddedReleases,
  });
  const wire = createSkillsWire(allowlist, { pageSize: options?.pageSize });
  const harness = new StdioHarness();
  const handle = await startSkillsMcpStdioServer({
    wire,
    stdin: harness.stdin,
    stdout: harness.stdout,
    onError: (err) => harness.recordError(err),
  });
  return { allowlist, harness, handle };
}

function makeSyntheticRelease(
  id: string,
  version: string,
  extraMeta = "",
): EmbeddedReviewedRelease {
  const skillMdText = `---\nname: ${id}\ndescription: Synthetic test skill ${id}.\nlicense: MIT\nmetadata:\n  version: "${version}"\n${extraMeta}---\n\n# ${id}\n\nStatic body for ${id}.\n`;
  const rawBytes = Buffer.from(skillMdText, "utf8");
  const fileSha = sha256Hex(rawBytes);
  const base = REVIEWED_RELEASES[0];
  if (!base) throw new Error("Expected REVIEWED_RELEASES[0]");
  const built = buildSyntheticReleaseFromBytes(id, version, rawBytes, fileSha);
  return built;
}

function buildSyntheticReleaseFromBytes(
  id: string,
  version: string,
  rawBytes: Buffer,
  fileSha: string,
): EmbeddedReviewedRelease {
  const text = rawBytes.toString("utf8");
  const endIdx = text.indexOf("\n---\n", 4);
  const bodyNormalized = text.slice(endIdx + 5).trim();
  const body = deskBodyDigest(bodyNormalized);
  const treeSha = computeSkillTreeSha256([
    {
      relPath: "SKILL.md",
      role: classifySkillFileRole("SKILL.md"),
      sha256: fileSha,
      bytes: rawBytes.byteLength,
    },
  ]);

  return {
    id,
    tier: "desk",
    version,
    source: {
      path: `skills/desk/${id}/${version}`,
      baseCommit: "4c74f1885b21c5440cfb7eb2562b8dd2f66a9cf0",
    },
    files: [
      {
        relPath: "SKILL.md",
        sha256: fileSha,
        bytes: rawBytes.byteLength,
      },
    ],
    tree: {
      algo: "desk-tree-v1",
      sha256: treeSha,
    },
    body,
    toolPolicy: [],
    license: "MIT",
    provenance: {
      origin: "agentflow-desk",
      upstream: null,
    },
    revoked: false,
    skillMdBase64: rawBytes.toString("base64"),
  };
}

function spawnCliProcess(options: { args?: string[]; cwd: string; env: NodeJS.ProcessEnv }) {
  return spawn(process.execPath, ["--import", TSX_IMPORT, BIN_PATH, ...(options.args ?? [])], {
    cwd: options.cwd,
    env: options.env,
    stdio: ["pipe", "pipe", "pipe"],
  });
}

function collectSourceFiles(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === "node_modules" || entry.name === "dist") continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      collectSourceFiles(full, out);
    } else if (entry.isFile() && /\.(?:[cm]?ts|[cm]?js|tsx|jsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

function getAstParser(): (filename: string, source: string) => { program: unknown } {
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("rolldown/experimental parseSync unavailable");
  }
  return rolldownExp.parseSync;
}

function walkEstree(node: unknown, visitor: (n: Record<string, unknown>) => void): void {
  if (!node || typeof node !== "object") return;
  if (Array.isArray(node)) {
    for (const item of node) walkEstree(item, visitor);
    return;
  }
  const obj = node as Record<string, unknown>;
  if (typeof obj.type !== "string") return;
  visitor(obj);
  for (const [k, v] of Object.entries(obj)) {
    if (k === "start" || k === "end" || k === "loc" || k === "range") continue;
    if (v && typeof v === "object") walkEstree(v, visitor);
  }
}

function extractModuleSpecifiers(source: string, filename: string): string[] {
  const parseSync = getAstParser();
  const ext = extname(filename).toLowerCase();
  const parseName = ext === ".mts" || ext === ".cts" ? `${filename}.ts` : filename;
  const ast = parseSync(parseName, source);
  const specifiers: string[] = [];

  walkEstree(ast.program, (node) => {
    if (
      (node.type === "ImportDeclaration" ||
        node.type === "ExportNamedDeclaration" ||
        node.type === "ExportAllDeclaration") &&
      node.source &&
      typeof (node.source as Record<string, unknown>).value === "string"
    ) {
      specifiers.push((node.source as Record<string, unknown>).value as string);
    }
    if (
      node.type === "ImportExpression" &&
      node.source &&
      (node.source as Record<string, unknown>).type === "Literal" &&
      typeof (node.source as Record<string, unknown>).value === "string"
    ) {
      specifiers.push((node.source as Record<string, unknown>).value as string);
    }
    if (node.type === "CallExpression") {
      const callee = node.callee as Record<string, unknown> | undefined;
      const args = node.arguments as Array<Record<string, unknown>> | undefined;
      if (
        callee?.type === "Identifier" &&
        callee.name === "require" &&
        args?.[0]?.type === "Literal" &&
        typeof args[0].value === "string"
      ) {
        specifiers.push(args[0].value);
      }
    }
  });

  return specifiers;
}

const SKILLS_MCP_ALLOWED_EXTERNAL = new Set([
  "@codeden/skill-bundle",
  "@codeden/contracts",
  "@modelcontextprotocol/server",
  "@modelcontextprotocol/server/stdio",
  "@modelcontextprotocol/server/ext/skills",
  "node:fs",
  "node:path",
  "node:url",
  "node:stream",
  "node:crypto",
  "node:process",
]);

function findDisallowedSkillsMcpImports(source: string, filename: string): string[] {
  return extractModuleSpecifiers(source, filename).filter((spec) => {
    if (spec.startsWith("./") || spec.startsWith("../")) {
      return spec.includes("apps/server") || spec.includes("apps/runner");
    }
    if (SKILLS_MCP_ALLOWED_EXTERNAL.has(spec)) return false;
    if (spec.startsWith("@modelcontextprotocol/core/")) return false;
    return true;
  });
}

describe("@codeden/skills-mcp (SEP-2640 stdio)", () => {
  it("S1: uses newline-delimited UTF-8 JSON-RPC without Content-Length and handles chunked & batched messages", async () => {
    const { harness, handle } = await startInMemoryServer();
    try {
      const msg1 = JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "server/discover",
        params: {
          _meta: {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
          },
        },
      });
      const half = Math.floor(msg1.length / 2);
      harness.sendRaw("Content-Length: 999\r\n\r\n");
      harness.sendRaw(Buffer.from(msg1.slice(0, half), "utf8"));
      harness.sendRaw(Buffer.from(`${msg1.slice(half)}\n`, "utf8"));

      const r1 = await harness.nextResponse();
      expect(r1.id).toBe(1);
      expect(r1.result?.supportedVersions).toContain("2026-07-28");

      const batch = `${JSON.stringify({ jsonrpc: "2.0", id: 2, method: "skills/list", params: {} })}\n${JSON.stringify({ jsonrpc: "2.0", id: 3, method: "resources/templates/list", params: {} })}\n`;
      harness.sendRaw(batch);

      const r2 = await harness.nextResponse();
      const r3 = await harness.nextResponse();
      expect(r2.id).toBe(2);
      expect(r3.id).toBe(3);
      expect(harness.rawStdout).not.toContain("Content-Length:");
      expect(harness.rawStdout).not.toContain("HTTP/");
    } finally {
      await handle.close();
    }
  });

  it("S2: matches request ids verbatim and stays silent on notifications", async () => {
    const { harness, handle } = await startInMemoryServer();
    try {
      harness.sendMessage({
        jsonrpc: "2.0",
        method: "notifications/initialized",
        params: {},
      });
      harness.sendMessage({
        jsonrpc: "2.0",
        method: "notifications/cancelled",
        params: { requestId: 99, reason: "test" },
      });
      harness.sendMessage({
        jsonrpc: "2.0",
        method: "custom/notification",
      });

      const resZero = await harness.request(0, "skills/list", {});
      expect(resZero.id).toBe(0);
      const resStr = await harness.request("req-alpha-42", "resources/list", {});
      expect(resStr.id).toBe("req-alpha-42");

      const lines = harness.rawStdout
        .trim()
        .split("\n")
        .filter((l) => l.length > 0);
      expect(lines).toHaveLength(2);
    } finally {
      await handle.close();
    }
  });

  it("S3 & S4: advertises capabilities without directoryRead or tools, accepts per-request _meta, and supports initialize", async () => {
    const { harness, handle } = await startInMemoryServer();
    try {
      const discover = await harness.request(1, "server/discover", {
        _meta: {
          "io.modelcontextprotocol/protocolVersion": "2026-07-28",
          "io.modelcontextprotocol/clientCapabilities": {},
          "io.modelcontextprotocol/clientInfo": { name: "test-client", version: "1.0.0" },
          progressToken: "pt-1",
        },
      });
      expect(discover.error).toBeUndefined();
      expect(discover.result?.resultType).toBe("complete");
      expect(discover.result?.supportedVersions).toEqual(["2026-07-28"]);
      const caps = discover.result?.capabilities as Record<string, unknown>;
      expect(caps.tools).toBeUndefined();
      expect(caps.resources).toBeDefined();
      const extensions = caps.extensions as Record<string, Record<string, unknown>>;
      expect(extensions["io.modelcontextprotocol/skills"]).toBeDefined();
      expect(extensions["io.modelcontextprotocol/skills"]?.directoryRead).toBeUndefined();

      const badVersion = await harness.request(2, "server/discover", {
        _meta: {
          "io.modelcontextprotocol/protocolVersion": "1999-01-01",
          "io.modelcontextprotocol/clientCapabilities": {},
        },
      });
      expect(badVersion.error?.code).toBe(-32022);

      const legacyInit = await harness.request(3, "initialize", {
        protocolVersion: "2025-11-25",
        capabilities: {},
        clientInfo: { name: "legacy-client", version: "1.0.0" },
      });
      expect(legacyInit.result?.protocolVersion).toBe("2025-11-25");
      expect((legacyInit.result?.serverInfo as { name: string } | undefined)?.name).toBe(
        "desk-skills",
      );
      const legacyCaps = legacyInit.result?.capabilities as Record<string, unknown>;
      expect(legacyCaps.tools).toBeUndefined();
      harness.sendMessage({ jsonrpc: "2.0", method: "notifications/initialized" });

      const toolsList = await harness.request(4, "tools/list", {});
      expect(toolsList.error?.code).toBe(-32601);
      const toolsCall = await harness.request(5, "tools/call", { name: "anything" });
      expect(toolsCall.error?.code).toBe(-32601);
      const dirRead = await harness.request(6, "resources/directory/read", {
        uri: "skill://qa-summary",
      });
      expect(dirRead.error?.code).toBe(-32601);
    } finally {
      await handle.close();
    }
  });

  it("S5 & S6: lists qa-summary, paginates with nextCursor, and returns exact skills/get metadata", async () => {
    const { harness, handle } = await startInMemoryServer();
    try {
      const list = await harness.request(1, "skills/list", {});
      expect(list.result?.resultType).toBe("complete");
      expect(typeof list.result?.ttlMs).toBe("number");
      expect(["public", "private"]).toContain(list.result?.cacheScope);
      const skills = list.result?.skills as Array<Record<string, unknown>>;
      expect(skills).toHaveLength(1);
      expect(skills[0]?.uri).toBe("skill://qa-summary/SKILL.md");

      const get = await harness.request(2, "skills/get", {
        uri: "skill://qa-summary/SKILL.md",
      });
      expect(get.error).toBeUndefined();
      expect(get.result?.resultType).toBe("complete");
      expect(typeof get.result?.ttlMs).toBe("number");
      expect(["public", "private"]).toContain(get.result?.cacheScope);
      expect(get.result?.skill).toEqual(skills[0]);
    } finally {
      await handle.close();
    }

    const rawParsed = parseRawSkillFrontmatter(
      Buffer.from(
        '---\nname: custom-skill\ndescription: Preserves raw YAML.\ncompatibility: desk-v1\npriority: 2\ntags: [read-only, qa]\nmetadata:\n  version: "1.0.0"\n  channel: beta\n---\n\nBody\n',
        "utf8",
      ),
    );
    expect(rawParsed).toEqual({
      name: "custom-skill",
      description: "Preserves raw YAML.",
      compatibility: "desk-v1",
      priority: 2,
      tags: ["read-only", "qa"],
      metadata: { version: "1.0.0", channel: "beta" },
    });

    const r1 = makeSyntheticRelease("alpha-skill", "1.0.0", '  channel: "beta"\n');
    const r2 = makeSyntheticRelease("beta-skill", "1.0.0");
    const paged = await startInMemoryServer({
      pageSize: 1,
      embeddedReleases: [r1, r2],
      publishConfig: { schema: 1, releases: ["alpha-skill@1.0.0", "beta-skill@1.0.0"] },
    });
    try {
      const page1 = await paged.harness.request(10, "skills/list", {});
      const skills1 = page1.result?.skills as Array<{
        uri: string;
        frontmatter: Record<string, unknown>;
      }>;
      expect(skills1).toHaveLength(1);
      expect(skills1[0]?.uri).toBe("skill://alpha-skill/SKILL.md");
      expect(skills1[0]?.frontmatter.metadata).toEqual({ version: "1.0.0", channel: "beta" });
      const nextCursor = page1.result?.nextCursor as string;
      expect(typeof nextCursor).toBe("string");

      const page2 = await paged.harness.request(11, "skills/list", { cursor: nextCursor });
      const skills2 = page2.result?.skills as Array<{ uri: string }>;
      expect(skills2).toHaveLength(1);
      expect(skills2[0]?.uri).toBe("skill://beta-skill/SKILL.md");
      expect(page2.result?.nextCursor).toBeUndefined();

      const badCursor = await paged.harness.request(12, "skills/list", { cursor: "not-valid!" });
      expect(badCursor.error?.code).toBe(-32602);
    } finally {
      await paged.handle.close();
    }
  });

  it("S7: resources/list matches allowlist, templates list is empty, and resources/read SHA matches lock", async () => {
    const { harness, handle } = await startInMemoryServer();
    try {
      const resList = await harness.request(1, "resources/list", {});
      const resources = resList.result?.resources as Array<{
        uri: string;
        name: string;
        size: number;
        mimeType: string;
      }>;
      expect(resources).toHaveLength(1);
      expect(resources[0]?.uri).toBe("skill://qa-summary/SKILL.md");
      expect(resources[0]?.name).toBe("qa-summary");
      expect(resources[0]?.mimeType).toBe("text/markdown");

      const templates = await harness.request(2, "resources/templates/list", {});
      expect(templates.result?.resourceTemplates).toEqual([]);

      const read = await harness.request(3, "resources/read", {
        uri: "skill://qa-summary/SKILL.md",
      });
      const contents = read.result?.contents as Array<{
        uri: string;
        text: string;
        mimeType: string;
      }>;
      expect(contents).toHaveLength(1);
      expect(contents[0]?.uri).toBe("skill://qa-summary/SKILL.md");
      const readBytes = Buffer.from(contents[0]?.text ?? "", "utf8");
      const canonicalBytes = readFileSync(join(REPO_ROOT, "skills/desk/qa-summary/1.0.0/SKILL.md"));
      expect(sha256Hex(readBytes)).toBe(sha256Hex(canonicalBytes));
      expect(readBytes.byteLength).toBe(canonicalBytes.byteLength);
      expect(resources[0]?.size).toBe(canonicalBytes.byteLength);
    } finally {
      await handle.close();
    }
  });

  it("S8: rejects unregistered URIs and encoded/normalized URI aliases with -32602 and unknown methods with -32601", async () => {
    const { harness, handle } = await startInMemoryServer();
    try {
      const badUris = [
        "skill://unknown/SKILL.md",
        "file:///etc/passwd",
        "skill://qa-summary/SKILL%2Emd",
        "skill://qa-summary/%53KILL.md",
        "skill://%71a-summary/SKILL.md",
        "skill://qa-summary/./SKILL.md",
        "skill://QA-SUMMARY/SKILL.md",
        "skill://qa-summary/SKILL.md#frag",
        "skill://qa-summary/SKILL.md?x=1",
        "skill://qa-summary/SKILL.md/",
      ];

      let id = 1;
      for (const badUri of badUris) {
        const getErr = await harness.request(id++, "skills/get", { uri: badUri });
        expect(getErr.error?.code, `skills/get ${badUri}`).toBe(-32602);
        const readErr = await harness.request(id++, "resources/read", { uri: badUri });
        expect(readErr.error?.code, `resources/read ${badUri}`).toBe(-32602);
      }

      const missingUri = await harness.request(id++, "resources/read", {});
      expect(missingUri.error?.code).toBe(-32602);

      const unknownMethod = await harness.request(id++, "nonexistent/method", {});
      expect(unknownMethod.error?.code).toBe(-32601);
    } finally {
      await handle.close();
    }
  });

  it("S9: rejects startup on tampered bytes, empty allowlist, revoked-only releases, unknown --only, and disallowed CLI args", async () => {
    const first = REVIEWED_RELEASES[0];
    if (!first) throw new Error("Expected REVIEWED_RELEASES[0]");
    const tampered = Buffer.from(first.skillMdBase64, "base64");
    tampered[tampered.length - 2] = tampered[tampered.length - 2] === 65 ? 66 : 65;

    expect(() =>
      buildAllowlist({
        embeddedReleases: [{ ...first, skillMdBase64: tampered.toString("base64") }],
      }),
    ).toThrowError(AllowlistStartupError);

    expect(() =>
      buildAllowlist({
        publishConfig: { schema: 1, releases: [] },
      }),
    ).toThrowError(AllowlistStartupError);

    expect(() =>
      buildAllowlist({
        embeddedReleases: [{ ...first, revoked: true }],
      }),
    ).toThrowError(AllowlistStartupError);

    expect(() => buildAllowlist({ onlyId: "missing-skill" })).toThrowError(AllowlistStartupError);

    expect(() => parseCliArgs(["--lock", "/tmp/skills.lock.json"])).toThrowError();
    expect(() => parseCliArgs(["/tmp/skills"])).toThrowError();
    expect(() => parseCliArgs(["--only"])).toThrowError();
    expect(() => parseCliArgs(["--only", "../etc"])).toThrowError();
    expect(() => parseCliArgs(["--only", "qa-summary", "--only", "qa-summary"])).toThrowError();

    const emptyCwd = makeTempDir("skills-mcp-s9-cwd-");
    for (const args of [
      ["--only", "nonexistent-skill"],
      ["--lock", "/tmp/evil.json"],
      ["/tmp/some-dir"],
    ]) {
      const child = spawnCliProcess({
        args,
        cwd: emptyCwd,
        env: { PATH: process.env.PATH ?? "" },
      });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (d: Buffer) => {
        stdout += d.toString("utf8");
      });
      child.stderr.on("data", (d: Buffer) => {
        stderr += d.toString("utf8");
      });
      const code = await new Promise<number | null>((resolve) => {
        child.on("close", resolve);
      });
      expect(code, `args=${args.join(" ")}`).not.toBe(0);
      expect(stdout).toBe("");
      expect(stderr.length).toBeGreaterThan(0);
    }
  });

  it("S10: runs real spawned stdio server from an isolated empty temp cwd and fake HOME with zero Desk DB/tokens", async () => {
    const isolatedRoot = makeTempDir("skills-mcp-s10-");
    const emptyCwd = join(isolatedRoot, "empty-cwd");
    const fakeHome = join(isolatedRoot, "fake-home");
    mkdirSync(emptyCwd, { recursive: true });
    mkdirSync(fakeHome, { recursive: true });

    const child = spawnCliProcess({
      args: ["--only", "qa-summary"],
      cwd: emptyCwd,
      env: {
        PATH: process.env.PATH ?? "",
        HOME: fakeHome,
        USERPROFILE: fakeHome,
      },
    });

    const stderrChunks: string[] = [];
    child.stderr.on("data", (d: Buffer) => stderrChunks.push(d.toString("utf8")));

    let stdoutBuffer = "";
    const responses: JsonRpcResponseMsg[] = [];
    const waiters: Array<(m: JsonRpcResponseMsg) => void> = [];
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => {
      stdoutBuffer += chunk;
      while (true) {
        const nl = stdoutBuffer.indexOf("\n");
        if (nl === -1) break;
        const line = stdoutBuffer.slice(0, nl).trim();
        stdoutBuffer = stdoutBuffer.slice(nl + 1);
        if (!line) continue;
        const msg = JSON.parse(line) as JsonRpcResponseMsg;
        const waiter = waiters.shift();
        if (waiter) waiter(msg);
        else responses.push(msg);
      }
    });

    const next = () =>
      responses.length > 0
        ? Promise.resolve(responses.shift() as JsonRpcResponseMsg)
        : new Promise<JsonRpcResponseMsg>((resolve) => waiters.push(resolve));

    const send = (req: Record<string, unknown>) => {
      child.stdin.write(`${JSON.stringify(req)}\n`);
    };

    try {
      send({
        jsonrpc: "2.0",
        id: 1,
        method: "server/discover",
        params: {
          _meta: {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
          },
        },
      });
      const discover = await next();
      expect(discover.result?.supportedVersions).toEqual(["2026-07-28"]);

      send({ jsonrpc: "2.0", id: 2, method: "skills/list", params: {} });
      const list = await next();
      const listed = list.result?.skills as Array<{ uri: string }>;
      expect(listed).toHaveLength(1);
      expect(listed[0]?.uri).toBe("skill://qa-summary/SKILL.md");

      send({
        jsonrpc: "2.0",
        id: 3,
        method: "resources/read",
        params: { uri: "skill://qa-summary/SKILL.md" },
      });
      const read = await next();
      const contents = read.result?.contents as Array<{ text: string }>;
      const diskBytes = readFileSync(join(REPO_ROOT, "skills/desk/qa-summary/1.0.0/SKILL.md"));
      expect(sha256Hex(Buffer.from(contents[0]?.text ?? "", "utf8"))).toBe(sha256Hex(diskBytes));
    } finally {
      child.stdin.end();
      await new Promise<void>((resolve) => {
        child.on("close", () => resolve());
      });
    }
    expect(stderrChunks.join("")).toBe("");
  });

  it("S11: hides unpublished releases, side files, and other bot URIs from list and direct lookup", async () => {
    const published = makeSyntheticRelease("qa-summary", "1.0.0");
    const unpublished = makeSyntheticRelease("unpublished-skill", "1.0.0");
    const { harness, handle } = await startInMemoryServer({
      embeddedReleases: [published, unpublished],
      publishConfig: { schema: 1, releases: ["qa-summary@1.0.0"] },
    });
    try {
      const list = await harness.request(1, "skills/list", {});
      const skills = list.result?.skills as Array<{ uri: string }>;
      expect(skills.map((s) => s.uri)).toEqual(["skill://qa-summary/SKILL.md"]);

      const resList = await harness.request(2, "resources/list", {});
      const resources = resList.result?.resources as Array<{ uri: string }>;
      expect(resources.map((r) => r.uri)).toEqual(["skill://qa-summary/SKILL.md"]);

      for (const hiddenUri of [
        "skill://unpublished-skill/SKILL.md",
        "skill://qa-summary/helper.sh",
        "skill://qa-summary/references/guide.md",
        "bot://bot-1/skills/qa-summary/SKILL.md",
        "skill://other-bot/qa-summary/SKILL.md",
      ]) {
        const g = await harness.request(10, "skills/get", { uri: hiddenUri });
        expect(g.error?.code, `skills/get ${hiddenUri}`).toBe(-32602);
        const r = await harness.request(11, "resources/read", { uri: hiddenUri });
        expect(r.error?.code, `resources/read ${hiddenUri}`).toBe(-32602);
      }
    } finally {
      await handle.close();
    }
  });

  it("S12: passes SEP-2640 verifier checks (skills/list -> skills/get -> resources/read -> digests/frontmatter/bytes; mcp-inspector absent offline)", async () => {
    const { harness, handle } = await startInMemoryServer();
    try {
      const list = await harness.request(1, "skills/list", {
        _meta: {
          "io.modelcontextprotocol/protocolVersion": "2026-07-28",
          "io.modelcontextprotocol/clientCapabilities": {},
        },
      });
      const listedSkills = list.result?.skills as Array<Record<string, unknown>>;
      expect(listedSkills).toHaveLength(1);
      const entry = listedSkills[0];
      expect(entry).toBeDefined();

      const parsedWire = McpSkillManifestWireSchema.parse({
        uri: entry?.uri,
        name: (entry?.frontmatter as Record<string, unknown>)?.name,
        frontmatter: entry?.frontmatter,
        resources: entry?.resources,
      });
      expect(parsedWire.uri).toBe("skill://qa-summary/SKILL.md");
      expect(parsedWire.frontmatter).toEqual({
        name: "qa-summary",
        description: "QA 요청 결과를 읽기 전용으로 조회해 플랫폼별 상태와 전체 판정을 요약합니다.",
        license: "MIT",
        metadata: {
          version: "1.0.0",
        },
      });

      const get = await harness.request(2, "skills/get", { uri: parsedWire.uri });
      expect(get.result?.resultType).toBe("complete");
      expect(get.result?.skill).toEqual(entry);

      const read = await harness.request(3, "resources/read", { uri: parsedWire.uri });
      const text = (read.result?.contents as Array<{ text: string }> | undefined)?.[0]?.text ?? "";
      const readBytes = Buffer.from(text, "utf8");
      const expectedRelease = REVIEWED_RELEASES[0];
      const expectedFile = expectedRelease?.files[0];
      expect(expectedFile).toBeDefined();
      expect(parsedWire.resources).toEqual([
        {
          uri: "skill://qa-summary/SKILL.md",
          digest: `sha256:${expectedFile?.sha256}`,
          size: expectedFile?.bytes,
        },
      ]);
      expect(readBytes.byteLength).toBe(expectedFile?.bytes);
      expect(sha256Hex(readBytes)).toBe(expectedFile?.sha256);
    } finally {
      await handle.close();
    }
  });

  it("§2.4 AST dependency direction & 9-file io.modelcontextprotocol/skills receiving-baseline check", () => {
    const skillsMcpSrcFiles = collectSourceFiles(join(APP_ROOT, "apps/skills-mcp/src"));
    expect(skillsMcpSrcFiles.length).toBeGreaterThan(0);

    for (const filePath of skillsMcpSrcFiles) {
      const source = readFileSync(filePath, "utf8");
      const disallowed = findDisallowedSkillsMcpImports(source, filePath);
      expect(disallowed, filePath).toEqual([]);
    }

    expect(
      findDisallowedSkillsMcpImports(
        'import { x } from "../../../apps/server/src/index";',
        "synthetic.ts",
      ),
    ).toEqual(["../../../apps/server/src/index"]);
    expect(
      findDisallowedSkillsMcpImports('import { DatabaseSync } from "node:sqlite";', "synthetic.ts"),
    ).toEqual(["node:sqlite"]);
    expect(findDisallowedSkillsMcpImports('import net from "node:net";', "synthetic.ts")).toEqual([
      "node:net",
    ]);
    expect(findDisallowedSkillsMcpImports('import http from "node:http";', "synthetic.ts")).toEqual(
      ["node:http"],
    );

    const candidateRoots = [
      join(APP_ROOT, "apps/server/src"),
      ...readdirSync(join(APP_ROOT, "packages"), { withFileTypes: true })
        .filter((d) => d.isDirectory())
        .map((d) => join(APP_ROOT, "packages", d.name, "src")),
    ];

    const matchedRelPaths: string[] = [];
    for (const root of candidateRoots) {
      for (const filePath of collectSourceFiles(root)) {
        if (filePath.includes(".test.") || filePath.includes(".spec.")) continue;
        const content = readFileSync(filePath, "utf8");
        if (content.includes("io.modelcontextprotocol/skills")) {
          matchedRelPaths.push(relative(REPO_ROOT, filePath).replaceAll("\\", "/"));
        }
      }
    }
    matchedRelPaths.sort();

    const expectedBaseline = [
      "app/apps/server/src/bots/mcp-client/wire-normalize.ts",
      "app/apps/server/src/bots/p45-wiring/adapters.ts",
      "app/apps/server/src/bots/runtime/skill-staging.ts",
      "app/apps/server/src/extensions/capability-gate.ts",
      "app/apps/server/src/extensions/host.ts",
      "app/apps/server/src/extensions/shim-registry.ts",
      "app/apps/server/src/extensions/unship-guard.ts",
      "app/packages/contracts/src/p5-mcp-ext.ts",
      "app/packages/providers/src/util/envelope-validate.ts",
    ].sort();

    expect(matchedRelPaths).toEqual(expectedBaseline);
  });
});
