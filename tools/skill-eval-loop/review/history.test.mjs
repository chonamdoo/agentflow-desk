import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  HISTORY_CASES,
  checkVariantPair,
  formatHunks,
  verifyHistoryEvalSet,
} from "./history-eval.mjs";

const script = fileURLToPath(new URL("./history.mjs", import.meta.url));
const file = "src/실험 자료.txt";

function repo(t) {
  const cwd = mkdtempSync(join(tmpdir(), "history-test-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const env = {
    PATH: process.env.PATH,
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_ALLOW_PROTOCOL: "",
    GIT_TERMINAL_PROMPT: "0",
  };
  const git = (...args) =>
    execFileSync("git", args, { cwd, env, encoding: "utf8", stdio: "pipe" }).trim();
  const write = (name, data) => writeFileSync(join(cwd, name), data);
  const commit = (message) => {
    git("add", ".");
    git("commit", "-qm", message);
    return git("rev-parse", "HEAD");
  };
  git("init", "-q", "-b", "main");
  git("config", "user.name", "Fixture");
  git("config", "user.email", "fixture@example.invalid");
  mkdirSync(join(cwd, "src"));
  write(".gitattributes", "*.txt diff=fixture\n");
  write(file, "initial\n");
  write("src/other.txt", "other\n");
  const first = commit("setup");
  write(file, "changed\n");
  write("src/other.txt", "do not include this\n");
  const second = commit("fix(input): accept spaces");
  const runWithPath = (path, ...args) =>
    spawnSync(process.execPath, [script, ...args], {
      cwd: join(cwd, "src"),
      encoding: "utf8",
      env: { ...env, PATH: path, GIT_DIR: "wrong-directory" },
    });
  const run = (...args) => runWithPath(env.PATH, ...args);
  const read = (...args) => {
    const result = run(...args);
    assert.equal(result.status, 0, result.stderr);
    return result.stdout;
  };
  return { cwd, git, write, commit, first, second, run, runWithPath, read };
}

function gitWithoutLazyFetchOption(t) {
  const bin = mkdtempSync(join(tmpdir(), "history-old-git-"));
  t.after(() => rmSync(bin, { recursive: true, force: true }));
  const real = execFileSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).trim();
  const fake = join(bin, "git");
  writeFileSync(
    fake,
    [
      "#!/bin/sh",
      'for arg in "$@"; do',
      '  if [ "$arg" = "--no-lazy-fetch" ]; then echo "unknown option: --no-lazy-fetch" >&2; exit 129; fi',
      "done",
      `exec "${real}" "$@"`,
      "",
    ].join("\n"),
  );
  chmodSync(fake, 0o755);
  return bin + ":" + process.env.PATH;
}

test("works with Git releases that lack the no-lazy-fetch option", (t) => {
  const { runWithPath, second } = repo(t);
  const path = gitWithoutLazyFetchOption(t);
  const list = runWithPath(path);
  assert.equal(list.status, 0, list.stderr);
  assert.match(list.stdout, /^[a-f0-9]+ fix\(input\): accept spaces\n$/);
  const diff = runWithPath(path, second, file);
  assert.equal(diff.status, 0, diff.stderr);
  assert.match(diff.stdout, /-initial\n\+changed\n/);
});

test("limits recent candidate titles without classifying unrelated commits", (t) => {
  const { write, commit, read } = repo(t);
  write("third", "3");
  commit("자료 수정");
  write("fourth", "4");
  const revert = commit("Revert earlier change");
  write("fifth", "5");
  commit("docs: prefix policy\n\nFixes an example");
  const latest = read("2");
  assert.equal(latest.split(" ")[0], revert);
  assert.match(latest, /^[a-f0-9]+ Revert earlier change\n[a-f0-9]+ 자료 수정\n$/);
  assert.match(read(), new RegExp("^" + latest + "[a-f0-9]+ fix\\(input\\): accept spaces\\n$"));
});

