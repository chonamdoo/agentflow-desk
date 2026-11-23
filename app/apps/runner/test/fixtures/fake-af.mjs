import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";

const argv = process.argv.slice(2);
const split = argv.indexOf("--");
const flags = argv.slice(0, split);
const statusFile = flags[flags.indexOf("--status-file") + 1];
const [command, ...args] = argv.slice(split + 1);

const worker = spawn(command, args, { stdio: "inherit" });
writeFileSync(
  statusFile,
  JSON.stringify({ scope: "admitted", worker: worker.pid, path: process.env.PATH ?? null }),
);

if (!process.env.FAKE_AF_IGNORE_PARENT_DEATH) {
  const parent = process.ppid;
  setInterval(() => {
    if (process.ppid === parent) return;
    try {
      process.kill(worker.pid, "SIGKILL");
    } catch {}
    process.exit(0);
  }, 50);
}

worker.on("exit", (code) => process.exit(code ?? 1));
