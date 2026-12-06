use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hint::black_box;
use std::io::{Cursor, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use crate::egress_ip;
use crate::env;
use crate::envelope;
use crate::error::{ExecError, ExecResult};
use crate::harness;
use crate::json::JsonValue;
use crate::lock::{self, VerifyLockRequest};
use crate::mcp_redact;
use crate::rpc;
use crate::scope;
use crate::sha256;
use crate::shim_report;
use crate::skill_manifest;

const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(15);

const HOTPATH_KEYS: [&str; 12] = [
    "sha256",
    "sanitize_env",
    "frame_rpc",
    "check_scope",
    "resolve_harness",
    "verify_lock",
    "verify_skill_manifest",
    "redact_mcp_target",
    "shim_report",
    "validate_envelope",
    "subscription_step",
    "check_egress_ip",
];

const STRICT_JS_HOTPATH_KEYS: [&str; 7] = [
    "sha256",
    "sanitize_env",
    "frame_rpc",
    "verify_lock",
    "verify_skill_manifest",
    "redact_mcp_target",
    "subscription_step",
];

const FRAME_RPC_SAMPLE: &str = concat!(
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","method":"session/update","params":{"text":"hello"}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#,
    "\n"
);

const REDACT_MCP_SAMPLE: &str = r#"{"capability":"io.modelcontextprotocol/files","event":"upload","bytes":2048,"status_class":"2xx","code":"ok","url":"https://storage.example.com/upload?sig=secret","headers":{"Authorization":"Bearer tok"},"requestState":"state"}"#;

const SUBSCRIPTION_STEP_SAMPLE: &str = r#"{"state":"open","event":"abort"}"#;

const JS_HOTPATH_HARNESS_MJS: &str = concat!(
    r#"import { createHash } from "node:crypto";"#,
    "\n",
    r#"import { closeSync, constants as fsConstants, createReadStream, fstatSync, openSync, readFileSync, readSync, realpathSync, statSync } from "node:fs";"#,
    "\n",
    r#"import { access, readFile, realpath, stat } from "node:fs/promises";"#,
    "\n",
    r#"import { isAbsolute, join, sep } from "node:path";"#,
    "\n",
    r#"import { pathToFileURL } from "node:url";"#,
    "\n",
    r#"const { sha256HexUtf8 } = await import(pathToFileURL(process.env.AF_BENCH_TS_PATH).href);"#,
    "\n",
    r#"const iters = Number(process.env.AF_BENCH_ITERS);"#,
    "\n",
    r#"const lockRoot = process.env.AF_BENCH_LOCK_ROOT;"#,
    "\n",
    r#"const skillRoot = process.env.AF_BENCH_SKILL_ROOT;"#,
    "\n",
    r#"const BLOCKED_EXACT = new Set(["ELECTRON_RUN_AS_NODE","DBUS_SESSION_BUS_ADDRESS","AF_HUMAN_SURFACE","AF_HOST_SESSION","AF_CGROUP_ROOT"]);"#,
    "\n",
    r#"const SECRET_SUFFIX_RE = /_(?:KEY|SECRET|TOKEN|PASSWORD|PASS|CREDENTIAL|CREDENTIALS|AUTH)$/i;"#,
    "\n",
    r#"const ALLOWED_PREFIX_RE = /^(?:LC|XDG|AGENT_FLOW)_[A-Za-z0-9_]+$/i;"#,
    "\n",
    r#"const ALLOWED_EXACT = new Set(["CI","OS","TZ","PWD","TMP","HOME","LANG","PATH","TEMP","TERM","USER","PAGER","SHELL","SHLVL","AF_RUN","EDITOR","OLDPWD","TMPDIR","VISUAL","WINDIR","APPDATA","COMSPEC","DISPLAY","LOGNAME","PATHEXT","AGY_HOME","CLICOLOR","HOMEPATH","LANGUAGE","NODE_ENV","NO_COLOR","USERNAME","AF_RUN_ID","COLORTERM","HOMEDRIVE","PNPM_HOME","AF_CARD_ID","CODEX_HOME","SYSTEMROOT","VOLTA_HOME","BUN_INSTALL","FORCE_COLOR","PROGRAMDATA","SYSTEMDRIVE","USERPROFILE","LOCALAPPDATA","PROGRAMFILES","SSL_CERT_DIR","TERM_PROGRAM","AF_SCOPE_LEAF","GH_CONFIG_DIR","SSL_CERT_FILE","CLICOLOR_FORCE","GEMINI_CLI_HOME","OPENCODE_CONFIG","WAYLAND_DISPLAY","CLAUDE_CONFIG_DIR","CURSOR_CONFIG_DIR","PROGRAMFILES(X86)","COMMONPROGRAMFILES","NODE_EXTRA_CA_CERTS","OPENCODE_CONFIG_DIR","GOOGLE_CLOUD_PROJECT","NUMBER_OF_PROCESSORS","TERM_PROGRAM_VERSION","AGENT_FLOW_STATE_ROOT","GOOGLE_CLOUD_LOCATION","CLAUDE_CODE_USE_VERTEX","GOOGLE_GEMINI_BASE_URL","PROCESSOR_ARCHITECTURE","CLAUDE_CODE_USE_BEDROCK","CLAUDE_CODE_USE_FOUNDRY","COMMONPROGRAMFILES(X86)","OPENCODE_CONFIG_CONTENT"]);"#,
    "\n",
    r#"function cmpStr(a, b) { return a < b ? -1 : a > b ? 1 : 0; }"#,
    "\n",
    r#"function hasControlChars(s) { for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c <= 0x1f || c === 0x7f) return true; } return false; }"#,
    "\n",
    r#"const FORBIDDEN_SEGMENTS = new Set([".claude",".codex",".gemini",".cursor",".grok",".aws",".ssh",".gnupg",".kube",".docker",".netrc",".git-credentials","auth.json",".credentials",".credentials.json","credentials","credentials.json",".claude.json","oauth_creds.json","google_accounts.json","mcp-auth.json","opencode.db",".env","id_rsa","id_ed25519","id_ecdsa","id_dsa",".npmrc",".pypirc","token.json","secrets.json","secrets.yaml","secrets.yml","service-account.json","keychain"]);"#,
    "\n",
    r#"const FORBIDDEN_PREFIXES = [".credentials",".claude.json","mcp-oauth-tokens","id_rsa.","id_ed25519.","id_ecdsa.","id_dsa."];"#,
    "\n",
    r#"const FORBIDDEN_SUFFIXES = [".pem",".key",".p12",".pfx",".keystore",".jks"];"#,
    "\n",
    r#"const SAFE_ENV_SUFFIXES = [".example",".sample",".template",".dist",".defaults"];"#,
    "\n",
    r#"function isForbiddenSecretPath(p) {"#,
    "\n",
    r#"  if (hasControlChars(p)) return true;"#,
    "\n",
    r#"  if (/^\/proc\/[^/]+(?:\/task\/[^/]+)?\/environ$/.test(p)) return true;"#,
    "\n",
    r#"  const parts = p.split(/[\\/]+/).filter(Boolean);"#,
    "\n",
    r#"  for (let i = 0; i < parts.length; i++) {"#,
    "\n",
    r#"    const cur = parts[i].toLowerCase();"#,
    "\n",
    r#"    if (FORBIDDEN_SEGMENTS.has(cur)) return true;"#,
    "\n",
    r#"    const prev = i > 0 ? parts[i - 1].toLowerCase() : "";"#,
    "\n",
    r#"    if ((prev === "gh" || prev === "github cli") && (cur === "hosts.yml" || cur === "hosts.yaml")) return true;"#,
    "\n",
    r#"    if (prev === "opencode" && (cur === "auth.json" || cur === "mcp-auth.json" || cur.startsWith("opencode.db"))) return true;"#,
    "\n",
    r#"    if (prev === "cursor" && cur === "auth.json") return true;"#,
    "\n",
    r#"    if ((cur === ".env" || cur.startsWith(".env.")) && !SAFE_ENV_SUFFIXES.some((s) => cur.endsWith(s))) return true;"#,
    "\n",
    r#"    if (cur.endsWith(".env") && cur !== "process.env" && cur !== "deno.env" && cur !== "bun.env" && cur !== "meta.env" && !cur.endsWith(".meta.env") && !cur.includes("example")) return true;"#,
    "\n",
    r#"    if (FORBIDDEN_PREFIXES.some((x) => cur.startsWith(x)) || FORBIDDEN_SUFFIXES.some((x) => cur.endsWith(x))) return true;"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  return false;"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function sanitizeEnv(envObj, allowKeys, stripKeys) {"#,
    "\n",
    r#"  const allowSet = new Set(allowKeys.map((k) => k.toUpperCase()));"#,
    "\n",
    r#"  const stripSet = new Set(stripKeys.map((k) => k.toUpperCase()));"#,
    "\n",
    r#"  const kept = [];"#,
    "\n",
    r#"  for (const [k, v] of Object.entries(envObj)) {"#,
    "\n",
    r#"    if (!k || k.includes("=") || k.includes("\0") || typeof v !== "string" || v.includes("\0")) continue;"#,
    "\n",
    r#"    const u = k.toUpperCase();"#,
    "\n",
    r#"    if (stripSet.has(u) || u.startsWith("CODEDEN_") || u.startsWith("AF_TEST_") || BLOCKED_EXACT.has(u)) continue;"#,
    "\n",
    r#"    if (allowSet.has(u) || (!SECRET_SUFFIX_RE.test(k) && (ALLOWED_PREFIX_RE.test(k) || ALLOWED_EXACT.has(u)))) kept.push(k);"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  kept.sort(cmpStr);"#,
    "\n",
    r#"  const out = {};"#,
    "\n",
    r#"  for (const k of kept) out[k] = envObj[k];"#,
    "\n",
    r#"  return JSON.stringify(out);"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function sortJson(v) {"#,
    "\n",
    r#"  if (Array.isArray(v)) return v.map(sortJson);"#,
    "\n",
    r#"  if (v && typeof v === "object") {"#,
    "\n",
    r#"    const out = {};"#,
    "\n",
    r#"    for (const k of Object.keys(v).sort(cmpStr)) out[k] = sortJson(v[k]);"#,
    "\n",
    r#"    return out;"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  return v;"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function validRpcId(v) { return v === null || typeof v === "string" || typeof v === "number"; }"#,
    "\n",
    r#"function validJsonRpc(v) {"#,
    "\n",
    r#"  if (!v || typeof v !== "object" || Array.isArray(v) || v.jsonrpc !== "2.0") return false;"#,
    "\n",
    r#"  if ("method" in v) {"#,
    "\n",
    r#"    if ("result" in v || "error" in v || typeof v.method !== "string" || !v.method) return false;"#,
    "\n",
    r#"    if ("id" in v && !validRpcId(v.id)) return false;"#,
    "\n",
    r#"    if ("params" in v && (!v.params || typeof v.params !== "object")) return false;"#,
    "\n",
    r#"    return true;"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  if (("result" in v) === ("error" in v) || !("id" in v) || !validRpcId(v.id)) return false;"#,
    "\n",
    r#"  if ("error" in v) {"#,
    "\n",
    r#"    const e = v.error;"#,
    "\n",
    r#"    if (!e || typeof e !== "object" || Array.isArray(e) || !Number.isSafeInteger(e.code) || typeof e.message !== "string") return false;"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  return true;"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function frameRpc(raw) {"#,
    "\n",
    r#"  let out = "";"#,
    "\n",
    r#"  for (const rawLine of raw.split("\n")) {"#,
    "\n",
    r#"    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;"#,
    "\n",
    r#"    if (!line.trim()) continue;"#,
    "\n",
    r#"    let parsed;"#,
    "\n",
    r#"    try { parsed = JSON.parse(line); } catch { continue; }"#,
    "\n",
    r#"    if (!validJsonRpc(parsed)) continue;"#,
    "\n",
    r#"    out += JSON.stringify(sortJson(parsed)) + "\n";"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  return out;"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function fileId(st) { return `${st.dev}:${st.ino}:${st.ctimeMs}:${st.mtimeMs}:${st.size}`; }"#,
    "\n",
    r#"async function execIdAsync(file) {"#,
    "\n",
    r#"  const m = await stat(file, { bigint: true });"#,
    "\n",
    r#"  if (!m.isFile()) throw new Error("not a file");"#,
    "\n",
    r#"  if (process.platform !== "win32") await access(file, fsConstants.X_OK);"#,
    "\n",
    r#"  return `${m.dev}:${m.ino}:${m.ctimeNs}:${m.mtimeNs}:${m.size}`;"#,
    "\n",
    r#"}"#,
    "\n",
    r#"async function digestAsync(file) {"#,
    "\n",
    r#"  const h = createHash("sha256");"#,
    "\n",
    r#"  for await (const chunk of createReadStream(file)) h.update(chunk);"#,
    "\n",
    r#"  return h.digest("hex");"#,
    "\n",
    r#"}"#,
    "\n",
    r#"async function verifyLock(root, provider) {"#,
    "\n",
    r#"  if (!isAbsolute(root) || hasControlChars(root) || isForbiddenSecretPath(root)) throw new Error("bad root");"#,
    "\n",
    r#"  const canonRoot = await realpath(root);"#,
    "\n",
    r#"  if ((canonRoot !== root && isForbiddenSecretPath(canonRoot)) || !(await stat(canonRoot)).isDirectory()) throw new Error("not dir");"#,
    "\n",
    r#"  const lockFile = await realpath(join(canonRoot, "tools.lock.json"));"#,
    "\n",
    r#"  if (isForbiddenSecretPath(lockFile) || !(await stat(lockFile)).isFile()) throw new Error("bad lock");"#,
    "\n",
    r#"  const lockData = JSON.parse(await readFile(lockFile, "utf8"));"#,
    "\n",
    r#"  if (lockData.schema !== 1) throw new Error("bad schema");"#,
    "\n",
    r#"  const afPath = lockData.af.path;"#,
    "\n",
    r#"  if (!isAbsolute(afPath) || hasControlChars(afPath) || isForbiddenSecretPath(afPath)) throw new Error("bad af");"#,
    "\n",
    r#"  await execIdAsync(afPath);"#,
    "\n",
    r#"  const afCanon = await realpath(afPath);"#,
    "\n",
    r#"  if (isForbiddenSecretPath(afCanon)) throw new Error("forbidden af");"#,
    "\n",
    r#"  await execIdAsync(afCanon);"#,
    "\n",
    r#"  const entry = lockData.providers[provider];"#,
    "\n",
    r#"  if (!entry || !isAbsolute(entry.path) || isForbiddenSecretPath(entry.path) || !/^[0-9a-fA-F]{64}$/.test(entry.sha256)) throw new Error("bad provider");"#,
    "\n",
    r#"  const provCanon = await realpath(entry.path);"#,
    "\n",
    r#"  if (isForbiddenSecretPath(provCanon)) throw new Error("forbidden provider");"#,
    "\n",
    r#"  const id = await execIdAsync(provCanon);"#,
    "\n",
    r#"  const actualSha = await digestAsync(provCanon);"#,
    "\n",
    r#"  if (actualSha !== entry.sha256.toLowerCase() || id !== await execIdAsync(entry.path)) throw new Error("sha mismatch");"#,
    "\n",
    r#"  return JSON.stringify({ af_canonical_path: afCanon, af_path: afPath, canonical_path: provCanon, declared_path: entry.path, ok: true, provider, schema: 1, sha256: actualSha, verified: true });"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function verifySkillManifest(root, rawJson) {"#,
    "\n",
    r#"  if (Buffer.byteLength(rawJson, "utf8") > 1048576) throw new Error("too large");"#,
    "\n",
    r#"  const parsed = JSON.parse(rawJson);"#,
    "\n",
    r#"  if (!isAbsolute(root) || hasControlChars(root) || isForbiddenSecretPath(root)) throw new Error("bad root");"#,
    "\n",
    r#"  const canonRoot = realpathSync(root);"#,
    "\n",
    r#"  if ((canonRoot !== root && isForbiddenSecretPath(canonRoot)) || !statSync(canonRoot).isDirectory()) throw new Error("not dir");"#,
    "\n",
    r#"  if (!parsed || !Array.isArray(parsed.resources)) throw new Error("bad manifest");"#,
    "\n",
    r#"  const seen = new Set();"#,
    "\n",
    r#"  const rows = [];"#,
    "\n",
    r#"  for (const item of parsed.resources) {"#,
    "\n",
    r#"    const uri = item.uri;"#,
    "\n",
    r#"    if (typeof uri !== "string" || !uri || hasControlChars(uri) || uri.includes("://") || uri.startsWith("/") || uri.includes("\\")) throw new Error("bad uri");"#,
    "\n",
    r#"    const segs = uri.split("/");"#,
    "\n",
    r#"    if (segs.some((s) => !s || s === "." || s === "..") || seen.has(uri)) throw new Error("bad seg");"#,
    "\n",
    r#"    seen.add(uri);"#,
    "\n",
    r#"    const m = typeof item.digest === "string" && /^sha256:([0-9a-f]{64})$/.exec(item.digest);"#,
    "\n",
    r#"    if (!m || !Number.isSafeInteger(item.size) || item.size < 0) throw new Error("bad digest");"#,
    "\n",
    r#"    const targetPath = join(canonRoot, uri);"#,
    "\n",
    r#"    if (isForbiddenSecretPath(targetPath)) throw new Error("forbidden");"#,
    "\n",
    r#"    const canonFile = realpathSync(targetPath);"#,
    "\n",
    r#"    if (isForbiddenSecretPath(canonFile)) throw new Error("forbidden");"#,
    "\n",
    r#"    if (!canonFile.startsWith(canonRoot + sep)) throw new Error("escape");"#,
    "\n",
    r#"    const pre = statSync(canonFile);"#,
    "\n",
    r#"    if (!pre.isFile()) throw new Error("not file");"#,
    "\n",
    r#"    const preId = fileId(pre);"#,
    "\n",
    r#"    const fd = openSync(canonFile, fsConstants.O_RDONLY);"#,
    "\n",
    r#"    let actual;"#,
    "\n",
    r#"    try {"#,
    "\n",
    r#"      const openSt = fstatSync(fd);"#,
    "\n",
    r#"      if (!openSt.isFile() || fileId(openSt) !== preId) throw new Error("changed");"#,
    "\n",
    r#"      if (openSt.size !== item.size) throw new Error("size mismatch");"#,
    "\n",
    r#"      const hash = createHash("sha256");"#,
    "\n",
    r#"      const chunk = Buffer.allocUnsafe(65536);"#,
    "\n",
    r#"      let off = 0;"#,
    "\n",
    r#"      while (true) {"#,
    "\n",
    r#"        const n = readSync(fd, chunk, 0, chunk.length, off);"#,
    "\n",
    r#"        if (n === 0) break;"#,
    "\n",
    r#"        hash.update(chunk.subarray(0, n));"#,
    "\n",
    r#"        off += n;"#,
    "\n",
    r#"      }"#,
    "\n",
    r#"      actual = hash.digest("hex");"#,
    "\n",
    r#"      if (fileId(fstatSync(fd)) !== preId || fileId(statSync(targetPath)) !== preId) throw new Error("changed");"#,
    "\n",
    r#"    } finally { closeSync(fd); }"#,
    "\n",
    r#"    if (actual !== m[1]) throw new Error("sha mismatch");"#,
    "\n",
    r#"    rows.push({ sha256: actual, size: item.size, uri });"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  rows.sort((a, b) => cmpStr(a.uri, b.uri));"#,
    "\n",
    r#"  return JSON.stringify({ ok: true, verified: rows });"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function redactMcpTarget(raw) {"#,
    "\n",
    r#"  if (Buffer.byteLength(raw, "utf8") > 1048576) throw new Error("too large");"#,
    "\n",
    r#"  const obj = JSON.parse(raw);"#,
    "\n",
    r#"  if (!obj || typeof obj !== "object" || Array.isArray(obj)) throw new Error("bad redact");"#,
    "\n",
    r#"  const out = {};"#,
    "\n",
    r#"  if (typeof obj.bytes === "number" && Number.isSafeInteger(obj.bytes) && obj.bytes >= 0) out.bytes = obj.bytes;"#,
    "\n",
    r#"  if (typeof obj.capability === "string") out.capability = obj.capability;"#,
    "\n",
    r#"  if (typeof obj.code === "string") out.code = obj.code;"#,
    "\n",
    r#"  if (typeof obj.event === "string") out.event = obj.event;"#,
    "\n",
    r#"  if (typeof obj.status_class === "string") out.status_class = obj.status_class;"#,
    "\n",
    r#"  if (typeof obj.url === "string" && obj.url.length > 0) {"#,
    "\n",
    r#"    out.target_ref = createHash("sha256").update(obj.url, "utf8").digest("hex").slice(0, 16);"#,
    "\n",
    r#"  } else if (typeof obj.target_ref === "string" && /^[0-9a-f]{16}$/.test(obj.target_ref)) {"#,
    "\n",
    r#"    out.target_ref = obj.target_ref;"#,
    "\n",
    r#"  }"#,
    "\n",
    r#"  return JSON.stringify(out);"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function subscriptionStep(raw) {"#,
    "\n",
    r#"  const obj = JSON.parse(raw);"#,
    "\n",
    r#"  if (!obj || typeof obj !== "object" || Array.isArray(obj)) throw new Error("bad step");"#,
    "\n",
    r#"  const { state, event } = obj;"#,
    "\n",
    r#"  let next_state, action, reason;"#,
    "\n",
    r#"  if (state === "open" && event === "push") { next_state = "open"; action = "deliver"; reason = "open"; }"#,
    "\n",
    r#"  else if (state === "open" && event === "abort") { next_state = "closing"; action = "close_now"; reason = "aborted"; }"#,
    "\n",
    r#"  else if (state === "open" && event === "handler_settled") { next_state = "closed"; action = "noop"; reason = "handler_settled"; }"#,
    "\n",
    r#"  else if (state === "closing" && event === "push") { next_state = "closing"; action = "drop_aborted"; reason = "closing_aborted"; }"#,
    "\n",
    r#"  else if (state === "closing" && event === "abort") { next_state = "closing"; action = "noop"; reason = "already_closing"; }"#,
    "\n",
    r#"  else if (state === "closing" && event === "handler_settled") { next_state = "closed"; action = "noop"; reason = "handler_settled"; }"#,
    "\n",
    r#"  else if (state === "closed" && event === "push") { next_state = "closed"; action = "drop_closed"; reason = "closed"; }"#,
    "\n",
    r#"  else if (state === "closed" && event === "abort") { next_state = "closed"; action = "noop"; reason = "already_closed"; }"#,
    "\n",
    r#"  else throw new Error("invalid transition");"#,
    "\n",
    r#"  return JSON.stringify({ action, next_state, reason });"#,
    "\n",
    r#"}"#,
    "\n",
    r#"async function benchAsync(fn) {"#,
    "\n",
    r#"  let out = "";"#,
    "\n",
    r#"  for (let w = 0; w < 5; w++) out = await fn();"#,
    "\n",
    r#"  const t0 = performance.now();"#,
    "\n",
    r#"  for (let i = 0; i < iters; i++) out = await fn();"#,
    "\n",
    r#"  return { ms: performance.now() - t0, out };"#,
    "\n",
    r#"}"#,
    "\n",
    r#"function bench(fn) {"#,
    "\n",
    r#"  let out = "";"#,
    "\n",
    r#"  for (let w = 0; w < 5; w++) out = fn();"#,
    "\n",
    r#"  const t0 = performance.now();"#,
    "\n",
    r#"  for (let i = 0; i < iters; i++) out = fn();"#,
    "\n",
    r#"  return { ms: performance.now() - t0, out };"#,
    "\n",
    r#"}"#,
    "\n",
    r#"const shaPayload = "a".repeat(4096);"#,
    "\n",
    r#"const envObj = { PATH: "/usr/bin" };"#,
    "\n",
    r#"for (let i = 0; i < 20; i++) envObj["XDG_VAR_" + i] = "value_" + i;"#,
    "\n",
    r#"for (let i = 0; i < 10; i++) { envObj["SVC_" + i + "_API_KEY"] = "secret_" + i; envObj["SVC_" + i + "_TOKEN"] = "tok_" + i; }"#,
    "\n",
    r#"const envAllow = ["SVC_0_API_KEY"];"#,
    "\n",
    r#"const envStrip = ["XDG_VAR_0"];"#,
    "\n",
    r#"const rpcSample = '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}\n{"jsonrpc":"2.0","method":"session/update","params":{"text":"hello"}}\n{"jsonrpc":"2.0","id":1,"result":{"ok":true}}\n';"#,
    "\n",
    r#"const skillManifestRaw = readFileSync(join(skillRoot, "manifest.json"), "utf8");"#,
    "\n",
    r#"const redactSample = '{"capability":"io.modelcontextprotocol/files","event":"upload","bytes":2048,"status_class":"2xx","code":"ok","url":"https://storage.example.com/upload?sig=secret","headers":{"Authorization":"Bearer tok"},"requestState":"state"}';"#,
    "\n",
    r#"const stepSample = '{"state":"open","event":"abort"}';"#,
    "\n",
    r#"const rSha = bench(() => sha256HexUtf8(shaPayload));"#,
    "\n",
    r#"const rEnv = bench(() => sanitizeEnv(envObj, envAllow, envStrip));"#,
    "\n",
    r#"const rRpc = bench(() => frameRpc(rpcSample));"#,
    "\n",
    r#"const rLock = await benchAsync(() => verifyLock(lockRoot, "claude"));"#,
    "\n",
    r#"const rSkill = bench(() => verifySkillManifest(skillRoot, skillManifestRaw));"#,
    "\n",
    r#"const rRedact = bench(() => redactMcpTarget(redactSample));"#,
    "\n",
    r#"const rStep = bench(() => subscriptionStep(stepSample));"#,
    "\n",
    r#"console.log(JSON.stringify({"#,
    "\n",
    r#"  timings: { sha256: rSha.ms, sanitize_env: rEnv.ms, frame_rpc: rRpc.ms, verify_lock: rLock.ms, verify_skill_manifest: rSkill.ms, redact_mcp_target: rRedact.ms, subscription_step: rStep.ms },"#,
    "\n",
    r#"  outputs: { sha256: rSha.out, sanitize_env: rEnv.out, frame_rpc: rRpc.out, verify_lock: rLock.out, verify_skill_manifest: rSkill.out, redact_mcp_target: rRedact.out, subscription_step: rStep.out }"#,
    "\n",
    r#"}));"#,
    "\n"
);

#[derive(Debug, Clone)]
pub struct BenchOptions {
    pub iterations: usize,
    pub timeout: Duration,
    pub strict_vs_js: bool,
    pub repo_root: Option<PathBuf>,
    pub allow_missing_bun: bool,
    pub allow_missing_node: bool,
}

impl BenchOptions {
    pub fn new(iterations: usize) -> Self {
        Self {
            iterations,
            timeout: DEFAULT_RUNTIME_TIMEOUT,
            strict_vs_js: false,
            repo_root: None,
            allow_missing_bun: false,
            allow_missing_node: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Timing {
    total_ms: f64,
    ops_per_sec: f64,
    ns_per_op: f64,
}

impl Timing {
    fn from_elapsed(elapsed_secs: f64, iterations: usize) -> Self {
        let count = iterations.max(1) as f64;
        let safe_secs = elapsed_secs.max(1e-9);
        Self {
            total_ms: elapsed_secs * 1000.0,
            ops_per_sec: count / safe_secs,
            ns_per_op: (elapsed_secs * 1_000_000_000.0) / count,
        }
    }

    fn to_json(self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("total_ms".to_string(), JsonValue::f64(self.total_ms));
        map.insert("ops_per_sec".to_string(), JsonValue::f64(self.ops_per_sec));
        map.insert("ns_per_op".to_string(), JsonValue::f64(self.ns_per_op));
        JsonValue::Object(map)
    }
}

struct TempBenchDir {
    root: PathBuf,
    lock_root: PathBuf,
    skill_root: PathBuf,
    js_script_path: PathBuf,
    sha_sample_path: PathBuf,
    skill_manifest_json: String,
}

fn io_err(err: impl std::fmt::Display) -> ExecError {
    ExecError::io(err.to_string())
}

impl TempBenchDir {
    fn create() -> ExecResult<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io_err)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-provider-exec-bench-{}-{nanos}",
            std::process::id()
        ));
        let lock_root = root.join("lock");
        let skill_root = root.join("skill");
        let js_script_path = root.join("hotpath-bench.mjs");
        let sha_sample_path = root.join("sha256-sample.bin");
        fs::create_dir_all(&lock_root)
            .and_then(|()| fs::create_dir_all(skill_root.join("references")))
            .map_err(io_err)?;

        let af_bin = lock_root.join("af");
        let provider_bin = lock_root.join("claude");
        let payload = b"#!/bin/sh\nexit 0\n";
        fs::write(&af_bin, payload)
            .and_then(|()| fs::write(&provider_bin, payload))
            .and_then(|()| fs::write(&sha_sample_path, [b'a'; 4096]))
            .map_err(io_err)?;
        #[cfg(unix)]
        for path in [&af_bin, &provider_bin] {
            let mut perms = fs::metadata(path).map_err(io_err)?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).map_err(io_err)?;
        }
        let provider_sha = sha256::digest_hex(payload);
        let lock_json = format!(
            r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            af_bin.display(),
            provider_bin.display(),
            provider_sha
        );
        fs::write(lock_root.join("tools.lock.json"), lock_json).map_err(io_err)?;

        let skill_bytes = b"# Benchmark Skill\nRuns deterministic checks.\n";
        let ref_bytes = b"Reference checklist contents for benchmark.\n";
        fs::write(skill_root.join("SKILL.md"), skill_bytes)
            .and_then(|()| fs::write(skill_root.join("references/guide.md"), ref_bytes))
            .map_err(io_err)?;
        let skill_manifest_json = format!(
            r#"{{"resources":[{{"uri":"SKILL.md","digest":"sha256:{}","size":{}}},{{"uri":"references/guide.md","digest":"sha256:{}","size":{}}}]}}"#,
            sha256::digest_hex(skill_bytes),
            skill_bytes.len(),
            sha256::digest_hex(ref_bytes),
            ref_bytes.len()
        );
        fs::write(skill_root.join("manifest.json"), &skill_manifest_json)
            .and_then(|()| fs::write(&js_script_path, JS_HOTPATH_HARNESS_MJS))
            .map_err(io_err)?;

        Ok(Self {
            root,
            lock_root,
            skill_root,
            js_script_path,
            sha_sample_path,
            skill_manifest_json,
        })
    }
}

