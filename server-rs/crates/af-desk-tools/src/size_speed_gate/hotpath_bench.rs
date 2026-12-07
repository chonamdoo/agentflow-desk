use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::hint::black_box;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use af_journey_runner::sandbox::build_sanitized_server_env;
use af_leader_mcp::config::LeaderBridgeConfig;
use af_leader_mcp::tools::LeaderBridgeState;
use af_leader_mcp::transport::serve_stdio;
use af_skill_bundle::fs_no_follow::read_desk_skill_dir_tree_no_follow;
use af_skill_bundle::lock::{SkillLock, read_skill_lock_file, verify_lock_against_repo};
use af_skill_bundle::skill_md::parse_desk_skill_md;
use af_skill_bundle::store::manifest_yaml::validate_manifest_yaml;
use af_skill_bundle::tree::{compute_desk_body_v1, compute_desk_tree_v1, sha256_lower_hex};
use serde_json::{Map, Value, json};

use super::{
    GateArgs, JS_BENCH_TIMEOUT, TimedCommandOutcome, percentile_ms, run_command_with_timeout,
    sanitized_js_env,
};

pub const HOTPATH_KEYS: [&str; 4] = [
    "sanitize_env",
    "frame_rpc",
    "verify_lock",
    "verify_skill_manifest",
];
pub const DEFAULT_HOTPATH_ITERATIONS: usize = 500;
const HOTPATH_SAMPLES: usize = 3;

static HOTPATH_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

const SKILL_NAME: &str = "bench-skill";
const SKILL_VERSION: &str = "1.0.0";
const SKILL_REL_DIR: &str = "skills/desk/bench-skill/1.0.0";

const BENCH_SKILL_MD: &str = concat!(
    "---\n",
    "name: bench-skill\n",
    "description: Deterministic benchmark fixture for skill bundle verification.\n",
    "license: MIT\n",
    "metadata:\n",
    "  version: \"1.0.0\"\n",
    "---\n\n",
    "# Bench Skill\n\n",
    "1. Read only files declared in this bundle.\n",
    "2. Verify SHA-256 digests and manifest constraints deterministically.\n",
    "3. Return structured verification output without modifying state.\n",
);

const BENCH_MANIFEST_YAML: &str = concat!(
    "name: bench-skill\n",
    "version: 1.0.0\n",
    "host_delivery: explicit\n",
    "inject:\n",
    "  - references/guide.md\n",
    "requires_skills:\n",
    "  - qa-summary\n",
    "skip_when:\n",
    "  mode: [doc]\n",
    "  architecture: [none]\n",
    "required_read: true\n",
);

const BENCH_GUIDE_MD: &str = concat!(
    "# Benchmark Reference Guide\n\n",
    "This plain UTF-8 reference file exercises multi-file skill tree hashing, ",
    "inject budget validation, and symlink-safe directory traversal across ",
    "both Rust and JS benchmark harnesses.\n",
);

const RPC_BLOCK: &str = concat!(
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
    "\r\n",
    "\n",
    r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":2,"method":"ping","params":{}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":"req-3","method":"ping","params":{}}"#,
    "\n",
    r#"{"jsonrpc":"1.0","id":4,"method":"ping"}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":5,"method":"unknown/op","params":{}}"#,
    "\n",
);

const SANITIZE_PARENT_ENV: [(&str, &str); 14] = [
    ("TMPDIR", "/tmp/bench"),
    ("LANG", "en_US.UTF-8"),
    ("LC_ALL", "C.UTF-8"),
    ("ANTHROPIC_API_KEY", "sk-ant-bench"),
    ("OPENAI_API_KEY", "sk-openai-bench"),
    ("GEMINI_API_KEY", "gem-bench"),
    ("GOOGLE_API_KEY", "goo-bench"),
    ("CLAUDE_CODE_TOKEN", "tok-claude"),
    ("CODEX_API_KEY", "cdx-bench"),
    ("AGY_SECRET", "agy-bench"),
    ("anthropic_secret", "low-bench"),
    ("PATH", "/usr/bin:/bin"),
    ("HOME", "/Users/bench"),
    ("AWS_SECRET_ACCESS_KEY", "aws-bench"),
];

const SANITIZE_EXTRA_ENV: [(&str, &str); 2] = [
    ("LC_ALL", "C"),
    ("OPENAI_BASE_URL", "http://example.invalid"),
];

const SANITIZE_SANDBOX_ROOT: &str = "/tmp/af-bench-sandbox";

