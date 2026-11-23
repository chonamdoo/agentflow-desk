import type { ChildProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { Transform } from "node:stream";

const launchWorker = `
const { spawn } = require('node:child_process');
const { writeSync } = require('node:fs');
const { constants } = require('node:os');
const [, , proof, electron, command, ...args] = process.argv;
const env = { ...process.env };
if (electron !== 'true') delete env.ELECTRON_RUN_AS_NODE;
const child = spawn(command, args, { env, stdio: 'inherit' });
const forwards = new Map();
for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT']) {
  const forward = () => child.kill(signal);
  forwards.set(signal, forward);
  process.on(signal, forward);
}
child.once('spawn', () => {
  try { writeSync(2, proof); } catch {}
});
child.once('error', (error) => {
  process.stderr.write(error.message + '\\n');
  process.exitCode = 127;
});
child.once('exit', (code, signal) => {
  for (const [name, forward] of forwards) process.off(name, forward);
  process.exitCode = signal ? 128 + constants.signals[signal] : code;
  if (signal) process.kill(process.pid, signal);
});
`;

export class ScopedWorkerLaunch {
  private readonly proof = `\n${randomUUID()}\n`;
  finished?: Promise<void>;

  constructor(private readonly onStarted: () => void) {}

  command(file: string, args: readonly string[], keepElectron = false): [string, string[]] {
    return [
      process.execPath,
      ["-e", launchWorker, "--", "worker", this.proof, String(keepElectron), file, ...args],
    ];
  }

  observe(child: ChildProcess): void {
    const stderr = child.stderr;
    if (!stderr) return;
    const complete = Promise.withResolvers<void>();
    this.finished = complete.promise;
    const proof = this.proof;
    let pending = "";
    let confirmed = false;
    const onStarted = this.onStarted;
    stderr.setEncoding("utf8");
    const filtered = new Transform({
      decodeStrings: false,
      transform(chunk: string, _encoding, done) {
        if (confirmed) return done(null, chunk);
        pending += chunk;
        const index = pending.indexOf(proof);
        if (index !== -1) {
          confirmed = true;
          const diagnostic = pending.slice(0, index) + pending.slice(index + proof.length);
          pending = "";
          onStarted();
          complete.resolve();
          return done(null, diagnostic);
        }
        const keepAt = Math.max(0, pending.length - proof.length + 1);
        const diagnostic = pending.slice(0, keepAt);
        pending = pending.slice(keepAt);
        done(null, diagnostic);
      },
      flush(done) {
        complete.resolve();
        done(null, pending);
      },
    });
    child.stderr = stderr.pipe(filtered);
    child.once("close", () => complete.resolve());
  }
}