impl Drop for TempBenchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

enum CommandOutcome {
    Missing,
    TimedOut,
    SpawnFailed,
    Completed { status: ExitStatus, stdout: Vec<u8> },
}

fn read_all_pipe<R: Read>(mut reader: R) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = reader.read_to_end(&mut out);
    out
}

fn run_command_with_timeout(
    program: &str,
    args: &[&str],
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> CommandOutcome {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(sanitized_env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == ErrorKind::NotFound => return CommandOutcome::Missing,
        Err(_) => return CommandOutcome::SpawnFailed,
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_handle = std::thread::spawn(move || stdout.map(read_all_pipe).unwrap_or_default());
    let err_handle = std::thread::spawn(move || stderr.map(read_all_pipe).unwrap_or_default());

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let out_bytes = out_handle.join().unwrap_or_default();
    let _ = err_handle.join();

    match status {
        Some(status) => CommandOutcome::Completed {
            status,
            stdout: out_bytes,
        },
        None => CommandOutcome::TimedOut,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JsRuntime {
    Bun,
    Node,
}

impl JsRuntime {
    fn program(self) -> &'static str {
        match self {
            Self::Bun => "bun",
            Self::Node => "node",
        }
    }
}

#[derive(Debug, Clone)]
struct JsRuntimeBench {
    startup_ms: f64,
    hotpaths_ms: BTreeMap<String, f64>,
}

impl JsRuntimeBench {
    fn to_json(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("startup_ms".to_string(), JsonValue::f64(self.startup_ms));
        let mut total = 0.0f64;
        for key in STRICT_JS_HOTPATH_KEYS {
            if let Some(&ms) = self.hotpaths_ms.get(key) {
                total += ms;
                map.insert(format!("{key}_ms"), JsonValue::f64(ms));
            }
        }
        map.insert("total_ms".to_string(), JsonValue::f64(total));
        map.insert("parity_verified".to_string(), JsonValue::Bool(true));
        JsonValue::Object(map)
    }
}

fn find_evidence_sha256_ts(repo_root: Option<&Path>) -> ExecResult<PathBuf> {
    let rel = Path::new("app/packages/contracts/src/evidence-sha256.ts");
    if let Some(root) = repo_root {
        let candidate = root.join(rel);
        if candidate.is_file() {
            return Ok(candidate);
        }
        return Err(ExecError::invalid_args(format!(
            "missing evidence-sha256.ts at {}",
            candidate.display()
        )));
    }
    let mut bases = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        bases.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        bases.push(parent.to_path_buf());
    }
    for base in bases {
        let mut cur = Some(base.as_path());
        while let Some(dir) = cur {
            let candidate = dir.join(rel);
            if candidate.is_file() {
                return Ok(candidate);
            }
            cur = dir.parent();
        }
    }
    Err(ExecError::invalid_args(
        "could not locate app/packages/contracts/src/evidence-sha256.ts; pass --repo-root",
    ))
}

fn parse_js_bench_output(
    stdout: &[u8],
    expected_outputs: &BTreeMap<&'static str, String>,
    runtime: &str,
) -> ExecResult<BTreeMap<String, f64>> {
    let text = String::from_utf8_lossy(stdout);
    let last_line = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| ExecError::io(format!("{runtime} hotpath bench produced empty output")))?;
    let parsed = crate::json::parse(last_line.trim())?;
    let obj = parsed
        .as_object()
        .ok_or_else(|| ExecError::io(format!("{runtime} hotpath output is not a JSON object")))?;
    let timings_obj = obj
        .get("timings")
        .and_then(JsonValue::as_object)
        .ok_or_else(|| ExecError::io(format!("{runtime} hotpath output missing timings object")))?;
    let outputs_obj = obj
        .get("outputs")
        .and_then(JsonValue::as_object)
        .ok_or_else(|| ExecError::io(format!("{runtime} hotpath output missing outputs object")))?;

    let mut timings = BTreeMap::new();
    for key in STRICT_JS_HOTPATH_KEYS {
        let expected_out = expected_outputs.get(key).ok_or_else(|| {
            ExecError::io(format!("internal missing expected output for '{key}'"))
        })?;
        let actual_out = outputs_obj
            .get(key)
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                ExecError::io(format!(
                    "{runtime} hotpath output missing canonical output for '{key}'"
                ))
            })?;
        if actual_out != expected_out {
            let expected_hash = sha256::digest_hex(expected_out.as_bytes());
            let actual_hash = sha256::digest_hex(actual_out.as_bytes());
            return Err(ExecError::io(format!(
                "{runtime} {key} parity mismatch: expected digest {expected_hash} ({expected_out}), got {actual_hash} ({actual_out})"
            )));
        }
        let ms = match timings_obj.get(key) {
            Some(JsonValue::Number(raw)) => raw.parse::<f64>().ok(),
            _ => None,
        }
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or_else(|| {
            ExecError::io(format!(
                "{runtime} hotpath output missing valid timing for '{key}'"
            ))
        })?;
        timings.insert(key.to_string(), ms);
    }
    Ok(timings)
}