const JS_HOTPATH_HARNESS_MJS: &str = r##"import { createHash } from "node:crypto";
import { closeSync, constants as fsConstants, fstatSync, lstatSync, openSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const iters = Number(process.env.AF_BENCH_ITERS);
const numSamples = Number(process.env.AF_BENCH_SAMPLES || "3");
const repoRoot = process.env.AF_BENCH_REPO_ROOT;
const lockPath = process.env.AF_BENCH_LOCK_PATH;
const skillDir = process.env.AF_BENCH_SKILL_DIR;
const mcpVersion = process.env.AF_BENCH_LEADER_MCP_VERSION;
const sandboxRoot = process.env.AF_BENCH_SANDBOX_ROOT;

const FORBIDDEN_ENV_PREFIXES = ["ANTHROPIC_", "OPENAI_", "GEMINI_", "GOOGLE_", "CLAUDE_", "CODEX_", "AGY_"];
const ALLOWED_PASSTHROUGH_ENV = new Set(["TMPDIR", "LANG", "LC_ALL"]);
const FIXED_SERVER_ENV = [
  ["AFDESK_TEST", "1"],
  ["AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1"],
  ["AFDESK_DISABLE_ROUTINE_SCHEDULER", "1"],
  ["AFDESK_DISABLE_STORAGE_MAINTENANCE", "1"],
  ["NO_PROXY", "127.0.0.1,localhost,::1"],
  ["no_proxy", "127.0.0.1,localhost,::1"],
  ["GIT_CONFIG_GLOBAL", "/dev/null"],
  ["GIT_CONFIG_SYSTEM", "/dev/null"],
  ["GIT_CONFIG_NOSYSTEM", "1"],
  ["GIT_TERMINAL_PROMPT", "0"],
];
const PROXY_KEYS = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"];
const PARENT_ENV = [
  ["TMPDIR", "/tmp/bench"],
  ["LANG", "en_US.UTF-8"],
  ["LC_ALL", "C.UTF-8"],
  ["ANTHROPIC_API_KEY", "sk-ant-bench"],
  ["OPENAI_API_KEY", "sk-openai-bench"],
  ["GEMINI_API_KEY", "gem-bench"],
  ["GOOGLE_API_KEY", "goo-bench"],
  ["CLAUDE_CODE_TOKEN", "tok-claude"],
  ["CODEX_API_KEY", "cdx-bench"],
  ["AGY_SECRET", "agy-bench"],
  ["anthropic_secret", "low-bench"],
  ["PATH", "/usr/bin:/bin"],
  ["HOME", "/Users/bench"],
  ["AWS_SECRET_ACCESS_KEY", "aws-bench"],
];
const EXTRA_ENV = [
  ["LC_ALL", "C"],
  ["OPENAI_BASE_URL", "http://example.invalid"],
];
const MCP_VERSIONS = new Set(["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]);
const RPC_BLOCK =
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}\r\n' +
  "\n" +
  '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}\n' +
  '{"jsonrpc":"2.0","id":2,"method":"ping","params":{}}\n' +
  '{"jsonrpc":"2.0","id":"req-3","method":"ping","params":{}}\n' +
  '{"jsonrpc":"1.0","id":4,"method":"ping"}\n' +
  '{"jsonrpc":"2.0","id":5,"method":"unknown/op","params":{}}\n';

function cmpAscii(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function sha256Hex(buf) {
  return createHash("sha256").update(buf).digest("hex");
}

function sanitizeEnvOnce() {
  const out = new Map();
  for (const [k, v] of PARENT_ENV) {
    const upper = k.toUpperCase();
    if (ALLOWED_PASSTHROUGH_ENV.has(k) && !FORBIDDEN_ENV_PREFIXES.some((p) => upper.startsWith(p))) {
      out.set(k, v);
    }
  }
  for (const [k, v] of EXTRA_ENV) {
    const upper = k.toUpperCase();
    if (ALLOWED_PASSTHROUGH_ENV.has(k) && !FORBIDDEN_ENV_PREFIXES.some((p) => upper.startsWith(p))) {
      out.set(k, v);
    }
  }
  out.set("PATH", `${sandboxRoot}/bin`);
  out.set("HOME", `${sandboxRoot}/home`);
  out.set("AFDESK_DATA_DIR", `${sandboxRoot}/data`);
  out.set("AFDESK_ISOLATED_BIN_DIR", `${sandboxRoot}/bin`);
  out.set("XDG_CONFIG_HOME", `${sandboxRoot}/home/.config`);
  out.set("XDG_CACHE_HOME", `${sandboxRoot}/home/.cache`);
  out.set("XDG_DATA_HOME", `${sandboxRoot}/home/.local/share`);
  for (const [k, v] of FIXED_SERVER_ENV) out.set(k, v);
  for (const k of PROXY_KEYS) out.set(k, "http://127.0.0.1:1");
  return out;
}

function summarizeSanitizeEnv(map) {
  const sorted = {};
  for (const k of Array.from(map.keys()).sort(cmpAscii)) sorted[k] = map.get(k);
  return JSON.stringify(sorted);
}

function isValidRpcId(v) {
  return typeof v === "string" || (typeof v === "number" && Number.isInteger(v));
}

function dispatchRpc(req) {
  if (!req || typeof req !== "object" || Array.isArray(req)) {
    return { error: { code: -32600, message: "Invalid Request" }, id: null, jsonrpc: "2.0" };
  }
  const rawId = Object.prototype.hasOwnProperty.call(req, "id") ? req.id : undefined;
  const eid = rawId !== undefined && isValidRpcId(rawId) ? rawId : null;
  if (req.jsonrpc !== "2.0") {
    return { error: { code: -32600, message: "jsonrpc must be 2.0" }, id: eid, jsonrpc: "2.0" };
  }
  if (typeof req.method !== "string") {
    return { error: { code: -32600, message: "Missing method" }, id: eid, jsonrpc: "2.0" };
  }
  if (rawId === undefined) return null;
  if (!isValidRpcId(rawId)) {
    return { error: { code: -32600, message: "Invalid id" }, id: null, jsonrpc: "2.0" };
  }
  const params = Object.prototype.hasOwnProperty.call(req, "params") ? req.params : {};
  if (!params || typeof params !== "object" || Array.isArray(params)) {
    return { error: { code: -32602, message: "params must be object" }, id: rawId, jsonrpc: "2.0" };
  }
  if (req.method === "initialize") {
    const pv = typeof params.protocolVersion === "string" && MCP_VERSIONS.has(params.protocolVersion)
      ? params.protocolVersion
      : "2025-11-25";
    return {
      id: rawId,
      jsonrpc: "2.0",
      result: {
        capabilities: { tools: { listChanged: false } },
        protocolVersion: pv,
        serverInfo: { name: "af-leader-mcp", version: mcpVersion },
      },
    };
  }
  if (req.method === "ping") {
    return { id: rawId, jsonrpc: "2.0", result: {} };
  }
  return {
    error: { code: -32601, message: `Method not found: ${req.method}` },
    id: rawId,
    jsonrpc: "2.0",
  };
}

function frameRpcStream(rawBytes) {
  const rawStream = rawBytes.toString("utf8");
  let out = "";
  for (const rawLine of rawStream.split("\n")) {
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    const trimmed = line.trim();
    if (!trimmed) continue;
    let resp;
    try {
      const parsed = JSON.parse(trimmed);
      resp = dispatchRpc(parsed);
    } catch (e) {
      resp = { error: { code: -32700, message: `Parse: ${String(e)}` }, id: null, jsonrpc: "2.0" };
    }
    if (resp !== null) {
      out += JSON.stringify(resp) + "\n";
    }
  }
  return Buffer.from(out, "utf8");
}

function summarizeFrameRpc(buf) {
  let lineCount = 0;
  for (let i = 0; i < buf.length; i++) {
    if (buf[i] === 0x0a) lineCount += 1;
  }
  return `${sha256Hex(buf)}|lines=${lineCount}`;
}

function classifySkillRole(relPath) {
  if (relPath === "SKILL.md") return "skill_md";
  if (relPath.startsWith("references/")) return "reference";
  if (relPath.startsWith("scripts/")) return "script";
  return "asset";
}

function computeDeskTreeV1(entries) {
  const sorted = [...entries].sort((a, b) => cmpAscii(a[0], b[0]));
  const arr = sorted.map(([rel, bytes, digest]) => [rel, classifySkillRole(rel), digest, bytes]);
  return sha256Hex(Buffer.from(JSON.stringify(arr), "utf8"));
}

const FORBIDDEN_PATH_SEGMENTS = new Set([".git", ".agent-flow", "agent-flow"]);
const SKILL_NAME_RE = /^[a-z0-9][a-z0-9-]{0,63}$/;
const HEX40_RE = /^[0-9a-f]{40}$/;
const HEX64_RE = /^[0-9a-f]{64}$/;
const HOST_DELIVERIES = new Set(["explicit", "implicit", "none"]);
const SKIP_MODES = new Set(["code", "doc", "general"]);
const ARCHITECTURES = new Set(["none", "custom", "clean", "hexagonal", "fsd", "feature", "compiler", "cli", "library"]);

function unquoteScalar(raw) {
  if ((raw.startsWith('"') && raw.endsWith('"')) || (raw.startsWith("'") && raw.endsWith("'"))) {
    return raw.slice(1, -1);
  }
  return raw;
}

const FORBIDDEN_UNICODE_RE = /[\x00-\x09\x0B-\x1F\x7F\u0080-\u009F\u200B-\u200F\u202A-\u202E\u2060-\u206F\uFEFF]/;

function parseSkillMd(bytes) {
  if ((bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) || bytes.includes(0)) {
    throw new Error("invalid SKILL.md BOM/NUL");
  }
  const text = bytes.toString("utf8");
  if (text.includes("\r")) throw new Error("CRLF forbidden in SKILL.md");
  if (FORBIDDEN_UNICODE_RE.test(text)) throw new Error("forbidden unicode in SKILL.md");
  if (!text.startsWith("---\n")) throw new Error("missing frontmatter open");
  const closeIdx = text.indexOf("\n---\n", 4);
  if (closeIdx < 0) throw new Error("missing frontmatter close");
  const fm = text.slice(4, closeIdx);
  const body = text.slice(closeIdx + 5).trim();
  if (!body) throw new Error("empty skill body");
  if (body.includes("$ARGUMENTS") || /\$\d/.test(body) || body.includes("${ARGUMENTS") || body.includes("!`")) {
    throw new Error("dynamic body syntax forbidden");
  }
  for (const bLine of body.split("\n")) {
    if (bLine.trimStart().startsWith("hooks:")) throw new Error("hooks forbidden");
  }
  let name = "";
  let description = "";
  let license = "";
  let version = "";
  let inMeta = false;
  for (const line of fm.split("\n")) {
    if (!line.trim() || line.trimStart().startsWith("#")) continue;
    if (line.startsWith("  ")) {
      if (!inMeta) throw new Error("unexpected indent");
      const idx = line.indexOf(":");
      const k = line.slice(0, idx).trim();
      const v = unquoteScalar(line.slice(idx + 1).trim());
      if (k === "version") version = v;
      continue;
    }
    inMeta = false;
    const idx = line.indexOf(":");
    const k = line.slice(0, idx).trim();
    const v = line.slice(idx + 1).trim();
    if (k === "metadata") {
      inMeta = true;
      continue;
    }
    if (!["name", "description", "license"].includes(k)) throw new Error(`unknown fm key ${k}`);
    if (k === "name") name = unquoteScalar(v);
    else if (k === "description") description = unquoteScalar(v);
    else if (k === "license") license = unquoteScalar(v);
  }
  if (!SKILL_NAME_RE.test(name) || !description || !license || !version) throw new Error("missing frontmatter fields");
  const bodyBuf = Buffer.from(body, "utf8");
  return { name, version, license, body_sha256: sha256Hex(bodyBuf), body_bytes: bodyBuf.length };
}

function parseManifestYaml(skillName, bytes, releasePaths) {
  const ALLOWED = new Set([
    "name", "version", "attach", "inject", "requires_skills", "also_review",
    "requires", "produces", "cost_hint", "host_delivery", "hosts", "routing",
    "skip_when", "required_read",
  ]);
  const text = bytes.toString("utf8");
  if (FORBIDDEN_UNICODE_RE.test(text)) throw new Error("forbidden unicode in manifest.yaml");
  const lines = text.split("\n");
  const map = {};
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim() || line.trimStart().startsWith("#")) { i += 1; continue; }
    const idx = line.indexOf(":");
    if (idx < 0) throw new Error("bad manifest line");
    const key = line.slice(0, idx).trim();
    if (!ALLOWED.has(key)) throw new Error(`unknown manifest key ${key}`);
    const rest = line.slice(idx + 1).trim();
    if (rest) {
      if (rest.startsWith("[") && rest.endsWith("]")) {
        map[key] = rest.slice(1, -1).split(",").map((s) => unquoteScalar(s.trim())).filter(Boolean);
      } else if (rest === "true" || rest === "false") {
        map[key] = rest === "true";
      } else {
        map[key] = unquoteScalar(rest);
      }
      i += 1;
    } else {
      i += 1;
      const items = [];
      const sub = {};
      let isList = false;
      while (i < lines.length && (lines[i].startsWith("  ") || !lines[i].trim())) {
        const subLine = lines[i];
        i += 1;
        if (!subLine.trim()) continue;
        const t = subLine.trimStart();
        if (t.startsWith("- ")) {
          isList = true;
          items.push(unquoteScalar(t.slice(2).trim()));
        } else {
          const sidx = t.indexOf(":");
          const sk = t.slice(0, sidx).trim();
          const sv = t.slice(sidx + 1).trim();
          if (sv.startsWith("[") && sv.endsWith("]")) {
            sub[sk] = sv.slice(1, -1).split(",").map((s) => unquoteScalar(s.trim())).filter(Boolean);
          } else {
            sub[sk] = unquoteScalar(sv);
          }
        }
      }
      map[key] = isList ? items : sub;
    }
  }
  if (map.name !== undefined && map.name !== skillName) throw new Error("manifest name mismatch");
  if (map.host_delivery !== undefined && !HOST_DELIVERIES.has(map.host_delivery)) throw new Error("bad host_delivery");
  if (map.required_read !== undefined && typeof map.required_read !== "boolean") throw new Error("bad required_read");
  if (Array.isArray(map.requires_skills)) {
    for (const s of map.requires_skills) {
      if (!SKILL_NAME_RE.test(s)) throw new Error("bad requires_skills");
    }
  }
  if (map.skip_when && typeof map.skip_when === "object") {
    for (const [sk, sv] of Object.entries(map.skip_when)) {
      if (!["mode", "architecture", "stacks_any", "stacks_none"].includes(sk) || !Array.isArray(sv)) {
        throw new Error(`bad skip_when ${sk}`);
      }
      if (sk === "mode" && sv.some((v) => !SKIP_MODES.has(v))) throw new Error("bad skip_when.mode");
      if (sk === "architecture" && sv.some((v) => !ARCHITECTURES.has(v))) throw new Error("bad skip_when.architecture");
    }
  }
  const inject = Array.isArray(map.inject) ? map.inject : [];
  for (const p of inject) {
    if (!p || p.startsWith("/") || p.includes("\\") || p.includes("..") || !releasePaths.has(p)) {
      throw new Error(`missing inject path ${p}`);
    }
  }
  return { inject };
}

function verifySkillManifestOnce(files, expectedSkillName) {
  const byPath = new Map(files);
  const paths = new Set(byPath.keys());
  const skillMdBytes = byPath.get("SKILL.md");
  if (!skillMdBytes) throw new Error("missing SKILL.md");
  const parsed = parseSkillMd(skillMdBytes);
  if (parsed.name !== expectedSkillName) throw new Error("name mismatch");
  const manifestBytes = byPath.get("manifest.yaml");
  const summary = manifestBytes ? parseManifestYaml(expectedSkillName, manifestBytes, paths) : { inject: [] };
  const treeEntries = files.map(([rel, bytes]) => [rel, bytes.length, sha256Hex(bytes)]);
  const treeSha = computeDeskTreeV1(treeEntries);
  return {
    body_bytes: parsed.body_bytes,
    body_sha256: parsed.body_sha256,
    inject: summary.inject,
    name: parsed.name,
    tree_sha256: treeSha,
    version: parsed.version,
  };
}

function summarizeSkillManifest(summary) {
  return JSON.stringify(summary);
}

function validateLockStructure(lock) {
  if (lock.schema !== 1 || !Array.isArray(lock.skills)) throw new Error("bad lock");
  const seenSkills = new Set();
  for (const entry of lock.skills) {
    if (!SKILL_NAME_RE.test(entry.id) || entry.tier !== "desk" || seenSkills.has(entry.id)) {
      throw new Error(`bad skill entry ${entry.id}`);
    }
    seenSkills.add(entry.id);
    for (const rel of entry.releases) {
      if (!HEX40_RE.test(rel.source.baseCommit) || rel.tree.algo !== "desk-tree-v1" || !HEX64_RE.test(rel.tree.sha256)) {
        throw new Error("bad release coords");
      }
      if (rel.body.algo !== "desk-body-v1" || !HEX64_RE.test(rel.body.sha256)) throw new Error("bad release body");
      if (rel.source.path !== `skills/desk/${entry.id}/${rel.version}`) throw new Error("bad source path");
    }
  }
}

function readOpenedRegularNoFollowSync(filePath, maxBytes) {
  const flags = fsConstants.O_RDONLY | (fsConstants.O_NOFOLLOW || 0);
  const fd = openSync(filePath, flags);
  try {
    const st = fstatSync(fd);
    if (!st.isFile()) throw new Error(`non-regular ${filePath}`);
    if (st.size > maxBytes) throw new Error(`too large ${filePath}`);
    const data = readFileSync(fd);
    if (data.length > maxBytes) throw new Error(`too large ${filePath}`);
    return data;
  } finally {
    closeSync(fd);
  }
}

function openDirNoFollowSync(dirPath) {
  const flags = fsConstants.O_RDONLY | (fsConstants.O_DIRECTORY || 0) | (fsConstants.O_NOFOLLOW || 0);
  const fd = openSync(dirPath, flags);
  try {
    const st = fstatSync(fd);
    if (!st.isDirectory()) throw new Error(`not directory ${dirPath}`);
  } finally {
    closeSync(fd);
  }
}

function walkExistingDirNoFollowSync(base, relDir) {
  if (!relDir || relDir.startsWith("/") || relDir.includes("\\") || relDir.includes("\0")) {
    throw new Error(`unsafe rel dir ${relDir}`);
  }
  const rootSt = lstatSync(base);
  if (rootSt.isSymbolicLink() || !rootSt.isDirectory()) throw new Error("invalid base dir");
  let cur = base;
  for (const seg of relDir.split("/")) {
    if (!seg || seg === "." || seg === ".." || FORBIDDEN_PATH_SEGMENTS.has(seg.toLowerCase())) {
      throw new Error(`forbidden seg ${seg}`);
    }
    cur = join(cur, seg);
    const st = lstatSync(cur);
    if (st.isSymbolicLink() || !st.isDirectory()) throw new Error(`invalid segment ${cur}`);
  }
  return cur;
}

function readSkillTreeNoFollowSync(dir) {
  const MAX_SKILL_TREE_DEPTH = 16;
  const MAX_FILES = 512;
  const MAX_TOTAL_BYTES = 16 * 1024 * 1024;
  const st = lstatSync(dir);
  if (st.isSymbolicLink() || !st.isDirectory()) throw new Error("invalid skill dir");
  const out = [];
  let totalBytes = 0;
  function walk(cur, prefix, depth) {
    if (depth > MAX_SKILL_TREE_DEPTH) throw new Error("skill tree depth exceeded");
    openDirNoFollowSync(cur);
    const names = readdirSync(cur).sort(cmpAscii);
    for (const name of names) {
      if (!name || name === "." || name === ".." || name.startsWith(".") || FORBIDDEN_PATH_SEGMENTS.has(name.toLowerCase())) {
        throw new Error(`disallowed entry ${name}`);
      }
      const child = join(cur, name);
      const mst = lstatSync(child);
      if (mst.isSymbolicLink()) throw new Error(`symlink rejected ${child}`);
      const rel = prefix ? `${prefix}/${name}` : name;
      if (mst.isDirectory()) {
        walk(child, rel, depth + 1);
      } else if (mst.isFile()) {
        if (out.length >= MAX_FILES) throw new Error("too many files");
        const cap = rel === "SKILL.md" ? 65536 : 100000;
        const data = readOpenedRegularNoFollowSync(child, cap);
        totalBytes += data.length;
        if (totalBytes > MAX_TOTAL_BYTES) throw new Error("release too large");
        out.push([rel, data]);
      } else {
        throw new Error(`non-regular ${child}`);
      }
    }
  }
  walk(dir, "", 0);
  out.sort((a, b) => cmpAscii(a[0], b[0]));
  return out;
}

function verifyLockOnce(root, file) {
  const lock = JSON.parse(readFileSync(file, "utf8"));
  validateLockStructure(lock);
  for (const entry of lock.skills) {
    for (const rel of entry.releases) {
      if (rel.purged) throw new Error("unexpected purged release");
      if (rel.revoked) throw new Error("unexpected revoked release");
      const dir = walkExistingDirNoFollowSync(root, rel.source.path);
      const files = readSkillTreeNoFollowSync(dir);
      const byPath = new Map(files);
      const paths = new Set(byPath.keys());
      const treeEntries = [];
      for (const f of rel.files) {
        const raw = byPath.get(f.relPath);
        if (!raw) throw new Error(`missing file ${f.relPath}`);
        const sha = sha256Hex(raw);
        if (raw.length !== f.bytes || sha !== f.sha256) throw new Error(`digest mismatch ${f.relPath}`);
        treeEntries.push([f.relPath, raw.length, sha]);
      }
      if (files.length !== rel.files.length) throw new Error("unexpected file count");
      const treeSha = computeDeskTreeV1(treeEntries);
      if (treeSha !== rel.tree.sha256) throw new Error("tree mismatch");
      const manifestBytes = byPath.get("manifest.yaml");
      if (manifestBytes) parseManifestYaml(entry.id, manifestBytes, paths);
      const parsed = parseSkillMd(byPath.get("SKILL.md"));
      if (parsed.name !== entry.id || parsed.version !== rel.version || parsed.license !== rel.license) {
        throw new Error("skill identity mismatch");
      }
      if (parsed.body_sha256 !== rel.body.sha256 || parsed.body_bytes !== rel.body.bytes) {
        throw new Error("body mismatch");
      }
    }
  }
  return lock;
}

function summarizeSkillLock(lock) {
  const releases = [];
  for (const entry of lock.skills) {
    for (const rel of entry.releases) {
      releases.push({
        body_sha256: rel.body.sha256,
        file_count: rel.files.length,
        id: entry.id,
        tree_sha256: rel.tree.sha256,
        version: rel.version,
      });
    }
  }
  return JSON.stringify({ releases, schema: lock.schema });
}

function bench(fn, summarize) {
  let last;
  const warmup = Math.min(5, iters);
  for (let w = 0; w < warmup; w++) last = fn();
  const samples = [];
  for (let s = 0; s < numSamples; s++) {
    const t0 = performance.now();
    for (let i = 0; i < iters; i++) last = fn();
    samples.push(performance.now() - t0);
  }
  const out = summarize(last);
  return { samples, out };
}

const rpcWarmBytes = Buffer.from(RPC_BLOCK, "utf8");
const rpcStreamBytes = Buffer.from(RPC_BLOCK.repeat(iters), "utf8");
function benchFrameRpc(streamBytes, summarize) {
  let last = Buffer.alloc(0);
  const warmup = Math.min(3, Math.max(1, Math.floor(iters / 100)));
  for (let w = 0; w < warmup; w++) last = frameRpcStream(rpcWarmBytes);
  const samples = [];
  for (let s = 0; s < numSamples; s++) {
    const t0 = performance.now();
    last = frameRpcStream(streamBytes);
    samples.push(performance.now() - t0);
  }
  const out = summarize(last);
  return { samples, out };
}

const rEnv = bench(sanitizeEnvOnce, summarizeSanitizeEnv);
const rRpc = benchFrameRpc(rpcStreamBytes, summarizeFrameRpc);
const rLock = bench(() => verifyLockOnce(repoRoot, lockPath), summarizeSkillLock);
const rSkill = bench(() => verifySkillManifestOnce(readSkillTreeNoFollowSync(skillDir), "bench-skill"), summarizeSkillManifest);

console.log(JSON.stringify({
  samples: {
    sanitize_env: rEnv.samples,
    frame_rpc: rRpc.samples,
    verify_lock: rLock.samples,
    verify_skill_manifest: rSkill.samples,
  },
  outputs: {
    sanitize_env: rEnv.out,
    frame_rpc: rRpc.out,
    verify_lock: rLock.out,
    verify_skill_manifest: rSkill.out,
  },
}));
"##;

pub fn js_hotpath_harness_source() -> &'static str {
    JS_HOTPATH_HARNESS_MJS
}

