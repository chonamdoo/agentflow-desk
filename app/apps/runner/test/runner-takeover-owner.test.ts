import { describe, expect, it } from "vitest";
import { isLockOwner } from "../src/lock";
import type { ProcessRow } from "../src/process/inside";
import { lockOf, useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("isLockOwner (#588)", () => {
  const lock = lockOf({ pid: 42, startedAt: "2026-11-21T10:00:05.000Z" });
  const row = (over: Partial<ProcessRow>): ProcessRow => ({
    pid: 42,
    ppid: 1,
    exe: null,
    commandLine: "node runner.js --home /home/me/.codeden",
    cwd: null,
    startedAt: Date.parse("2026-11-21T10:00:04.000Z"),
    ...over,
  });

  it("is the runner that started before its lock, for this home", () => {
    expect(isLockOwner(row({}), lock, "/home/me/.codeden")).toBe(true);
  });

  it.each([
    ["server.js", "-r", "runner.js"],
    ["server.js", "-r", "preload.js", "runner.js"],
    ["-r", "runner.js", "server.js"],
    ["-e", "runner.js"],
  ])("rejects a runner mention outside the entrypoint in %j", (...args) => {
    const argv = ["node", ...args, "--home", "/var/my home"];
    expect(isLockOwner(row({ argv }), lock, "/var/my home")).toBe(false);
    expect(isLockOwner(row({ commandLine: argv.join(" ") }), lock, "/var/my home")).toBe(false);
  });

  it("recognizes a flattened absolute runner script and loader path containing spaces", () => {
    const loader = fixture.scriptPath("First Second Third", "preload.js");
    const entry = fixture.scriptPath("Code Den App", "runner.js");
    const commandLine = `node -r ${loader} ${entry} --home /var/home`;
    expect(isLockOwner(row({ commandLine }), lock, "/var/home")).toBe(true);
  });

  it("does not merge an extensionless Node entrypoint with a later runner argument", () => {
    fixture.scriptPath("bin", "server");
    const entry = fixture.scriptPath("bin/server app", "runner.js");
    const commandLine = `node ${entry} --home /var/home`;
    expect(isLockOwner(row({ commandLine }), lock, "/var/home")).toBe(false);
  });

  it("does not match a bundle executable mentioned after another entrypoint", () => {
    const bundle = fixture.scriptPath("CodeDen.app/Contents/MacOS", "CodeDen");
    const commandLine = `node server.js ${bundle} runner --home /var/home`;
    expect(isLockOwner(row({ commandLine }), lock, "/var/home")).toBe(false);
  });

  it("keeps whitespace and flag-like suffixes in flattened homes", () => {
    const homeArg = "/var/my  home -old --fake-old ";
    const flat = row({ commandLine: `node runner.js --home ${homeArg} --fake` });
    expect(isLockOwner(flat, lock, homeArg)).toBe(true);
    expect(isLockOwner(flat, lock, "/var/my  home -old")).toBe(false);
  });

  it.each([["--home", "/var/my home"], ["--home=/var/my home"]])(
    "rejects --home after the runner's argument terminator in %j",
    (...args) => {
      const argv = ["node", "runner.js", "--", ...args];
      expect(isLockOwner(row({ argv }), lock, "/var/my home")).toBe(false);
      expect(isLockOwner(row({ commandLine: argv.join(" ") }), lock, "/var/my home")).toBe(false);
    },
  );

  it("is never a process that reused the pid later, one for another home or an unknown one", () => {
    const spacedEntry = fixture.scriptPath("Code Den", "runner.js");
    const bundle = fixture
      .scriptPath("AgentFlow Desk.app/Contents/MacOS", "AgentFlow Desk")
      .replaceAll("\\", "/");
    const later = row({ startedAt: Date.parse("2026-11-21T11:00:00.000Z") });
    expect(isLockOwner(later, lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(row({}), lock, "/home/other/.codeden")).toBe(false);
    expect(isLockOwner(row({}), lock, "/home/me/.code")).toBe(false);
    const sibling = row({ commandLine: "node runner.js --home /home/me/.codeden-dev" });
    expect(isLockOwner(sibling, lock, "/home/me/.codeden")).toBe(false);
    const quoted = row({ commandLine: 'node runner.js --home "C:\\Users\\Me Too\\.codeden"' });
    expect(isLockOwner(quoted, lock, "C:\\Users\\Me Too\\.codeden")).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home=/home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node server.js --home /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --dir /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "/usr/bin/python3 --home /tmp/runner-test/home" }),
        lock,
        "/tmp/runner-test/home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine:
            'node "C:\\Program Files\\CodeDen\\runner.js" --home "C:\\Users\\Me Too\\.codeden"',
        }),
        lock,
        "C:\\Users\\Me Too\\.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: 'node server.js --config="runner.js" --home /home/me/.codeden',
        }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: "node server.js --config /settings/runner.js --home /home/me/.codeden",
        }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["/usr/bin/node", "/opt/Code Den/runner.js", "--home", "/var/my home"],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: `node ${spacedEntry} --home /var/my home`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: `node ${spacedEntry} --home /var/my home-sibling`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/opt/codeden/codeden",
            "/opt/codeden/resources/app/runner.js",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/opt/custom-electron/electron",
            "/opt/custom-electron/runner.js",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/usr/bin/node",
            "--import",
            "/repo/node_modules/tsx/dist/loader.mjs",
            "/repo/apps/runner/src/main.ts",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: "node --unknown-flag /opt/Code Den/runner.js other.js --home /var/my home",
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: [
            "/usr/bin/node",
            "/opt/Code Den/server.js",
            "--config",
            "/opt/Code Den/runner.js",
            "--home",
            "/var/my home",
          ],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(row({ commandLine: "node main.js --home /var/my home" }), lock, "/var/my home"),
    ).toBe(false);
    expect(
      isLockOwner(row({ commandLine: "cat runner.js --home /var/my home" }), lock, "/var/my home"),
    ).toBe(false);
    expect(
      isLockOwner(row({ commandLine: "python main.js --home /var/my home" }), lock, "/var/my home"),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: 'echo "do not match --home /var/my home"' }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["/usr/bin/node", "main.js", "--home", "/var/my home"],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["/usr/bin/node", "runner.js", "--home", "/var/my home-sibling"],
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "codeden-runner --home /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "codeden runner --home /home/me/.codeden" }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["node", "runner.js", "--home", "/first", "--home", "/second"],
        }),
        lock,
        "/second",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["node", "runner.js", "--home", "/first", "--home", "/second"],
        }),
        lock,
        "/first",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /first --home /second" }),
        lock,
        "/second",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /first --home /second" }),
        lock,
        "/first",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /path/to/my long project/sub --fake" }),
        lock,
        "/path/to/my long project/sub",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({ commandLine: "node runner.js --home /path/to/my long project/sub --fake" }),
        lock,
        "/path/to/my",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: `${bundle} runner --home /var/my home`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: `${bundle} runner.js --home /var/my home`,
        }),
        lock,
        "/var/my home",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: "node server.js runner.js --home /home/me/.codeden",
        }),
        lock,
        "/home/me/.codeden",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: "node runner.js --home /path/to/my home -old",
        }),
        lock,
        "/path/to/my home -old",
      ),
    ).toBe(true);
    expect(
      isLockOwner(
        row({
          commandLine: "node runner.js --home /path/to/my home -old",
        }),
        lock,
        "/path/to/my home",
      ),
    ).toBe(false);
    expect(
      isLockOwner(
        row({
          commandLine: null,
          argv: ["node", "runner.js", '--home="/quoted/path"'],
        }),
        lock,
        '"/quoted/path"',
      ),
    ).toBe(true);
    expect(isLockOwner(row({ commandLine: null }), lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(row({ startedAt: null }), lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(row({ pid: 43 }), lock, "/home/me/.codeden")).toBe(false);
    expect(isLockOwner(undefined, lock, "/home/me/.codeden")).toBe(false);
  });
});