fn measure_js_runtime(
    runtime: JsRuntime,
    evidence_ts: &Path,
    bench_dir: &TempBenchDir,
    iterations: usize,
    expected_outputs: &BTreeMap<&'static str, String>,
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> ExecResult<Option<JsRuntimeBench>> {
    let prog = runtime.program();
    match run_command_with_timeout(prog, &["--version"], sanitized_env, timeout) {
        CommandOutcome::Missing => return Ok(None),
        CommandOutcome::Completed { status, stdout } if status.success() && !stdout.is_empty() => {}
        CommandOutcome::TimedOut => {
            return Err(ExecError::io(format!("{prog} --version timed out")));
        }
        _ => {
            return Err(ExecError::io(format!("{prog} --version failed")));
        }
    }

    let startup_ms = measure_program_startup_ms(prog, &["--version"], sanitized_env, timeout)
        .ok_or_else(|| ExecError::io(format!("failed to measure {prog} --version startup")))?;

    let script_arg = bench_dir
        .js_script_path
        .to_str()
        .ok_or_else(|| ExecError::io("non-utf8 hotpath harness script path"))?;
    let args = [script_arg];

    let mut child_env = sanitized_env.clone();
    child_env.insert(
        "AF_BENCH_TS_PATH".to_string(),
        evidence_ts.display().to_string(),
    );
    child_env.insert("AF_BENCH_ITERS".to_string(), iterations.to_string());
    child_env.insert(
        "AF_BENCH_LOCK_ROOT".to_string(),
        bench_dir.lock_root.display().to_string(),
    );
    child_env.insert(
        "AF_BENCH_SKILL_ROOT".to_string(),
        bench_dir.skill_root.display().to_string(),
    );

    let mut samples_by_key: BTreeMap<&'static str, [f64; 3]> = STRICT_JS_HOTPATH_KEYS
        .into_iter()
        .map(|k| (k, [0.0f64; 3]))
        .collect();
    for sample_idx in 0..3 {
        match run_command_with_timeout(prog, &args, &child_env, timeout) {
            CommandOutcome::Completed { status, stdout } if status.success() => {
                let parsed = parse_js_bench_output(&stdout, expected_outputs, prog)?;
                for key in STRICT_JS_HOTPATH_KEYS {
                    let val = parsed.get(key).copied().ok_or_else(|| {
                        ExecError::io(format!("{prog} missing parsed timing for '{key}'"))
                    })?;
                    if let Some(slots) = samples_by_key.get_mut(key) {
                        slots[sample_idx] = val;
                    }
                }
            }
            CommandOutcome::TimedOut => {
                return Err(ExecError::io(format!(
                    "{prog} hotpath parity bench timed out"
                )));
            }
            _ => {
                return Err(ExecError::io(format!("{prog} hotpath parity bench failed")));
            }
        }
    }

    let mut hotpaths_ms = BTreeMap::new();
    for (key, slots) in samples_by_key {
        hotpaths_ms.insert(key.to_string(), median3_f64(slots[0], slots[1], slots[2]));
    }

    Ok(Some(JsRuntimeBench {
        startup_ms,
        hotpaths_ms,
    }))
}

fn check_rust_strictly_faster(
    runtime: &str,
    rust_timings: &BTreeMap<&'static str, Timing>,
    rust_startup_ms: Option<f64>,
    js: &JsRuntimeBench,
) -> Result<(), String> {
    let Some(rust_start) = rust_startup_ms else {
        return Err(format!(
            "missing sibling af-provider-exec binary to verify rust startup_ms < {runtime} ({:.4} ms)",
            js.startup_ms
        ));
    };
    if !rust_start.is_finite()
        || rust_start <= 0.0
        || !js.startup_ms.is_finite()
        || js.startup_ms <= 0.0
    {
        return Err(format!(
            "invalid startup timing comparing rust ({rust_start} ms) vs {runtime} ({} ms)",
            js.startup_ms
        ));
    }
    if rust_start >= js.startup_ms {
        return Err(format!(
            "rust startup ({rust_start:.4} ms) is not strictly faster than {runtime} ({:.4} ms)",
            js.startup_ms
        ));
    }
    for key in STRICT_JS_HOTPATH_KEYS {
        let rust_ms = rust_timings
            .get(key)
            .map(|t| t.total_ms)
            .ok_or_else(|| format!("missing rust timing for '{key}'"))?;
        let js_ms = js
            .hotpaths_ms
            .get(key)
            .copied()
            .ok_or_else(|| format!("missing {runtime} timing for '{key}'"))?;
        if !rust_ms.is_finite() || rust_ms <= 0.0 || !js_ms.is_finite() || js_ms <= 0.0 {
            return Err(format!(
                "invalid {key} timing comparing rust ({rust_ms} ms) vs {runtime} ({js_ms} ms)"
            ));
        }
        if rust_ms >= js_ms {
            return Err(format!(
                "rust {key} ({rust_ms:.4} ms) is not strictly faster than {runtime} ({js_ms:.4} ms)"
            ));
        }
    }
    Ok(())
}

fn median3_f64(mut a: f64, mut b: f64, mut c: f64) -> f64 {
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    if b > c {
        std::mem::swap(&mut b, &mut c);
    }
    if a > b {
        b = a;
    }
    b
}

fn measure_program_startup_ms(
    program: &str,
    args: &[&str],
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Option<f64> {
    let mut samples = [0.0f64; 3];
    for slot in &mut samples {
        let start = Instant::now();
        match run_command_with_timeout(program, args, sanitized_env, timeout) {
            CommandOutcome::Completed { status, stdout }
                if status.success() && !stdout.is_empty() =>
            {
                *slot = start.elapsed().as_secs_f64() * 1000.0;
            }
            _ => return None,
        }
    }
    Some(median3_f64(samples[0], samples[1], samples[2]))
}

fn resolve_cli_exe(current_exe: &Path) -> Option<PathBuf> {
    let name = current_exe.file_name()?.to_str()?;
    let (bin_name, bench_bin_name) = if cfg!(windows) {
        ("af-provider-exec.exe", "af-provider-exec-bench.exe")
    } else {
        ("af-provider-exec", "af-provider-exec-bench")
    };
    if name == bin_name {
        return Some(current_exe.to_path_buf());
    }
    if name == bench_bin_name {
        let sibling = current_exe.with_file_name(bin_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}

fn measure_rust_cli(
    args: &[&str],
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Option<f64> {
    let current_exe = std::env::current_exe().ok()?;
    let cli_exe = resolve_cli_exe(&current_exe)?;
    measure_program_startup_ms(cli_exe.to_str()?, args, sanitized_env, timeout)
}

fn bench_sha256(iterations: usize) -> Timing {
    let payload = vec![b'a'; 4096];
    let mut hex_buf = [0u8; 64];
    let start = Instant::now();
    for _ in 0..iterations {
        sha256::digest_hex_into(black_box(&payload), &mut hex_buf);
        black_box(hex_buf[0]);
    }
    Timing::from_elapsed(start.elapsed().as_secs_f64(), iterations)
}

fn build_sanitize_env_inputs() -> (BTreeMap<String, String>, BTreeSet<String>, BTreeSet<String>) {
    let mut env_map = BTreeMap::new();
    env_map.insert("PATH".to_string(), "/usr/bin".to_string());
    for idx in 0..20 {
        env_map.insert(format!("XDG_VAR_{idx}"), format!("value_{idx}"));
    }
    for idx in 0..10 {
        env_map.insert(format!("SVC_{idx}_API_KEY"), format!("secret_{idx}"));
        env_map.insert(format!("SVC_{idx}_TOKEN"), format!("tok_{idx}"));
    }
    let allow = BTreeSet::from(["SVC_0_API_KEY".to_string()]);
    let strip = BTreeSet::from(["XDG_VAR_0".to_string()]);
    (env_map, allow, strip)
}

fn bench_sanitize_env(iterations: usize) -> Timing {
    let (env_map, allow, strip) = build_sanitize_env_inputs();
    let mut out = String::with_capacity(1024);

    let start = Instant::now();
    for _ in 0..iterations {
        out.clear();
        env::sanitize_to_json_into(black_box(&env_map), &allow, &strip, &mut out);
        black_box(out.len());
    }
    Timing::from_elapsed(start.elapsed().as_secs_f64(), iterations)
}

fn bench_frame_rpc(iterations: usize) -> ExecResult<Timing> {
    let sample = FRAME_RPC_SAMPLE.as_bytes();

    let mut output = Vec::with_capacity(512);
    let start = Instant::now();
    for _ in 0..iterations {
        output.clear();
        let mut cursor = Cursor::new(black_box(sample));
        let count = rpc::frame_stream(&mut cursor, &mut output, rpc::DEFAULT_MAX_LINE_BYTES)?;
        black_box(count);
        black_box(output.len());
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_check_scope(iterations: usize) -> ExecResult<Timing> {
    let start = Instant::now();
    for _ in 0..iterations {
        let res = scope::check_scope(black_box("claude"), black_box(true))?;
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_resolve_harness(iterations: usize) -> ExecResult<Timing> {
    let start = Instant::now();
    for _ in 0..iterations {
        let entry = harness::resolve_harness(black_box("claude-code"))?;
        black_box(entry);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_verify_lock(iterations: usize, lock_root: &Path) -> ExecResult<Timing> {
    let req = VerifyLockRequest {
        state_root: lock_root.to_path_buf(),
        provider: "claude".to_string(),
    };
    let start = Instant::now();
    for _ in 0..iterations {
        let res = lock::verify_lock(black_box(&req))?;
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_verify_skill_manifest(
    iterations: usize,
    skill_root: &Path,
    manifest_json: &str,
) -> ExecResult<Timing> {
    let start = Instant::now();
    for _ in 0..iterations {
        let res = skill_manifest::verify_skill_manifest_str(
            black_box(skill_root),
            black_box(manifest_json),
        )?;
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_write_json<F>(iterations: usize, sample: &str, mut write_fn: F) -> ExecResult<Timing>
where
    F: FnMut(&str, &mut String) -> ExecResult<()>,
{
    let mut out = String::with_capacity(256);
    for _ in 0..5 {
        out.clear();
        write_fn(black_box(sample), &mut out)?;
        black_box(out.len());
    }
    let start = Instant::now();
    for _ in 0..iterations {
        out.clear();
        write_fn(black_box(sample), &mut out)?;
        black_box(out.len());
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_redact_mcp_target(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        REDACT_MCP_SAMPLE,
        mcp_redact::redact_mcp_target_write_json,
    )
}

fn bench_shim_report(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        r#"{"today":"2026-11-25","min_evaluations":10,"registry":[{"shim_id":"s1","capability":"io.modelcontextprotocol/tasks","category":"polyfill"}],"rows":[{"shim_id":"s1","bucket_day":"2026-11-23","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":15,"bypassed":15,"firings":0,"bucket_complete":1},{"shim_id":"s1","bucket_day":"2026-11-24","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":18,"bypassed":18,"firings":0,"bucket_complete":1}]}"#,
        |s, out| shim_report::compute_shim_report_write_json(2, s, out),
    )
}

fn bench_validate_envelope(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        r#"{"source":"watch","trust":"trusted","taint":0,"authority_ceiling":3}"#,
        envelope::validate_subscription_write_json,
    )
}

fn bench_subscription_step(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        SUBSCRIPTION_STEP_SAMPLE,
        envelope::subscription_step_write_json,
    )
}

fn bench_check_egress_ip(iterations: usize) -> Timing {
    let samples = [
        "93.184.216.34",
        "2606:4700:4700::1111",
        "::ffff:127.0.0.1",
        "100.64.0.1",
    ];
    let mut out = String::with_capacity(96);
    let mut acc = 0usize;
    let start = Instant::now();
    for i in 0..iterations {
        out.clear();
        match egress_ip::check_egress_ip_write_json(black_box(samples[i & 3]), false, &mut out) {
            Ok(()) => acc += out.len(),
            Err(err) => acc += err.code.len(),
        }
    }
    black_box(acc);
    Timing::from_elapsed(start.elapsed().as_secs_f64(), iterations)
}

pub fn run_bench(iterations: usize) -> ExecResult<JsonValue> {
    run_bench_with_options(&BenchOptions::new(iterations))
}

fn run_rust_stage(key: &str, iterations: usize, bench_dir: &TempBenchDir) -> ExecResult<Timing> {
    match key {
        "sha256" => Ok(bench_sha256(iterations)),
        "sanitize_env" => Ok(bench_sanitize_env(iterations)),
        "frame_rpc" => bench_frame_rpc(iterations),
        "check_scope" => bench_check_scope(iterations),
        "resolve_harness" => bench_resolve_harness(iterations),
        "verify_lock" => bench_verify_lock(iterations, &bench_dir.lock_root),
        "verify_skill_manifest" => bench_verify_skill_manifest(
            iterations,
            &bench_dir.skill_root,
            &bench_dir.skill_manifest_json,
        ),
        "redact_mcp_target" => bench_redact_mcp_target(iterations),
        "shim_report" => bench_shim_report(iterations),
        "validate_envelope" => bench_validate_envelope(iterations),
        "subscription_step" => bench_subscription_step(iterations),
        "check_egress_ip" => Ok(bench_check_egress_ip(iterations)),
        _ => Err(ExecError::invalid_args(key)),
    }
}

fn compute_expected_js_outputs(
    bench_dir: &TempBenchDir,
) -> ExecResult<BTreeMap<&'static str, String>> {
    let mut expected = BTreeMap::new();

    let sha_payload = vec![b'a'; 4096];
    expected.insert("sha256", sha256::digest_hex(&sha_payload));

    let (env_map, allow, strip) = build_sanitize_env_inputs();
    expected.insert(
        "sanitize_env",
        env::sanitize_to_json_string(&env_map, &allow, &strip),
    );

    let mut rpc_buf = Vec::with_capacity(512);
    let mut cursor = Cursor::new(FRAME_RPC_SAMPLE.as_bytes());
    rpc::frame_stream(&mut cursor, &mut rpc_buf, rpc::DEFAULT_MAX_LINE_BYTES)?;
    let rpc_out = String::from_utf8(rpc_buf).map_err(io_err)?;
    expected.insert("frame_rpc", rpc_out);

    let lock_req = VerifyLockRequest {
        state_root: bench_dir.lock_root.clone(),
        provider: "claude".to_string(),
    };
    let mut lock_out = String::with_capacity(256);
    lock::verify_lock_write_json(&lock_req, &mut lock_out)?;
    expected.insert("verify_lock", lock_out);

    let mut skill_out = String::with_capacity(256);
    skill_manifest::verify_skill_manifest_write_json(
        &bench_dir.skill_root,
        &bench_dir.skill_manifest_json,
        &mut skill_out,
    )?;
    expected.insert("verify_skill_manifest", skill_out);

    let mut redact_out = String::with_capacity(256);
    mcp_redact::redact_mcp_target_write_json(REDACT_MCP_SAMPLE, &mut redact_out)?;
    expected.insert("redact_mcp_target", redact_out);

    let mut step_out = String::with_capacity(128);
    envelope::subscription_step_write_json(SUBSCRIPTION_STEP_SAMPLE, &mut step_out)?;
    expected.insert("subscription_step", step_out);

    Ok(expected)
}

pub fn run_bench_with_options(options: &BenchOptions) -> ExecResult<JsonValue> {
    if options.iterations == 0 {
        return Err(ExecError::invalid_args("--iterations must be at least 1"));
    }

    let bench_dir = TempBenchDir::create()?;

    let mut rust_timings = BTreeMap::new();
    for key in HOTPATH_KEYS {
        let mut a = run_rust_stage(key, options.iterations, &bench_dir)?;
        let mut b = run_rust_stage(key, options.iterations, &bench_dir)?;
        let mut c = run_rust_stage(key, options.iterations, &bench_dir)?;
        if a.total_ms > b.total_ms {
            std::mem::swap(&mut a, &mut b);
        }
        if b.total_ms > c.total_ms {
            std::mem::swap(&mut b, &mut c);
        }
        if a.total_ms > b.total_ms {
            b = a;
        }
        rust_timings.insert(key, b);
    }

    let rust_total_ms: f64 = rust_timings.values().map(|t| t.total_ms).sum();

    let sanitized_env = env::collect_sanitized_os_env();
    let rust_startup_ms = measure_rust_cli(&["--version"], &sanitized_env, options.timeout);
    let rust_sha256_cli_ms = bench_dir
        .sha_sample_path
        .to_str()
        .and_then(|s| measure_rust_cli(&["sha256", "--file", s], &sanitized_env, options.timeout));

    let mut rust_map = BTreeMap::new();
    for (&key, &timing) in &rust_timings {
        rust_map.insert(key.to_string(), timing.to_json());
    }
    if let Some(startup) = rust_startup_ms {
        rust_map.insert("startup_ms".to_string(), JsonValue::f64(startup));
    }
    if let Some(sha_cli) = rust_sha256_cli_ms {
        rust_map.insert("sha256_cli_wall_ms".to_string(), JsonValue::f64(sha_cli));
    }
    rust_map.insert("total_ms".to_string(), JsonValue::f64(rust_total_ms));

    let mut result = BTreeMap::new();
    result.insert("ok".to_string(), JsonValue::Bool(true));
    result.insert(
        "iterations".to_string(),
        JsonValue::usize(options.iterations),
    );
    result.insert("rust".to_string(), JsonValue::Object(rust_map));

    if options.strict_vs_js {
        let evidence_ts = find_evidence_sha256_ts(options.repo_root.as_deref())?;
        let expected_outputs = compute_expected_js_outputs(&bench_dir)?;

        let mut comparison = BTreeMap::new();
        let mut compared_any = false;
        let runtimes = [
            (JsRuntime::Bun, "bun", options.allow_missing_bun),
            (JsRuntime::Node, "node", options.allow_missing_node),
        ];

        for (rt, label, allow_missing) in runtimes {
            let measured = measure_js_runtime(
                rt,
                &evidence_ts,
                &bench_dir,
                options.iterations,
                &expected_outputs,
                &sanitized_env,
                options.timeout,
            )?;
            let Some(js_bench) = measured else {
                if allow_missing {
                    let mut skipped = BTreeMap::new();
                    skipped.insert("status".to_string(), JsonValue::string("skipped_missing"));
                    comparison.insert(label.to_string(), JsonValue::Object(skipped));
                    eprintln!("af-provider-exec-bench: {label} not installed (allowed locally)");
                    continue;
                }
                return Err(ExecError::io(format!(
                    "required runtime '{label}' not found for --strict-vs-js"
                )));
            };

            compared_any = true;
            if let Err(reason) =
                check_rust_strictly_faster(label, &rust_timings, rust_startup_ms, &js_bench)
            {
                return Err(ExecError::new("bench_regression", reason, 1));
            }
            let rust_start = rust_startup_ms.unwrap_or(0.0);
            let start_speedup = js_bench.startup_ms / rust_start.max(1e-9);
            let mut cmp_entry = BTreeMap::new();
            cmp_entry.insert("status".to_string(), JsonValue::string("pass"));
            cmp_entry.insert("parity_verified".to_string(), JsonValue::Bool(true));
            cmp_entry.insert(
                "startup_speedup_x".to_string(),
                JsonValue::f64(start_speedup),
            );
            let mut summary_parts = Vec::with_capacity(STRICT_JS_HOTPATH_KEYS.len() + 1);
            for key in STRICT_JS_HOTPATH_KEYS {
                let rust_ms = rust_timings.get(key).map(|t| t.total_ms).unwrap_or(0.0);
                let js_ms = js_bench.hotpaths_ms.get(key).copied().unwrap_or(0.0);
                let speedup = js_ms / rust_ms.max(1e-9);
                cmp_entry.insert(format!("{key}_speedup_x"), JsonValue::f64(speedup));
                summary_parts.push(format!(
                    "{key} {rust_ms:.4}ms < {js_ms:.4}ms ({speedup:.2}x)"
                ));
            }
            summary_parts.push(format!(
                "startup {rust_start:.4}ms < {:.4}ms ({start_speedup:.2}x)",
                js_bench.startup_ms
            ));
            eprintln!(
                "af-provider-exec-bench: rust vs {label}: {}",
                summary_parts.join(", ")
            );

            comparison.insert(label.to_string(), JsonValue::Object(cmp_entry));
            result.insert(label.to_string(), js_bench.to_json());
        }

        if !compared_any {
            return Err(ExecError::io(
                "no JS runtime (bun or node) available for --strict-vs-js",
            ));
        }
        result.insert("comparison".to_string(), JsonValue::Object(comparison));
    }

    Ok(JsonValue::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_rust_benchmark_stages() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        assert!(bench_sha256(5).total_ms >= 0.0);
        assert!(bench_sanitize_env(5).total_ms >= 0.0);
        assert!(bench_frame_rpc(5).expect("rpc").total_ms >= 0.0);
        assert!(bench_check_scope(5).expect("scope").total_ms >= 0.0);
        assert!(bench_resolve_harness(5).expect("harness").total_ms >= 0.0);
        assert!(
            bench_verify_lock(5, &bench_dir.lock_root)
                .expect("lock")
                .total_ms
                >= 0.0
        );
        assert!(
            bench_verify_skill_manifest(5, &bench_dir.skill_root, &bench_dir.skill_manifest_json)
                .expect("skill")
                .total_ms
                >= 0.0
        );
        assert!(bench_redact_mcp_target(5).expect("redact").total_ms >= 0.0);
        assert!(bench_shim_report(5).expect("report").total_ms >= 0.0);
        assert!(bench_validate_envelope(5).expect("envelope").total_ms >= 0.0);
        assert!(bench_subscription_step(5).expect("step").total_ms >= 0.0);
        assert!(bench_check_egress_ip(5).total_ms >= 0.0);
    }

    #[test]
    fn runs_full_rust_benchmark_report() {
        let result = run_bench_with_options(&BenchOptions::new(5))
            .expect("pure-rust benchmark must succeed");
        let obj = result.as_object().expect("json object");
        assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
        assert_eq!(obj.get("iterations"), Some(&JsonValue::usize(5)));
        let rust_obj = obj
            .get("rust")
            .and_then(JsonValue::as_object)
            .expect("rust");
        for key in HOTPATH_KEYS {
            let entry = rust_obj
                .get(key)
                .and_then(JsonValue::as_object)
                .unwrap_or_else(|| panic!("missing rust bench key {key}"));
            assert!(entry.contains_key("total_ms"), "missing total_ms for {key}");
            assert!(
                entry.contains_key("ops_per_sec"),
                "missing ops_per_sec for {key}"
            );
            assert!(
                entry.contains_key("ns_per_op"),
                "missing ns_per_op for {key}"
            );
        }
        assert!(rust_obj.contains_key("total_ms"));
    }

    #[test]
    fn reports_missing_subprocess_command() {
        let sanitized = BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
        let outcome = run_command_with_timeout(
            "af-nonexistent-runtime-xyz-123",
            &["--version"],
            &sanitized,
            Duration::from_secs(2),
        );
        assert!(matches!(outcome, CommandOutcome::Missing));
    }

    #[cfg(unix)]
    #[test]
    fn enforces_subprocess_timeout() {
        let sanitized = env::collect_sanitized_os_env();
        let outcome = run_command_with_timeout(
            "sh",
            &["-c", "sleep 2"],
            &sanitized,
            Duration::from_millis(20),
        );
        assert!(matches!(outcome, CommandOutcome::TimedOut));
    }

    #[cfg(unix)]
    #[test]
    fn sanitizes_child_env_passed_to_subprocess() {
        let mut raw_env = env::collect_os_env();
        raw_env.insert("OPENAI_API_KEY".to_string(), "sk-leak".to_string());
        raw_env.insert("CODEDEN_HOME".to_string(), "/tmp/cd".to_string());
        raw_env.insert("LD_PRELOAD".to_string(), "/tmp/evil.so".to_string());
        let sanitized = env::sanitize_map(&raw_env, &BTreeSet::new(), &BTreeSet::new());

        let outcome = run_command_with_timeout(
            "sh",
            &[
                "-c",
                r#"printf '%s|%s|%s|%s' "${OPENAI_API_KEY:-}" "${CODEDEN_HOME:-}" "${LD_PRELOAD:-}" "${PATH:+1}""#,
            ],
            &sanitized,
            Duration::from_secs(5),
        );
        match outcome {
            CommandOutcome::Completed { status, stdout } => {
                assert!(status.success());
                assert_eq!(String::from_utf8_lossy(&stdout), "|||1");
            }
            _ => panic!("expected subprocess to complete cleanly"),
        }
    }

    #[test]
    fn rejects_zero_iterations() {
        let err = run_bench(0).expect_err("zero iterations must fail");
        assert_eq!(err.code, "invalid_args");
    }

    #[test]
    fn resolves_sibling_cli_binary_for_bench_executable() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        let bin_name = if cfg!(windows) {
            "af-provider-exec.exe"
        } else {
            "af-provider-exec"
        };
        let bench_name = if cfg!(windows) {
            "af-provider-exec-bench.exe"
        } else {
            "af-provider-exec-bench"
        };
        let deps_bin = bench_dir.root.join("deps/af-provider-exec-deadbeef");
        assert!(resolve_cli_exe(&deps_bin).is_none());

        let bench_path = bench_dir.root.join(bench_name);
        assert!(resolve_cli_exe(&bench_path).is_none());

        let sibling_path = bench_dir.root.join(bin_name);
        fs::write(&sibling_path, b"bin").expect("write sibling");
        assert_eq!(resolve_cli_exe(&bench_path), Some(sibling_path.clone()));
        assert_eq!(resolve_cli_exe(&sibling_path), Some(sibling_path));
    }

    #[test]
    fn strict_comparison_rejects_equal_or_slower_rust_across_all_hotpaths() {
        let mut rust_timings = BTreeMap::new();
        let mut js_hotpaths = BTreeMap::new();
        for key in STRICT_JS_HOTPATH_KEYS {
            rust_timings.insert(
                key,
                Timing {
                    total_ms: 10.0,
                    ops_per_sec: 100.0,
                    ns_per_op: 10_000.0,
                },
            );
            js_hotpaths.insert(key.to_string(), 20.0);
        }
        let js = JsRuntimeBench {
            startup_ms: 4.0,
            hotpaths_ms: js_hotpaths.clone(),
        };
        assert!(check_rust_strictly_faster("bun", &rust_timings, Some(2.0), &js).is_ok());

        for key in STRICT_JS_HOTPATH_KEYS {
            let mut equal_rust = rust_timings.clone();
            equal_rust.insert(
                key,
                Timing {
                    total_ms: 20.0,
                    ops_per_sec: 50.0,
                    ns_per_op: 20_000.0,
                },
            );
            let err = check_rust_strictly_faster("bun", &equal_rust, Some(2.0), &js)
                .expect_err("equal rust ms must fail");
            assert!(err.contains(key), "err={err}");

            let mut slower_rust = rust_timings.clone();
            slower_rust.insert(
                key,
                Timing {
                    total_ms: 25.0,
                    ops_per_sec: 40.0,
                    ns_per_op: 25_000.0,
                },
            );
            assert!(check_rust_strictly_faster("bun", &slower_rust, Some(2.0), &js).is_err());

            let mut missing_js_map = js_hotpaths.clone();
            missing_js_map.remove(key);
            let missing_js = JsRuntimeBench {
                startup_ms: 4.0,
                hotpaths_ms: missing_js_map,
            };
            let missing_err =
                check_rust_strictly_faster("bun", &rust_timings, Some(2.0), &missing_js)
                    .expect_err("missing hotpath entry must fail");
            assert!(missing_err.contains(key), "err={missing_err}");
        }

        assert!(check_rust_strictly_faster("node", &rust_timings, Some(4.0), &js).is_err());
        assert!(check_rust_strictly_faster("node", &rust_timings, Some(5.0), &js).is_err());
        assert!(check_rust_strictly_faster("node", &rust_timings, None, &js).is_err());

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            let err_rust_start = check_rust_strictly_faster("bun", &rust_timings, Some(bad), &js)
                .expect_err("bad rust startup must fail");
            assert!(
                err_rust_start.contains("invalid startup timing"),
                "err={err_rust_start}"
            );
            let bad_js_start = JsRuntimeBench {
                startup_ms: bad,
                hotpaths_ms: js_hotpaths.clone(),
            };
            let err_js_start =
                check_rust_strictly_faster("bun", &rust_timings, Some(2.0), &bad_js_start)
                    .expect_err("bad js startup must fail");
            assert!(
                err_js_start.contains("invalid startup timing"),
                "err={err_js_start}"
            );

            for key in STRICT_JS_HOTPATH_KEYS {
                let mut bad_rust_map = rust_timings.clone();
                bad_rust_map.insert(
                    key,
                    Timing {
                        total_ms: bad,
                        ops_per_sec: 100.0,
                        ns_per_op: 10_000.0,
                    },
                );
                let err_rust_hp = check_rust_strictly_faster("bun", &bad_rust_map, Some(2.0), &js)
                    .expect_err("bad rust hotpath timing must fail");
                assert!(
                    err_rust_hp.contains("invalid ") && err_rust_hp.contains(key),
                    "err={err_rust_hp}"
                );

                let mut bad_js_map = js_hotpaths.clone();
                bad_js_map.insert(key.to_string(), bad);
                let bad_js = JsRuntimeBench {
                    startup_ms: 4.0,
                    hotpaths_ms: bad_js_map,
                };
                let err_js_hp =
                    check_rust_strictly_faster("bun", &rust_timings, Some(2.0), &bad_js)
                        .expect_err("bad js hotpath timing must fail");
                assert!(
                    err_js_hp.contains("invalid ") && err_js_hp.contains(key),
                    "err={err_js_hp}"
                );
            }
        }
    }

    #[test]
    fn parses_js_hotpath_outputs_and_rejects_missing_or_mismatched_parity() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        let expected = compute_expected_js_outputs(&bench_dir).expect("expected");

        let mut timings_map = BTreeMap::new();
        let mut outputs_map = BTreeMap::new();
        for key in STRICT_JS_HOTPATH_KEYS {
            timings_map.insert(key.to_string(), JsonValue::f64(42.5));
            outputs_map.insert(
                key.to_string(),
                JsonValue::string(expected.get(key).expect("expected key")),
            );
        }
        let mut root_map = BTreeMap::new();
        root_map.insert(
            "timings".to_string(),
            JsonValue::Object(timings_map.clone()),
        );
        root_map.insert(
            "outputs".to_string(),
            JsonValue::Object(outputs_map.clone()),
        );
        let valid_json = JsonValue::Object(root_map).to_json_string();
        let parsed = parse_js_bench_output(valid_json.as_bytes(), &expected, "node")
            .expect("valid full hotpath output must pass");
        assert_eq!(parsed.len(), STRICT_JS_HOTPATH_KEYS.len());

        assert!(parse_js_bench_output(b"", &expected, "node").is_err());

        for key in STRICT_JS_HOTPATH_KEYS {
            let mut missing_timing = timings_map.clone();
            missing_timing.remove(key);
            let mut bad_obj = BTreeMap::new();
            bad_obj.insert("timings".to_string(), JsonValue::Object(missing_timing));
            bad_obj.insert(
                "outputs".to_string(),
                JsonValue::Object(outputs_map.clone()),
            );
            let raw = JsonValue::Object(bad_obj).to_json_string();
            let err = parse_js_bench_output(raw.as_bytes(), &expected, "node")
                .expect_err("missing timing entry must fail");
            assert!(err.message.contains(key), "msg={}", err.message);

            let mut missing_output = outputs_map.clone();
            missing_output.remove(key);
            let mut bad_obj2 = BTreeMap::new();
            bad_obj2.insert(
                "timings".to_string(),
                JsonValue::Object(timings_map.clone()),
            );
            bad_obj2.insert("outputs".to_string(), JsonValue::Object(missing_output));
            let raw2 = JsonValue::Object(bad_obj2).to_json_string();
            let err2 = parse_js_bench_output(raw2.as_bytes(), &expected, "node")
                .expect_err("missing canonical output entry must fail");
            assert!(err2.message.contains(key), "msg={}", err2.message);

            let mut bad_parity = outputs_map.clone();
            bad_parity.insert(key.to_string(), JsonValue::string("corrupted-output"));
            let mut bad_obj3 = BTreeMap::new();
            bad_obj3.insert(
                "timings".to_string(),
                JsonValue::Object(timings_map.clone()),
            );
            bad_obj3.insert("outputs".to_string(), JsonValue::Object(bad_parity));
            let raw3 = JsonValue::Object(bad_obj3).to_json_string();
            let err3 = parse_js_bench_output(raw3.as_bytes(), &expected, "node")
                .expect_err("canonical parity mismatch must fail");
            assert!(
                err3.message.contains("parity mismatch"),
                "msg={}",
                err3.message
            );
        }

        let outputs_json = JsonValue::Object(outputs_map).to_json_string();
        for key in STRICT_JS_HOTPATH_KEYS {
            for bad_raw in ["0.0", "-0.0", "-1.5", "1e309", "\"NaN\"", "\"Infinity\""] {
                let mut timing_entries = Vec::with_capacity(STRICT_JS_HOTPATH_KEYS.len());
                for k in STRICT_JS_HOTPATH_KEYS {
                    let v = if k == key { bad_raw } else { "42.5" };
                    timing_entries.push(format!(r#""{k}":{v}"#));
                }
                let raw = format!(
                    r#"{{"timings":{{{}}},"outputs":{outputs_json}}}"#,
                    timing_entries.join(",")
                );
                let err = parse_js_bench_output(raw.as_bytes(), &expected, "node")
                    .expect_err("non-finite or non-positive timing must fail");
                assert!(
                    err.message.contains("missing valid timing") && err.message.contains(key),
                    "msg={}",
                    err.message
                );
            }
        }
    }
}
