import type { ChildProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { Transform } from "node:stream";
import type { WorkerStarted } from "../adapter";

type WorkerPreload = { bin: "codex" | "claude" | "node"; entry: string };

function workerPreload(file: string, script: string): WorkerPreload | "unverified" | null {
  let entry: string;
  try {
    entry = realpathSync(script || file);
  } catch {
    return script ? "unverified" : null;
  }
  const name = basename(entry);
  const nodeScript = script ? { bin: "node" as const, entry } : null;
  if (name !== "codex.js" && name !== "cli-wrapper.cjs" && name !== "cli.js") return nodeScript;
  const codex = name === "codex.js";
  const root = codex ? dirname(dirname(entry)) : dirname(entry);
  const packageName = codex ? "@openai/codex" : "@anthropic-ai/claude-code";
  const scope = dirname(root);
  if ([basename(scope), basename(root)].join("/") !== packageName) return nodeScript;
  const bin = codex ? "codex" : "claude";
  try {
    if (basename(dirname(scope)) !== "node_modules") return "unverified";
    const manifestPath = resolve(root, "package.json");
    if (realpathSync(manifestPath) !== manifestPath) return "unverified";
    const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
    const declared = typeof manifest.bin === "string" ? manifest.bin : manifest.bin?.[bin];
    return manifest.name === packageName &&
      typeof declared === "string" &&
      resolve(root, declared) === entry
      ? { bin: name === "cli.js" ? "node" : bin, entry }
      : "unverified";
  } catch {
    return "unverified";
  }
}

const emitWorkerTiming = `
function writeTiming(event, time) {
  try { writeSync(2, proof + event + time + '\\x1f'); } catch {}
}
function observeWorker(child) {
  function report(event) {
    writeTiming(event, process.hrtime.bigint());
  }
  child.once('spawn', () => report('s'));
  child.once('exit', () => report('e'));
}
`;

const workerPreloadBody = `
const childProcess = require('node:child_process');
const { accessSync, constants, realpathSync, writeSync } = require('node:fs');
const Module = require('node:module');
const { basename, dirname, isAbsolute, join, relative, sep } = require('node:path');
const { pathToFileURL } = require('node:url');
const options = process.env.NODE_OPTIONS;
if (options === preloadOption) delete process.env.NODE_OPTIONS;
else if (options?.endsWith(' ' + preloadOption)) {
  process.env.NODE_OPTIONS = options.slice(0, -preloadOption.length - 1);
}
${emitWorkerTiming}
const main = process.argv[1];
if (isPinnedEntry(main, launcher.entry)) {
  if (launcher.bin === 'node') observeNodeEntry(launcher.entry);
  else observeNpmLauncher(launcher);
}

function isPinnedEntry(file, entry) {
  try {
    return file && realpathSync(file) === entry;
  } catch {
    return false;
  }
}

function observeNodeEntry(entry) {
  const startedAt = process.hrtime.bigint() - BigInt(Math.round(process.uptime() * 1e9));
  function confirm() {
    writeTiming('s', startedAt);
  }
  if (Module.registerHooks) {
    const urls = [pathToFileURL(entry).href, pathToFileURL(main).href];
    const hooks = Module.registerHooks({
      load(url, context, nextLoad) {
        const result = nextLoad(url, context);
        if (urls.includes(url)) {
          hooks.deregister();
          confirm();
        }
        return result;
      },
    });
    return;
  }
  const runMain = Module.runMain;
  Module.runMain = function (file) {
    Module.runMain = runMain;
    try {
      if (realpathSync(file || main) === entry) {
        accessSync(entry, constants.R_OK);
        confirm();
      }
    } catch {}
    return runMain.call(this, file);
  };
}

function observeNpmLauncher({ bin, entry }) {
  const codex = bin === 'codex';
  const resolveTool = Module.createRequire(entry).resolve;
  const roots = [];
  function addRoot(path) {
    try { roots.push(realpathSync(path)); } catch {}
  }
  addRoot(codex ? join(dirname(dirname(entry)), 'vendor') : join(dirname(entry), 'bin'));
  const platform = process.platform === 'android' ? 'linux' : process.platform;
  const platformPackage = codex ? '@openai/codex-' : '@anthropic-ai/claude-code-';
  for (const suffix of codex ? [''] : ['', '-musl']) {
    try {
      const pkg = dirname(resolveTool(platformPackage + platform + '-' + process.arch + suffix + '/package.json'));
      addRoot(codex ? join(pkg, 'vendor') : pkg);
    } catch {}
  }
  function isWorker(file) {
    if (!isAbsolute(file)) return false;
    const name = basename(file);
    const worker = codex
      ? /^codex(?:-[a-z0-9_-]+)?(?:\\.exe)?$/i.test(name)
      : /^claude(?:\\.exe)?$/i.test(name);
    if (!worker) return false;
    try {
      const target = realpathSync(file);
      return roots.some((root) => {
        const path = relative(root, target);
        return path && path !== '..' && !path.startsWith('..' + sep) && !isAbsolute(path);
      });
    } catch {
      return false;
    }
  }
  const execve = Object.getOwnPropertyDescriptor(process, 'execve');
  let bypassedExecve = false;
  if (codex && process.platform !== 'win32' && execve?.configurable && typeof execve.value === 'function') {
    Object.defineProperty(process, 'execve', {
      configurable: true,
      get() {
        bypassedExecve = true;
        return undefined;
      },
    });
  }
  const spawn = childProcess.spawn;
  childProcess.spawn = function (file, ...args) {
    const child = spawn.call(this, file, ...args);
    if (!isWorker(file)) return child;
    observeWorker(child);
    child.once('spawn', () => {
      childProcess.spawn = spawn;
      Module.syncBuiltinESMExports();
      if (bypassedExecve) Object.defineProperty(process, 'execve', execve);
    });
    if (bypassedExecve) {
      const kill = child.kill;
      child.kill = (signal) =>
        ['SIGINT', 'SIGTERM', 'SIGHUP'].includes(signal) ? false : kill.call(child, signal);
    }
    return child;
  };
  Module.syncBuiltinESMExports();
}
`;

const launchWorker = `
const { spawn } = require('node:child_process');
const { writeSync } = require('node:fs');
const { constants } = require('node:os');
const [, , proof, electron, preloadOption, kind, command, ...args] = process.argv;
const env = { ...process.env };
if (electron !== 'true') delete env.ELECTRON_RUN_AS_NODE;
if (preloadOption) {
  env.NODE_OPTIONS = env.NODE_OPTIONS === undefined
    ? preloadOption
    : env.NODE_OPTIONS + ' ' + preloadOption;
}
${emitWorkerTiming}
const child = spawn(command, args, { env, stdio: 'inherit' });
const signals = ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT'];
// Terminal signals already reach the worker, and af owns scoped descendant cleanup.
const waitForChild = () => {};
for (const signal of signals) process.on(signal, waitForChild);
if (kind === 'native') observeWorker(child);
if (kind === 'node') child.once('exit', () => writeTiming('e', process.hrtime.bigint()));
child.once('error', (error) => {
  process.stderr.write(error.message + '\\n');
  process.exitCode = 127;
});
child.once('exit', (code, signal) => {
  for (const name of signals) process.off(name, waitForChild);
  process.exitCode = signal ? 128 + constants.signals[signal] : code;
  if (signal) process.kill(process.pid, signal);
});
`;

export class ScopedWorkerLaunch {
  private readonly proof = `\x1e${randomUUID()}:`;
  private execution?: { startedAtMs: number; exitedAtMs?: number };
  private preloadDir?: string;
  private observing = false;
  finished?: Promise<void>;

  constructor(private readonly onStarted: WorkerStarted) {}

  private report(event: string): void {
    const time = Number(event.slice(1)) / 1_000_000;
    if (event.startsWith("s") && !this.execution) {
      this.execution = { startedAtMs: time };
      this.onStarted(this.execution);
    } else if (
      event.startsWith("e") &&
      this.execution &&
      this.execution.exitedAtMs === undefined &&
      time >= this.execution.startedAtMs
    ) {
      this.execution.exitedAtMs = time;
    }
  }

  command(
    file: string,
    args: readonly string[],
    keepElectron = false,
    script = "",
  ): [string, string[]] {
    const launcher = workerPreload(file, script);
    let preloadOption = "";
    if (launcher && launcher !== "unverified") {
      try {
        this.preloadDir = mkdtempSync(join(tmpdir(), "af-worker-"));
        const preloadPath = join(this.preloadDir, "witness.cjs");
        preloadOption = `--require ${JSON.stringify(preloadPath)}`;
        const source = `const proof = ${JSON.stringify(this.proof)};
const launcher = ${JSON.stringify(launcher)};
const preloadOption = ${JSON.stringify(preloadOption)};
${workerPreloadBody}`;
        writeFileSync(preloadPath, source, { mode: 0o600 });
      } catch {
        this.dispose();
        preloadOption = "";
      }
    }
    return [
      process.execPath,
      [
        "-e",
        launchWorker,
        "--",
        "worker",
        this.proof,
        String(keepElectron),
        preloadOption,
        launcher === null ? "native" : launcher === "unverified" ? "" : launcher.bin,
        file,
        ...args,
      ],
    ];
  }

  dispose(): void {
    if (this.observing || !this.preloadDir) return;
    try {
      rmSync(this.preloadDir, { recursive: true, force: true });
    } catch {}
    this.preloadDir = undefined;
  }

  observe(child: {
    stderr: ChildProcess["stderr"];
    once(event: "close", listener: () => void): void;
  }): void {
    this.observing = true;
    child.once("close", () => {
      this.observing = false;
      this.dispose();
    });
    const stderr = child.stderr;
    if (!stderr) return;
    const complete = Promise.withResolvers<void>();
    this.finished = complete.promise;
    const proof = this.proof;
    let pending = "";
    stderr.setEncoding("utf8");
    const filtered = new Transform({
      decodeStrings: false,
      transform: (chunk: string, _encoding, done) => {
        pending += chunk;
        let diagnostic = "";
        for (;;) {
          const index = pending.indexOf(proof);
          if (index < 0) break;
          const payload = pending.slice(index + proof.length);
          const timing = /^[se]\d{0,20}/.exec(payload)?.[0];
          if (timing && timing.length > 1 && payload[timing.length] === "\x1f") {
            diagnostic += pending.slice(0, index);
            this.report(timing);
            pending = payload.slice(timing.length + 1);
            continue;
          }
          if (!payload || timing === payload) {
            diagnostic += pending.slice(0, index);
            pending = pending.slice(index);
            return done(null, diagnostic);
          }
          diagnostic += pending.slice(0, index + 1);
          pending = pending.slice(index + 1);
        }
        let keep = Math.min(pending.length, proof.length - 1);
        while (keep > 0 && !proof.startsWith(pending.slice(-keep))) keep--;
        diagnostic += pending.slice(0, pending.length - keep);
        pending = pending.slice(pending.length - keep);
        done(null, diagnostic);
      },
      flush(done) {
        done(null, pending);
        complete.resolve();
      },
    });
    child.stderr = stderr.pipe(filtered);
    child.once("close", () => complete.resolve());
  }
}
