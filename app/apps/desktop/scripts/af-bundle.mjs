import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  statSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";

const PLATFORM_MAP = {
  "darwin:arm64": "darwin-arm64",
  "darwin:x64": "darwin-x64",
  "linux:x64": "linux-x64",
  "linux:arm64": "linux-arm64",
  "win32:x64": "win32-x64",
};

export function vendorPlatformKey(platform, arch) {
  const key = PLATFORM_MAP[`${platform}:${arch}`];
  if (!key) throw new Error(`Unsupported vendor af target: ${platform}/${arch}`);
  return key;
}

export function vendorBinNames(platform) {
  return platform === "win32"
    ? { exeName: "af.exe", linkName: "afx.exe" }
    : { exeName: "af", linkName: "afx" };
}

export function resolveVendorAfDir(desktopRoot) {
  if (process.env.AFDESK_VENDOR_AF_DIR) return resolve(process.env.AFDESK_VENDOR_AF_DIR);
  return resolve(desktopRoot, "../../vendor/af");
}

export function parseSha256Sums(content) {
  const map = new Map();
  for (const rawLine of content.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const match = /^([a-f0-9]{64})[ \t]+\*?(.+)$/i.exec(line);
    if (!match) throw new Error(`Invalid SHA256SUMS line: ${rawLine}`);
    const rel = match[2].trim().replace(/^\.\//, "").replaceAll("\\", "/");
    map.set(rel, match[1].toLowerCase());
  }
  return map;
}

function fileSha256(filePath) {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex").toLowerCase();
}

export function verifyVendorAfBundle({ vendorDir, platform, arch }) {
  const manifestPath = join(vendorDir, "SHA256SUMS");
  if (!existsSync(manifestPath)) {
    throw new Error(`Missing vendor af SHA256SUMS at ${manifestPath}`);
  }
  const sums = parseSha256Sums(readFileSync(manifestPath, "utf8"));
  const platformKey = vendorPlatformKey(platform, arch);
  const { exeName, linkName } = vendorBinNames(platform);
  const relPath = `${platformKey}/${exeName}`;
  const expectedSha256 = sums.get(relPath);
  if (!expectedSha256) {
    throw new Error(`Missing ${relPath} entry in ${manifestPath}`);
  }
  const exePath = join(vendorDir, platformKey, exeName);
  if (!existsSync(exePath) || !statSync(exePath).isFile()) {
    throw new Error(`Missing vendor af binary at ${exePath}`);
  }
  const actualSha256 = fileSha256(exePath);
  if (actualSha256 !== expectedSha256) {
    throw new Error(
      `SHA-256 mismatch for ${relPath}: expected ${expectedSha256}, got ${actualSha256}`,
    );
  }
  return { platformKey, exePath, exeName, linkName, sha256: actualSha256 };
}

function removeExistingLinkOrFile(targetPath) {
  try {
    lstatSync(targetPath);
    unlinkSync(targetPath);
  } catch (error) {
    if (error?.code !== "ENOENT") throw error;
  }
}

export function stageBundledAf({ resourcesDir, vendorDir, platform, arch }) {
  const verified = verifyVendorAfBundle({ vendorDir, platform, arch });
  const binDir = join(resourcesDir, "bin");
  mkdirSync(binDir, { recursive: true });
  const targetDest = join(binDir, verified.exeName);
  const linkDest = join(binDir, verified.linkName);
  removeExistingLinkOrFile(targetDest);
  copyFileSync(verified.exePath, targetDest);
  if (platform !== "win32") chmodSync(targetDest, 0o755);
  removeExistingLinkOrFile(linkDest);
  if (platform === "win32") {
    copyFileSync(targetDest, linkDest);
  } else {
    symlinkSync(verified.exeName, linkDest);
  }
  const sha256SumsPath = join(resourcesDir, "SHA256SUMS");
  writeFileSync(sha256SumsPath, `${verified.sha256}  bin/${verified.exeName}\n`, "utf8");
  return {
    binDir,
    afDest: targetDest,
    afxDest: linkDest,
    sha256: verified.sha256,
    sha256SumsPath,
  };
}
