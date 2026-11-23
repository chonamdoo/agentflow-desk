import { writeFileSync } from "node:fs";
import { join } from "node:path";

// A stand-in for the desktop server (`dist/server.js`) whose close never finishes: it reports
// ready, then ignores the app's `shutdown` request. With STUCK_SERVER_MODE=ignore-term it also
// ignores SIGTERM, so only SIGKILL ends it.
const recordPath = process.env.STUCK_SERVER_MODE === "record-path";
const home = process.argv[process.argv.indexOf("--home") + 1];
if (recordPath) {
  writeFileSync(join(home, "server-path"), process.env.PATH ?? "");
  writeFileSync(join(home, "server-shell-applied"), process.env.CODEDEN_LOGIN_SHELL_APPLIED ?? "");
}
const delayedReady =
  process.env.STUCK_SERVER_MODE === "delayed-ready" ||
  process.env.STUCK_SERVER_MODE === "delayed-ignore-term" ||
  process.env.STUCK_SERVER_MODE === "no-ready";
process.on("message", (message) => {
  if (delayedReady && message.type === "emit-ready") {
    process.send({
      type: "ready",
      url: "http://127.0.0.1:1",
      port: 1,
      launchUrl: "http://127.0.0.1:1/",
      version: "0.0.0",
    });
  }
  if (recordPath && message.type === "shutdown") process.exit(0);
});
if (
  process.env.STUCK_SERVER_MODE === "ignore-term" ||
  process.env.STUCK_SERVER_MODE === "delayed-ignore-term"
)
  process.on("SIGTERM", () => writeFileSync(join(home, "server-sigterm"), ""));
setInterval(() => {}, 1_000);
writeFileSync(join(home, "server-listening"), "");
if (!delayedReady) {
  process.send({
    type: "ready",
    url: "http://127.0.0.1:1",
    port: 1,
    launchUrl: "http://127.0.0.1:1/",
    version: "0.0.0",
  });
}