#[derive(Debug, Clone, Copy)]
pub struct HotpathTimings {
    pub sanitize_env_ms: f64,
    pub frame_rpc_ms: f64,
    pub verify_lock_ms: f64,
    pub verify_skill_manifest_ms: f64,
}

impl HotpathTimings {
    pub fn get(&self, key: &str) -> Option<f64> {
        match key {
            "sanitize_env" => Some(self.sanitize_env_ms),
            "frame_rpc" => Some(self.frame_rpc_ms),
            "verify_lock" => Some(self.verify_lock_ms),
            "verify_skill_manifest" => Some(self.verify_skill_manifest_ms),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HotpathOutputs {
    pub sanitize_env: String,
    pub frame_rpc: String,
    pub verify_lock: String,
    pub verify_skill_manifest: String,
}

impl HotpathOutputs {
    pub fn get(&self, key: &str) -> Option<&str> {
        match key {
            "sanitize_env" => Some(&self.sanitize_env),
            "frame_rpc" => Some(&self.frame_rpc),
            "verify_lock" => Some(&self.verify_lock),
            "verify_skill_manifest" => Some(&self.verify_skill_manifest),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RustHotpathResult {
    pub timings: HotpathTimings,
    pub expected_outputs: HotpathOutputs,
}

pub struct TempHotpathFixture {
    pub root: PathBuf,
    pub repo_root: PathBuf,
    pub lock_path: PathBuf,
    pub skill_dir: PathBuf,
    pub js_script_path: PathBuf,
    pub leader_mcp_version: String,
}

impl TempHotpathFixture {
    pub fn create(leader_mcp_version: String) -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = HOTPATH_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = env::temp_dir().join(format!(
            "af-desk-hotpath-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let repo_root = root.join("repo");
        let skill_dir = repo_root.join(SKILL_REL_DIR);
        let refs_dir = skill_dir.join("references");
        fs::create_dir_all(&refs_dir).map_err(|e| format!("create {}: {e}", refs_dir.display()))?;

        let skill_md_bytes = BENCH_SKILL_MD.as_bytes();
        let manifest_bytes = BENCH_MANIFEST_YAML.as_bytes();
        let guide_bytes = BENCH_GUIDE_MD.as_bytes();

        fs::write(skill_dir.join("SKILL.md"), skill_md_bytes)
            .and_then(|()| fs::write(skill_dir.join("manifest.yaml"), manifest_bytes))
            .and_then(|()| fs::write(refs_dir.join("guide.md"), guide_bytes))
            .map_err(|e| format!("write skill fixture files: {e}"))?;

        let files_meta = [
            (
                "SKILL.md",
                sha256_lower_hex(skill_md_bytes),
                skill_md_bytes.len() as u64,
            ),
            (
                "manifest.yaml",
                sha256_lower_hex(manifest_bytes),
                manifest_bytes.len() as u64,
            ),
            (
                "references/guide.md",
                sha256_lower_hex(guide_bytes),
                guide_bytes.len() as u64,
            ),
        ];
        let tree_entries: Vec<(String, u64, String)> = files_meta
            .iter()
            .map(|(rel, sha, bytes)| ((*rel).to_string(), *bytes, sha.clone()))
            .collect();
        let tree_sha = compute_desk_tree_v1(&tree_entries);
        let parsed_md = parse_desk_skill_md(skill_md_bytes)
            .map_err(|e| format!("parse bench SKILL.md: {e}"))?;
        let (body_sha, body_bytes) = compute_desk_body_v1(&parsed_md.instructions_md);

        let lock_files_json: Vec<Value> = files_meta
            .iter()
            .map(|(rel, sha, bytes)| {
                json!({
                    "relPath": rel,
                    "sha256": sha,
                    "bytes": bytes,
                })
            })
            .collect();
        let lock_doc = json!({
            "schema": 1,
            "skills": [
                {
                    "id": SKILL_NAME,
                    "tier": "desk",
                    "releases": [
                        {
                            "version": SKILL_VERSION,
                            "source": {
                                "path": SKILL_REL_DIR,
                                "baseCommit": "0123456789abcdef0123456789abcdef01234567",
                            },
                            "files": lock_files_json,
                            "tree": {
                                "algo": "desk-tree-v1",
                                "sha256": tree_sha,
                            },
                            "body": {
                                "algo": "desk-body-v1",
                                "sha256": body_sha,
                                "bytes": body_bytes,
                            },
                            "toolPolicy": [],
                            "license": "MIT",
                            "provenance": {
                                "origin": "agentflow-desk",
                                "upstream": Value::Null,
                            },
                            "revoked": false,
                        }
                    ],
                }
            ],
        });
        let lock_path = repo_root.join("skills/skills.lock.json");
        let lock_bytes = serde_json::to_vec_pretty(&lock_doc)
            .map_err(|e| format!("serialize skills.lock.json: {e}"))?;
        fs::write(&lock_path, &lock_bytes)
            .map_err(|e| format!("write {}: {e}", lock_path.display()))?;

        let js_script_path = root.join("hotpath-bench.mjs");
        fs::write(&js_script_path, JS_HOTPATH_HARNESS_MJS.as_bytes())
            .map_err(|e| format!("write {}: {e}", js_script_path.display()))?;

        Ok(Self {
            root,
            repo_root,
            lock_path,
            skill_dir,
            js_script_path,
            leader_mcp_version,
        })
    }
}

impl Drop for TempHotpathFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn probe_leader_mcp_version(state: &LeaderBridgeState) -> Result<String, String> {
    let init_req = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}
"#;
    let mut out = Vec::new();
    serve_stdio(state, Cursor::new(init_req), &mut out)
        .map_err(|e| format!("probe af-leader-mcp version: {e}"))?;
    let val: Value =
        serde_json::from_slice(&out).map_err(|e| format!("parse af-leader-mcp init: {e}"))?;
    val.get("result")
        .and_then(|r| r.get("serverInfo"))
        .and_then(|s| s.get("version"))
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| "af-leader-mcp initialize missing serverInfo.version".to_string())
}

fn measure_rust_sanitize_env(iterations: usize) -> Result<(f64, String), String> {
    let parent_env: Vec<(String, String)> = SANITIZE_PARENT_ENV
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let extra_env: Vec<(String, String)> = SANITIZE_EXTRA_ENV
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let sandbox_root = Path::new(SANITIZE_SANDBOX_ROOT);
    let warmup = iterations.min(5);
    for _ in 0..warmup {
        let map = build_sanitized_server_env(
            black_box(parent_env.iter().cloned()),
            black_box(&extra_env),
            sandbox_root,
        );
        black_box(map.len());
    }
    let mut last_map = BTreeMap::new();
    let mut samples = [0.0f64; HOTPATH_SAMPLES];
    for slot in &mut samples {
        let t0 = Instant::now();
        for _ in 0..iterations {
            last_map = build_sanitized_server_env(
                black_box(parent_env.iter().cloned()),
                black_box(&extra_env),
                sandbox_root,
            );
            black_box(last_map.len());
        }
        *slot = t0.elapsed().as_secs_f64() * 1000.0;
    }
    let median = percentile_ms(&samples, 0.50).ok_or("no sanitize_env samples")?;
    let canonical =
        serde_json::to_string(&last_map).map_err(|e| format!("serialize sanitize_env: {e}"))?;
    Ok((median, canonical))
}

fn measure_rust_frame_rpc(
    state: &LeaderBridgeState,
    iterations: usize,
) -> Result<(f64, String), String> {
    let stream = RPC_BLOCK.repeat(iterations);
    let stream_bytes = stream.as_bytes();
    let warmup = (iterations / 100).clamp(1, 3);
    let mut warm_buf = Vec::with_capacity(4096);
    for _ in 0..warmup {
        warm_buf.clear();
        serve_stdio(state, Cursor::new(RPC_BLOCK.as_bytes()), &mut warm_buf)
            .map_err(|e| format!("frame_rpc warmup: {e}"))?;
        black_box(warm_buf.len());
    }

    let mut last_out = Vec::with_capacity(stream_bytes.len());
    let mut samples = [0.0f64; HOTPATH_SAMPLES];
    for slot in &mut samples {
        last_out.clear();
        let t0 = Instant::now();
        serve_stdio(state, Cursor::new(black_box(stream_bytes)), &mut last_out)
            .map_err(|e| format!("frame_rpc serve_stdio: {e}"))?;
        black_box(last_out.len());
        *slot = t0.elapsed().as_secs_f64() * 1000.0;
    }
    let median = percentile_ms(&samples, 0.50).ok_or("no frame_rpc samples")?;
    let line_count = last_out.iter().filter(|&&b| b == b'\n').count();
    let digest = sha256_lower_hex(&last_out);
    Ok((median, format!("{digest}|lines={line_count}")))
}

fn summarize_skill_lock(lock: &SkillLock) -> Result<String, String> {
    let mut releases = Vec::new();
    for entry in &lock.skills {
        for rel in &entry.releases {
            releases.push(json!({
                "body_sha256": rel.body.sha256,
                "file_count": rel.files.len(),
                "id": entry.id,
                "tree_sha256": rel.tree.sha256,
                "version": rel.version,
            }));
        }
    }
    serde_json::to_string(&json!({
        "releases": releases,
        "schema": lock.schema,
    }))
    .map_err(|e| format!("serialize verify_lock summary: {e}"))
}

fn measure_rust_verify_lock(
    fixture: &TempHotpathFixture,
    iterations: usize,
) -> Result<(f64, String), String> {
    let warmup = iterations.min(5);
    for _ in 0..warmup {
        let lock = read_skill_lock_file(black_box(&fixture.lock_path))
            .map_err(|e| format!("verify_lock warmup read: {e}"))?;
        verify_lock_against_repo(black_box(&fixture.repo_root), &lock, None)
            .map_err(|e| format!("verify_lock warmup check: {e}"))?;
    }
    let mut last_lock = None;
    let mut samples = [0.0f64; HOTPATH_SAMPLES];
    for slot in &mut samples {
        let t0 = Instant::now();
        for _ in 0..iterations {
            let lock = read_skill_lock_file(black_box(&fixture.lock_path))
                .map_err(|e| format!("verify_lock read: {e}"))?;
            verify_lock_against_repo(black_box(&fixture.repo_root), &lock, None)
                .map_err(|e| format!("verify_lock check: {e}"))?;
            last_lock = Some(lock);
        }
        *slot = t0.elapsed().as_secs_f64() * 1000.0;
    }
    let median = percentile_ms(&samples, 0.50).ok_or("no verify_lock samples")?;
    let summary = summarize_skill_lock(last_lock.as_ref().ok_or("missing lock result")?)?;
    Ok((median, summary))
}

struct VerifiedSkillSummary {
    body_bytes: usize,
    body_sha256: String,
    inject: Vec<String>,
    name: String,
    tree_sha256: String,
    version: String,
}

fn run_verify_skill_manifest_once(
    tree_files: &[(String, Vec<u8>)],
) -> Result<VerifiedSkillSummary, String> {
    let mut release_paths = BTreeSet::new();
    let mut skill_md_bytes: Option<&[u8]> = None;
    let mut manifest_bytes: Option<&[u8]> = None;
    let mut tree_entries = Vec::with_capacity(tree_files.len());
    for (rel, bytes) in tree_files {
        release_paths.insert(rel.as_str());
        if rel == "SKILL.md" {
            skill_md_bytes = Some(bytes.as_slice());
        } else if rel == "manifest.yaml" {
            manifest_bytes = Some(bytes.as_slice());
        }
        tree_entries.push((rel.clone(), bytes.len() as u64, sha256_lower_hex(bytes)));
    }
    let parsed_md = parse_desk_skill_md(skill_md_bytes.ok_or("missing SKILL.md")?)
        .map_err(|e| format!("verify_skill_manifest parse SKILL.md: {e}"))?;
    if parsed_md.name != SKILL_NAME {
        return Err(format!(
            "verify_skill_manifest name mismatch: {}",
            parsed_md.name
        ));
    }
    let inject = match manifest_bytes {
        Some(raw) => {
            validate_manifest_yaml(SKILL_NAME, raw, &release_paths)
                .map_err(|e| format!("verify_skill_manifest validate manifest.yaml: {e}"))?
                .inject
        }
        None => Vec::new(),
    };
    let tree_sha256 = compute_desk_tree_v1(&tree_entries);
    Ok(VerifiedSkillSummary {
        body_bytes: parsed_md.body_bytes,
        body_sha256: parsed_md.body_sha256,
        inject,
        name: parsed_md.name,
        tree_sha256,
        version: parsed_md.version,
    })
}

fn measure_rust_verify_skill_manifest(
    fixture: &TempHotpathFixture,
    iterations: usize,
) -> Result<(f64, String), String> {
    let warmup = iterations.min(5);
    for _ in 0..warmup {
        let tree_files = read_desk_skill_dir_tree_no_follow(black_box(&fixture.skill_dir))
            .map_err(|e| format!("verify_skill_manifest tree read: {e}"))?;
        let out = run_verify_skill_manifest_once(black_box(&tree_files))?;
        black_box(out);
    }
    let mut last_out = None;
    let mut samples = [0.0f64; HOTPATH_SAMPLES];
    for slot in &mut samples {
        let t0 = Instant::now();
        for _ in 0..iterations {
            let tree_files = read_desk_skill_dir_tree_no_follow(black_box(&fixture.skill_dir))
                .map_err(|e| format!("verify_skill_manifest tree read: {e}"))?;
            let out = run_verify_skill_manifest_once(black_box(&tree_files))?;
            black_box(&out);
            last_out = Some(out);
        }
        *slot = t0.elapsed().as_secs_f64() * 1000.0;
    }
    let median = percentile_ms(&samples, 0.50).ok_or("no verify_skill_manifest samples")?;
    let summary = last_out.ok_or("missing verify_skill_manifest output")?;
    let canonical = serde_json::to_string(&json!({
        "body_bytes": summary.body_bytes,
        "body_sha256": summary.body_sha256,
        "inject": summary.inject,
        "name": summary.name,
        "tree_sha256": summary.tree_sha256,
        "version": summary.version,
    }))
    .map_err(|e| format!("serialize verify_skill_manifest: {e}"))?;
    Ok((median, canonical))
}

pub fn run_rust_hotpaths_with_fixture(
    fixture: &TempHotpathFixture,
    state: &LeaderBridgeState,
    iterations: usize,
) -> Result<RustHotpathResult, String> {
    if iterations == 0 {
        return Err("hotpath iterations must be >= 1".to_string());
    }
    let (sanitize_env_ms, sanitize_env) = measure_rust_sanitize_env(iterations)?;
    let (frame_rpc_ms, frame_rpc) = measure_rust_frame_rpc(state, iterations)?;
    let (verify_lock_ms, verify_lock) = measure_rust_verify_lock(fixture, iterations)?;
    let (verify_skill_manifest_ms, verify_skill_manifest) =
        measure_rust_verify_skill_manifest(fixture, iterations)?;

    Ok(RustHotpathResult {
        timings: HotpathTimings {
            sanitize_env_ms,
            frame_rpc_ms,
            verify_lock_ms,
            verify_skill_manifest_ms,
        },
        expected_outputs: HotpathOutputs {
            sanitize_env,
            frame_rpc,
            verify_lock,
            verify_skill_manifest,
        },
    })
}

pub fn run_rust_hotpaths(iterations: usize) -> Result<RustHotpathResult, String> {
    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    let mcp_version = probe_leader_mcp_version(&state)?;
    let fixture = TempHotpathFixture::create(mcp_version)?;
    run_rust_hotpaths_with_fixture(&fixture, &state, iterations)
}

fn require_valid_timing(obj: &Map<String, Value>, key: &str, runtime: &str) -> Result<f64, String> {
    let val = obj
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("hotpath-gate FAIL: {runtime} output missing timing for {key}"))?;
    if !val.is_finite() || val <= 0.0 {
        return Err(format!(
            "hotpath-gate FAIL: {runtime} invalid timing for {key}: {val}"
        ));
    }
    Ok(val)
}

fn require_valid_timing_or_samples(val: &Value, key: &str, runtime: &str) -> Result<f64, String> {
    if let Some(samples_obj) = val.get("samples").and_then(Value::as_object) {
        let arr = samples_obj
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| {
                format!("hotpath-gate FAIL: {runtime} output missing samples for {key}")
            })?;
        if arr.len() != HOTPATH_SAMPLES {
            return Err(format!(
                "hotpath-gate FAIL: {runtime} unexpected sample count for {key}: {}",
                arr.len()
            ));
        }
        let mut parsed = Vec::with_capacity(arr.len());
        for item in arr {
            let v = item.as_f64().ok_or_else(|| {
                format!("hotpath-gate FAIL: {runtime} non-numeric sample for {key}")
            })?;
            if !v.is_finite() || v <= 0.0 {
                return Err(format!(
                    "hotpath-gate FAIL: {runtime} invalid timing for {key}: {v}"
                ));
            }
            parsed.push(v);
        }
        return percentile_ms(&parsed, 0.50)
            .ok_or_else(|| format!("hotpath-gate FAIL: {runtime} empty samples for {key}"));
    }
    let timings = val
        .get("timings")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("hotpath-gate FAIL: {runtime} missing timings object"))?;
    require_valid_timing(timings, key, runtime)
}

pub fn parse_js_hotpath_output(
    stdout: &[u8],
    expected: &HotpathOutputs,
    runtime: &str,
) -> Result<HotpathTimings, String> {
    let text = String::from_utf8_lossy(stdout);
    let last_line = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| format!("hotpath-gate FAIL: {runtime} produced empty output"))?;
    let val: Value = serde_json::from_str(last_line.trim())
        .map_err(|e| format!("hotpath-gate FAIL: {runtime} invalid JSON: {e}"))?;
    let outputs = val
        .get("outputs")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("hotpath-gate FAIL: {runtime} missing outputs object"))?;