test("isolates the selected file and suppresses configured external programs", (t) => {
  const { cwd, git, read, second } = repo(t);
  for (const key of [
    "diff.external",
    "diff.fixture.command",
    "diff.fixture.textconv",
    "core.fsmonitor",
  ]) {
    git("config", key, "touch invoked; exit 1");
  }
  const diff = read(second, file);
  assert.match(diff, /^diff --git a\/src\/실험 자료.txt b\/src\/실험 자료.txt\n/);
  assert.match(diff, /-initial\n\+changed\n/);
  assert.doesNotMatch(diff, /other.txt|do not include/);
  assert.equal(existsSync(join(cwd, "invoked")), false);
});

test("uses the first merge parent and preserves added or deleted file diffs", (t) => {
  const { git, write, commit, first, second, read } = repo(t);
  git("checkout", "-qb", "topic", first);
  write(file, "topic\n");
  const topic = commit("topic");
  const merge = git("commit-tree", "HEAD^{tree}", "-p", second, "-p", topic, "-m", "merge");
  assert.match(read(merge, file), /-changed\n\+topic\n/);
  write("added", "new\n");
  assert.match(read(commit("add"), "added"), /new file mode/);
  git("rm", "-q", "added");
  assert.match(read(commit("delete"), "added"), /deleted file mode/);
});

test("fails locally for a missing partial-clone blob without invoking the remote", (t) => {
  const { git, cwd, run, second } = repo(t);
  const blob = git("rev-parse", second + ":" + file);
  git("remote", "add", "origin", cwd);
  git("config", "remote.origin.promisor", "true");
  git("config", "remote.origin.uploadpack", "touch contacted; exit 1");
  rmSync(join(cwd, ".git", "objects", blob.slice(0, 2), blob.slice(2)));
  const result = run(second, file);
  assert.equal(result.status, 1);
  assert.equal(result.stdout, "");
  assert.equal(existsSync(join(cwd, "contacted")), false);
  assert.equal(existsSync(join(cwd, ".git", "contacted")), false);
});

test("rejects ambiguous revisions, directories, pathspecs and invalid limits without output", (t) => {
  const { first, second, run } = repo(t);
  const invalid = [
    ["-1"],
    ["0"],
    ["1001"],
    ["--all"],
    [first, file],
    [second.slice(0, 12), file],
    ["HEAD", file],
    ["--help", file],
    [second, file, "src/other.txt"],
    ...[
      "src",
      "src/*",
      ":(glob)**",
      "--stat",
      "/etc/passwd",
      "../file",
      "src/../file",
      "src/./file",
      "src//file",
      "src/\nfile",
      "unchanged",
      ".gitattributes",
      "",
    ].map((path) => [second, path]),
  ];
  for (const args of invalid) {
    const result = run(...args);
    assert.equal(result.status, 1, JSON.stringify(args));
    assert.equal(result.stdout, "");
    assert(result.stderr.trim());
  }
});

test("a linked regression runner fails if no test can start", (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "regression-entry-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const entry = join(cwd, "run.mjs");
  symlinkSync(fileURLToPath(new URL("./regression.mjs", import.meta.url)), entry);
  const result = spawnSync(process.execPath, [entry, "--run"], {
    cwd, encoding: "utf8", env: { PATH: cwd },
  });
  assert.ifError(result.error);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /cargo ENOENT/);
});

test("history reproducible eval set verifies variant-bound controls and rejects swapped pairs", () => {
  const report = verifyHistoryEvalSet();
  assert.equal(report.classes, 6);
  assert.equal(report.cases, 12);
  assert.equal(report.defective, 6);
  assert.equal(report.controls, 6);
  for (const entry of HISTORY_CASES) {
    const { defective, clean } = entry.buildVariants();
    assert.throws(() => checkVariantPair(entry, clean, defective));
    assert.throws(() => checkVariantPair(entry, clean, clean));
  }
  const diff = formatHunks("x.txt", 1, ["a", "b", "c", "d", "e", "f", "g"], ["a", "B", "c", "d", "e", "F", "g"], 1);
  assert.equal((diff.match(/^@@ /gm) ?? []).length, 2);
  const cli = spawnSync(
    process.execPath,
    [fileURLToPath(new URL("./history-eval.mjs", import.meta.url)), "--check"],
    { encoding: "utf8" },
  );
  assert.equal(cli.status, 0, cli.stderr);
  assert.equal(JSON.parse(cli.stdout).checks.length, 6);
});
