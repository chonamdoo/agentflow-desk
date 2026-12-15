import { execFileSync } from "node:child_process";

const usage = "Usage: node history.mjs [limit 1..1000] | <fullSHA> <repository-relative-file>";

function git(cwd, ...args) {
  return execFileSync(
    "git",
    [
      "--no-pager",
      "--no-replace-objects",
      "--literal-pathspecs",
      "-c",
      "core.fsmonitor=false",
      "-c",
      "core.hooksPath=/dev/null",
      "-c",
      "core.quotePath=false",
      ...args,
    ],
    {
      cwd,
      env: {
        PATH: process.env.PATH,
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_NOSYSTEM: "1",
        GIT_ALLOW_PROTOCOL: "",
        GIT_NO_LAZY_FETCH: "1",
        GIT_TERMINAL_PROMPT: "0",
      },
      stdio: ["ignore", "pipe", "pipe"],
      maxBuffer: 16 * 1024 * 1024,
    },
  );
}

function candidates(limit = "20") {
  if (!/^(?:[1-9]\d{0,2}|1000)$/.test(limit)) throw new Error(usage);
  const history = git(
    process.cwd(),
    "log",
    "--no-show-signature",
    "--no-notes",
    "--no-decorate",
    "--no-patch",
    "--format=%H %s",
    "HEAD",
    "--",
  );
  const pattern =
    /\b(?:fix(?:es|ed|ing)?|hotfix|revert(?:ed|ing)?|rollback|bugfix|regression)\b|수정|복구|복원|되돌리|되돌림|회귀/iu;
  const rows = history
    .toString()
    .split("\n")
    .filter((line) => pattern.test(line))
    .slice(0, Number(limit));
  for (const row of rows) process.stdout.write(row.replace(/[\p{Cc}\p{Cf}]/gu, " ") + "\n");
}

function patch(sha, file) {
  if (
    !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(sha) ||
    /^-/.test(file) ||
    /[\p{Cc}\\:*?\[\]]/u.test(file) ||
    file.split("/").some((part) => !part || part === "." || part === "..")
  ) {
    throw new Error(usage);
  }
  const root = git(process.cwd(), "rev-parse", "--show-toplevel").toString().replace(/\n$/, "");
  const [commit, parent] = git(root, "rev-list", "--parents", "-1", sha, "--")
    .toString()
    .trim()
    .split(" ");
  if (commit !== sha.toLowerCase() || !parent)
    throw new Error("Expected a full commit ID with a first parent");
  for (const revision of [parent, commit]) {
    const entry = git(root, "ls-tree", "-z", revision, "--", file).toString();
    if (entry && (!/^100(?:644|755) blob /.test(entry) || entry.split("\t")[1] !== file + "\0")) {
      throw new Error("Expected a single regular file");
    }
  }
  const result = git(
    root,
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-renames",
    "--no-color",
    "--no-relative",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--submodule=short",
    parent,
    commit,
    "--",
    file,
  );
  if (!result.length) throw new Error("No change for that file");
  process.stdout.write(result);
}

try {
  const args = process.argv.slice(2);
  if (args.length < 2) candidates(...args);
  else if (args.length === 2) patch(...args);
  else throw new Error(usage);
} catch (error) {
  console.error("status" in error ? "Cannot read local Git history" : error.message);
  process.exitCode = 1;
}