    for key in HOTPATH_KEYS {
        let actual_out = outputs
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("hotpath-gate FAIL: {runtime} missing output for {key}"))?;
        let expected_out = expected
            .get(key)
            .ok_or_else(|| format!("internal error: missing expected output for {key}"))?;
        if actual_out != expected_out {
            let exp_sha = sha256_lower_hex(expected_out.as_bytes());
            let act_sha = sha256_lower_hex(actual_out.as_bytes());
            return Err(format!(
                "hotpath-gate FAIL: {runtime} {key} parity mismatch (expected sha256={exp_sha}, got sha256={act_sha})"
            ));
        }
    }

    Ok(HotpathTimings {
        sanitize_env_ms: require_valid_timing_or_samples(&val, "sanitize_env", runtime)?,
        frame_rpc_ms: require_valid_timing_or_samples(&val, "frame_rpc", runtime)?,
        verify_lock_ms: require_valid_timing_or_samples(&val, "verify_lock", runtime)?,
        verify_skill_manifest_ms: require_valid_timing_or_samples(
            &val,
            "verify_skill_manifest",
            runtime,
        )?,
    })
}

pub fn validate_rust_hotpaths_faster_than_js(
    runtime: &str,
    rust: &HotpathTimings,
    js: &HotpathTimings,
) -> Result<Vec<String>, String> {
    let mut summary = Vec::with_capacity(HOTPATH_KEYS.len());
    let mut first_err: Option<String> = None;
    for key in HOTPATH_KEYS {
        let rust_ms = rust
            .get(key)
            .ok_or_else(|| format!("missing rust timing for {key}"))?;
        let js_ms = js
            .get(key)
            .ok_or_else(|| format!("missing {runtime} timing for {key}"))?;
        if !rust_ms.is_finite() || rust_ms <= 0.0 {
            first_err.get_or_insert_with(|| {
                format!("hotpath-gate FAIL: invalid rust timing for {key} ({rust_ms} ms)")
            });
            summary.push(format!("{key} {rust_ms}ms vs {js_ms}ms (invalid)"));
            continue;
        }
        if !js_ms.is_finite() || js_ms <= 0.0 {
            first_err.get_or_insert_with(|| {
                format!("hotpath-gate FAIL: invalid {runtime} timing for {key} ({js_ms} ms)")
            });
            summary.push(format!("{key} {rust_ms}ms vs {js_ms}ms (invalid)"));
            continue;
        }
        if rust_ms >= js_ms {
            first_err.get_or_insert_with(|| {
                format!(
                    "hotpath-gate FAIL: rust {key} ({rust_ms:.4}ms) is not strictly faster than {runtime} ({js_ms:.4}ms)"
                )
            });
            summary.push(format!("{key} {rust_ms:.4}ms >= {js_ms:.4}ms"));
            continue;
        }
        let speedup = js_ms / rust_ms;
        summary.push(format!(
            "{key} {rust_ms:.4}ms < {js_ms:.4}ms ({speedup:.2}x)"
        ));
    }
    if let Some(err) = first_err {
        return Err(format!("{err} [{}]", summary.join(", ")));
    }
    Ok(summary)
}

