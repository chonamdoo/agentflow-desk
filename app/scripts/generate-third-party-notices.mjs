import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

function cmpText(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function normalizeUrl(raw) {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function collectNpmRows(npmLicensesJson) {
  const seen = new Map();
  for (const [groupLicense, entries] of Object.entries(npmLicensesJson ?? {})) {
    if (!Array.isArray(entries)) continue;
    for (const entry of entries) {
      if (!entry || typeof entry.name !== "string") continue;
      const versions = Array.isArray(entry.versions) ? entry.versions : [];
      const license =
        typeof entry.license === "string" && entry.license.trim()
          ? entry.license.trim()
          : groupLicense;
      const source = normalizeUrl(entry.homepage) ?? normalizeUrl(entry.author) ?? "";
      for (const version of versions) {
        if (typeof version !== "string" || !version.trim()) continue;
        const key = `${entry.name}@${version}\0${license}`;
        if (!seen.has(key)) {
          seen.set(key, { name: entry.name, version: version.trim(), license, source });
        }
      }
    }
  }
  return [...seen.values()].sort(
    (a, b) =>
      cmpText(a.name, b.name) || cmpText(a.version, b.version) || cmpText(a.license, b.license),
  );
}

function collectCargoRows(cargoMetadataJson) {
  const packages = Array.isArray(cargoMetadataJson?.packages) ? cargoMetadataJson.packages : [];
  const seen = new Map();
  for (const pkg of packages) {
    if (!pkg || typeof pkg.name !== "string" || typeof pkg.version !== "string") continue;
    if (pkg.source === null || pkg.source === undefined) continue;
    const license =
      typeof pkg.license === "string" && pkg.license.trim()
        ? pkg.license.trim()
        : pkg.license_file
          ? "see crate license file"
          : "Unknown";
    const source =
      normalizeUrl(pkg.repository) ??
      normalizeUrl(pkg.homepage) ??
      (Array.isArray(pkg.authors) && typeof pkg.authors[0] === "string"
        ? pkg.authors[0].trim()
        : "");
    const key = `${pkg.name}@${pkg.version}\0${license}`;
    if (!seen.has(key)) {
      seen.set(key, { name: pkg.name, version: pkg.version, license, source });
    }
  }
  return [...seen.values()].sort(
    (a, b) =>
      cmpText(a.name, b.name) || cmpText(a.version, b.version) || cmpText(a.license, b.license),
  );
}

function formatPackageLines(rows) {
  return rows.map((row) =>
    row.source
      ? `- ${row.name}@${row.version} (${row.license}) - ${row.source}`
      : `- ${row.name}@${row.version} (${row.license})`,
  );
}

export function buildThirdPartyNotices({
  codeDenLicense,
  agentFlowLicense,
  npmLicensesJson,
  cargoMetadataJson,
}) {
  const jsRows = collectNpmRows(npmLicensesJson);
  const rustRows = collectCargoRows(cargoMetadataJson);

  const sections = [
    "AgentFlow Desk Third-Party Notices",
    "==================================",
    "",
    "This distribution incorporates CodeDen (MIT), agentFlow (MIT), and open-source",
    "JavaScript/Node and Rust packages listed below.",
    "",
    "CodeDen Upstream Notice",
    "-----------------------",
    codeDenLicense.trim(),
    "",
    "agentFlow Core Notice",
    "---------------------",
    agentFlowLicense.trim(),
    "",
    `JavaScript / Node Packages (${jsRows.length})`,
    "-----------------------------------------",
    ...formatPackageLines(jsRows),
    "",
    `Rust Crates (agentFlow / af) (${rustRows.length})`,
    "-----------------------------------------------",
    ...formatPackageLines(rustRows),
    "",
  ];
  return sections.join("\n");
}

function resolveDefaultAgentFlowDir(appRoot) {
  if (process.env.AGENTFLOW_CORE_DIR) return resolve(process.env.AGENTFLOW_CORE_DIR);
  const repoRoot = resolve(appRoot, "..");
  const candidates = [resolve(repoRoot, "..", "agentFlow")];
  try {
    const commonDir = execFileSync("git", ["-C", repoRoot, "rev-parse", "--git-common-dir"], {
      encoding: "utf8",
    }).trim();
    if (commonDir) {
      candidates.push(resolve(dirname(resolve(repoRoot, commonDir)), "..", "agentFlow"));
    }
  } catch {}
  const found = candidates.find((dir) => existsSync(resolve(dir, "Cargo.toml")));
  if (!found) {
    throw new Error(
      "Could not locate agentFlow checkout; pass --agentflow-dir or AGENTFLOW_CORE_DIR",
    );
  }
  return found;
}

export function collectThirdPartyNotices({ appRoot, agentFlowDir }) {
  const resolvedApp = resolve(appRoot);
  const resolvedCore = resolve(agentFlowDir ?? resolveDefaultAgentFlowDir(resolvedApp));
  const codeDenLicense = readFileSync(resolve(resolvedApp, "LICENSE"), "utf8");
  const agentFlowLicense = readFileSync(resolve(resolvedCore, "LICENSE"), "utf8");

  const pnpmRaw = execFileSync("pnpm", ["--dir", resolvedApp, "licenses", "list", "--json"], {
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
  });
  const cargoRaw = execFileSync(
    "cargo",
    [
      "metadata",
      "--format-version",
      "1",
      "--locked",
      "--offline",
      "--manifest-path",
      resolve(resolvedCore, "Cargo.toml"),
    ],
    { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 },
  );

  return buildThirdPartyNotices({
    codeDenLicense,
    agentFlowLicense,
    npmLicensesJson: JSON.parse(pnpmRaw),
    cargoMetadataJson: JSON.parse(cargoRaw),
  });
}

function main() {
  const { values } = parseArgs({
    options: {
      "app-root": { type: "string" },
      "agentflow-dir": { type: "string" },
      out: { type: "string" },
      check: { type: "boolean", default: false },
    },
  });
  const appRoot = resolve(values["app-root"] ?? resolve(import.meta.dirname, ".."));
  const outPath = resolve(values.out ?? resolve(appRoot, "THIRD_PARTY_NOTICES.txt"));
  const text = collectThirdPartyNotices({ appRoot, agentFlowDir: values["agentflow-dir"] });

  if (values.check) {
    if (!existsSync(outPath)) {
      throw new Error(`Missing notices file: ${outPath}`);
    }
    const existing = readFileSync(outPath, "utf8");
    if (existing !== text) {
      throw new Error(`THIRD_PARTY_NOTICES.txt is out of date at ${outPath}`);
    }
    return;
  }

  writeFileSync(outPath, text, "utf8");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main();
}
