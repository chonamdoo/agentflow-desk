import { spawnResolved } from "../../../../packages/providers/src/util/exec";

const [afPath, statusFile] = process.argv.slice(2);
if (!afPath || !statusFile) throw new Error("usage: leaf-runner <af> <status-file>");

const child = spawnResolved(
  { kind: "native", path: process.execPath },
  ["-e", "setInterval(() => {}, 1000)"],
  { stdio: "ignore", env: process.env },
  {
    session: "s-leaf",
    scope: { run: "run-leaf", task: "t1", attempt: 1, statusFile, afPath },
  },
);

child.once("spawn", () => process.stdout.write("spawned\n"));
setInterval(() => {}, 1000);