pub fn sanitized_js_bench_env() -> BTreeMap<String, String> {
    sanitized_js_env()
}

pub fn measure_js_hotpaths_via_process(
    program: &str,
    fixture: &TempHotpathFixture,
    expected: &HotpathOutputs,
    iterations: usize,
    base_env: &BTreeMap<String, String>,
) -> Result<Option<HotpathTimings>, String> {
    let mut child_env = base_env.clone();
    child_env.insert("AF_BENCH_ITERS".to_string(), iterations.to_string());
    child_env.insert("AF_BENCH_SAMPLES".to_string(), HOTPATH_SAMPLES.to_string());
    child_env.insert(
        "AF_BENCH_REPO_ROOT".to_string(),
        fixture.repo_root.display().to_string(),
    );
    child_env.insert(
        "AF_BENCH_LOCK_PATH".to_string(),
        fixture.lock_path.display().to_string(),
    );
    child_env.insert(
        "AF_BENCH_SKILL_DIR".to_string(),
        fixture.skill_dir.display().to_string(),
    );
    child_env.insert(
        "AF_BENCH_LEADER_MCP_VERSION".to_string(),
        fixture.leader_mcp_version.clone(),
    );
    child_env.insert(
        "AF_BENCH_SANDBOX_ROOT".to_string(),
        SANITIZE_SANDBOX_ROOT.to_string(),
    );
    let script_arg = fixture.js_script_path.display().to_string();
    let args = [script_arg.as_str()];

    match run_command_with_timeout(program, &args, &child_env, JS_BENCH_TIMEOUT) {
        TimedCommandOutcome::Missing => Ok(None),
        TimedCommandOutcome::TimedOut => Err(format!(
            "hotpath-gate FAIL: {program} hotpath bench timed out"
        )),
        TimedCommandOutcome::SpawnFailed(e) => {
            Err(format!("hotpath-gate FAIL: {program} spawn failed: {e}"))
        }
        TimedCommandOutcome::Completed { status, stdout } => {
            if !status.success() {
                return Err(format!(
                    "hotpath-gate FAIL: {program} exited with status {status}"
                ));
            }
            parse_js_hotpath_output(&stdout, expected, program).map(Some)
        }
    }
}

pub fn check_js_hotpaths_gate_with<F>(
    parsed: &GateArgs,
    iterations: usize,
    rust_timings: &HotpathTimings,
    stdout: &mut dyn Write,
    mut measure_runtime: F,
) -> Result<(), String>
where
    F: FnMut(&str) -> Result<Option<HotpathTimings>, String>,
{
    let runtimes = [
        ("bun", parsed.allow_missing_bun),
        ("node", parsed.allow_missing_node),
    ];
    let mut compared_any = false;
    for (prog, allow_missing) in runtimes {
        let Some(js_timings) = measure_runtime(prog)? else {
            if parsed.strict || !allow_missing {
                return Err(format!(
                    "hotpath-gate FAIL: {prog} unavailable to verify strict Rust < {prog} 4-path hotpaths"
                ));
            }
            let _ = writeln!(
                stdout,
                "hotpath-gate NOTE: {prog} unavailable locally; skipped {prog} 4-path comparison"
            );
            continue;
        };
        compared_any = true;
        let parts = validate_rust_hotpaths_faster_than_js(prog, rust_timings, &js_timings)?;
        let _ = writeln!(
            stdout,
            "hotpath-gate PASS: rust vs {prog}: {} [iterations={iterations}, parity=4/4]",
            parts.join(", ")
        );
    }
    if !compared_any {
        return Err(
            "hotpath-gate FAIL: no JS runtime (bun or node) available for 4-path hotpath gate"
                .to_string(),
        );
    }
    Ok(())
}

pub fn check_js_hotpaths_gate(parsed: &GateArgs, stdout: &mut dyn Write) -> Result<(), String> {
    let iterations = parsed
        .hotpath_iterations
        .unwrap_or(DEFAULT_HOTPATH_ITERATIONS);
    let state = LeaderBridgeState::new(LeaderBridgeConfig::from_env());
    let mcp_version = probe_leader_mcp_version(&state)?;
    let fixture = TempHotpathFixture::create(mcp_version)?;
    let rust_res = run_rust_hotpaths_with_fixture(&fixture, &state, iterations)?;
    let js_env = sanitized_js_env();

    check_js_hotpaths_gate_with(parsed, iterations, &rust_res.timings, stdout, |prog| {
        measure_js_hotpaths_via_process(
            prog,
            &fixture,
            &rust_res.expected_outputs,
            iterations,
            &js_env,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_timings(base: f64) -> HotpathTimings {
        HotpathTimings {
            sanitize_env_ms: base,
            frame_rpc_ms: base * 1.1,
            verify_lock_ms: base * 1.2,
            verify_skill_manifest_ms: base * 1.3,
        }
    }

    fn sample_outputs() -> HotpathOutputs {
        HotpathOutputs {
            sanitize_env: "{\"a\":\"1\"}".to_string(),
            frame_rpc: "abc|lines=5".to_string(),
            verify_lock: "{\"schema\":1}".to_string(),
            verify_skill_manifest: "{\"name\":\"bench-skill\"}".to_string(),
        }
    }

    #[test]
    fn rust_live_hotpaths_produce_canonical_outputs_and_positive_timings() {
        let res = run_rust_hotpaths(10).expect("run rust hotpaths");
        for key in HOTPATH_KEYS {
            let ms = res.timings.get(key).expect("timing");
            assert!(ms.is_finite() && ms > 0.0, "{key} timing invalid: {ms}");
            let out = res.expected_outputs.get(key).expect("output");
            assert!(!out.is_empty(), "{key} output must be non-empty");
        }
        assert!(res.expected_outputs.frame_rpc.ends_with("|lines=50"));
        assert!(
            !res.expected_outputs
                .sanitize_env
                .contains("ANTHROPIC_API_KEY")
        );
        assert!(
            !res.expected_outputs
                .sanitize_env
                .contains("OPENAI_BASE_URL")
        );
        assert!(
            res.expected_outputs
                .sanitize_env
                .contains("\"LC_ALL\":\"C\"")
        );
    }

    #[test]
    fn parse_js_hotpath_output_accepts_parity_and_rejects_bad_inputs() {
        let exp = sample_outputs();
        let ok_line = serde_json::to_string(&json!({
            "timings": {
                "sanitize_env": 2.5,
                "frame_rpc": 3.0,
                "verify_lock": 4.0,
                "verify_skill_manifest": 5.0,
            },
            "outputs": {
                "sanitize_env": exp.sanitize_env,
                "frame_rpc": exp.frame_rpc,
                "verify_lock": exp.verify_lock,
                "verify_skill_manifest": exp.verify_skill_manifest,
            }
        }))
        .expect("json");
        let parsed = parse_js_hotpath_output(ok_line.as_bytes(), &exp, "bun").expect("valid");
        assert_eq!(parsed.sanitize_env_ms, 2.5);

        let err_empty = parse_js_hotpath_output(b"", &exp, "bun").expect_err("empty");
        assert!(err_empty.contains("empty output"), "{err_empty}");

        let err_json = parse_js_hotpath_output(b"{bad", &exp, "node").expect_err("json");
        assert!(err_json.contains("invalid JSON"), "{err_json}");

        for key in HOTPATH_KEYS {
            let mut outputs = json!({
                "sanitize_env": exp.sanitize_env,
                "frame_rpc": exp.frame_rpc,
                "verify_lock": exp.verify_lock,
                "verify_skill_manifest": exp.verify_skill_manifest,
            });
            outputs[key] = json!("tampered");
            let payload = serde_json::to_string(&json!({
                "timings": {
                    "sanitize_env": 2.5,
                    "frame_rpc": 3.0,
                    "verify_lock": 4.0,
                    "verify_skill_manifest": 5.0,
                },
                "outputs": outputs,
            }))
            .expect("json");
            let err = parse_js_hotpath_output(payload.as_bytes(), &exp, "bun").expect_err("parity");
            assert!(err.contains("parity mismatch"), "{err}");
            assert!(err.contains(key), "{err}");
        }

        for bad_val in [json!(0.0), json!(-1.0), json!("not-a-number")] {
            let payload = serde_json::to_string(&json!({
                "timings": {
                    "sanitize_env": bad_val,
                    "frame_rpc": 3.0,
                    "verify_lock": 4.0,
                    "verify_skill_manifest": 5.0,
                },
                "outputs": {
                    "sanitize_env": exp.sanitize_env,
                    "frame_rpc": exp.frame_rpc,
                    "verify_lock": exp.verify_lock,
                    "verify_skill_manifest": exp.verify_skill_manifest,
                }
            }))
            .expect("json");
            assert!(parse_js_hotpath_output(payload.as_bytes(), &exp, "bun").is_err());
        }
    }

    #[test]
    fn validate_rust_hotpaths_rejects_slower_equal_and_non_finite() {
        let rust = sample_timings(1.0);
        let js = sample_timings(2.0);
        let ok = validate_rust_hotpaths_faster_than_js("bun", &rust, &js).expect("pass");
        assert_eq!(ok.len(), 4);

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.5] {
            let mut bad_rust = rust;
            bad_rust.verify_lock_ms = bad;
            let err_r =
                validate_rust_hotpaths_faster_than_js("bun", &bad_rust, &js).expect_err("bad rust");
            assert!(err_r.contains("invalid rust timing"), "{err_r}");

            let mut bad_js = js;
            bad_js.frame_rpc_ms = bad;
            let err_j =
                validate_rust_hotpaths_faster_than_js("node", &rust, &bad_js).expect_err("bad js");
            assert!(err_j.contains("invalid node timing"), "{err_j}");
        }

        for key in HOTPATH_KEYS {
            let mut equal_js = js;
            match key {
                "sanitize_env" => equal_js.sanitize_env_ms = rust.sanitize_env_ms,
                "frame_rpc" => equal_js.frame_rpc_ms = rust.frame_rpc_ms,
                "verify_lock" => equal_js.verify_lock_ms = rust.verify_lock_ms,
                _ => equal_js.verify_skill_manifest_ms = rust.verify_skill_manifest_ms,
            }
            let err =
                validate_rust_hotpaths_faster_than_js("bun", &rust, &equal_js).expect_err("equal");
            assert!(err.contains("not strictly faster"), "{err}");
            assert!(err.contains(key), "{err}");
        }
    }

    #[test]
    fn check_js_hotpaths_gate_with_respects_strict_and_allow_missing_flags() {
        let rust = sample_timings(1.0);
        let strict_args = GateArgs {
            strict: true,
            allow_missing_bun: true,
            allow_missing_node: true,
            ..GateArgs::default()
        };
        let mut out = Vec::new();
        let err = check_js_hotpaths_gate_with(&strict_args, 10, &rust, &mut out, |_| Ok(None))
            .expect_err("strict missing");
        assert!(err.contains("bun unavailable"), "{err}");

        let skip_bun_args = GateArgs {
            allow_missing_bun: true,
            ..GateArgs::default()
        };
        out.clear();
        check_js_hotpaths_gate_with(&skip_bun_args, 10, &rust, &mut out, |prog| {
            if prog == "bun" {
                Ok(None)
            } else {
                Ok(Some(sample_timings(2.0)))
            }
        })
        .expect("node passes when bun allowed missing");
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("hotpath-gate NOTE: bun unavailable"),
            "{text}"
        );
        assert!(text.contains("hotpath-gate PASS: rust vs node"), "{text}");

        let both_missing = GateArgs {
            allow_missing_bun: true,
            allow_missing_node: true,
            ..GateArgs::default()
        };
        out.clear();
        let err_both =
            check_js_hotpaths_gate_with(&both_missing, 10, &rust, &mut out, |_| Ok(None))
                .expect_err("both missing");
        assert!(err_both.contains("no JS runtime"), "{err_both}");
    }
}
