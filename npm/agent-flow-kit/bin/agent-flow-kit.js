#!/usr/bin/env node
// agent-flow-kit npm launcher (design §32.x feat/1b-packaging; packaging r1 §3.2).
//
// The af binary ships inside a per-platform package (agent-flow-kit-<os>-<cpu>,
// an exact-version optional dependency). This file only finds that binary,
// checks its sha256 against manifest.json (written when the packages were
// packed) and runs it with the same argv, stdin, stdout and stderr. Nothing
// is downloaded or built, no package has lifecycle scripts, and there is no
// PATH fallback: a missing, mismatched or unsupported binary is an error.
// Only Node built-in modules are used.
'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const INSTALL_SH =
  'or install with install.sh from the GitHub release ' +
  '(https://github.com/chonamdoo/agentFlow/releases)';

function refuse(message) {
  process.stderr.write(`agent-flow-kit: ${message}\n`);
  process.exit(2);
}

function readManifest(root) {
  let manifest;
  try {
    manifest = JSON.parse(fs.readFileSync(path.join(root, 'manifest.json'), 'utf8'));
  } catch (error) {
    refuse(`package manifest is unreadable (${error.message}); reinstall agent-flow-kit`);
  }
  if (
    manifest === null ||
    typeof manifest !== 'object' ||
    manifest.schema !== 1 ||
    typeof manifest.version !== 'string' ||
    manifest.platforms === null ||
    typeof manifest.platforms !== 'object'
  ) {
    refuse('package manifest is not a schema 1 agent-flow-kit manifest; reinstall agent-flow-kit');
  }
  return manifest;
}

// The platform package is a dependency of this package: npm puts it either
// next to this package (hoisted) or in this package's own node_modules.
// Nothing else (NODE_PATH, global folders, PATH) is searched.
function platformDirectory(root, name) {
  const candidates = [path.join(root, 'node_modules', name)];
  if (path.basename(path.dirname(root)) === 'node_modules') {
    candidates.push(path.join(path.dirname(root), name));
  }
  for (const candidate of candidates) {
    if (fs.existsSync(path.join(candidate, 'package.json'))) {
      return candidate;
    }
  }
  return null;
}

function sha256(file) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
}

function main() {
  const root = fs.realpathSync(path.join(__dirname, '..'));
  const manifest = readManifest(root);
  const key = `${process.platform}-${process.arch}`;
  const entry = Object.prototype.hasOwnProperty.call(manifest.platforms, key)
    ? manifest.platforms[key]
    : undefined;
  if (entry === undefined) {
    const shipped = Object.keys(manifest.platforms).sort().join(', ') || 'none';
    refuse(
      `unsupported platform: ${process.platform}/${process.arch} ` +
        `(agent-flow-kit ${manifest.version} ships ${shipped}); ` +
        'no other agent-flow-kit or af on PATH is used instead'
    );
  }
  const name = entry.package;
  const dir = platformDirectory(root, name);
  if (dir === null) {
    refuse(
      `platform package ${name}@${manifest.version} is not installed ` +
        '(npm leaves it out with --omit=optional, --no-optional or a lockfile from another platform); ' +
        `reinstall agent-flow-kit without omitting optional dependencies, ${INSTALL_SH}`
    );
  }
  let platform;
  try {
    platform = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8'));
  } catch (error) {
    refuse(`platform package ${name} is unreadable (${error.message}); reinstall agent-flow-kit`);
  }
  if (platform.name !== name || platform.version !== manifest.version) {
    refuse(
      `platform package mismatch: found ${platform.name}@${platform.version} at ${dir}, ` +
        `agent-flow-kit ${manifest.version} needs ${name}@${manifest.version}; reinstall agent-flow-kit`
    );
  }
  const binary = path.join(dir, entry.path);
  let stat;
  try {
    stat = fs.lstatSync(binary);
  } catch (error) {
    refuse(`af binary is missing from ${name} (${error.message}); reinstall agent-flow-kit`);
  }
  if (!stat.isFile()) {
    refuse(`af binary in ${name} is not a regular file: ${binary}; reinstall agent-flow-kit`);
  }
  const actual = sha256(binary);
  if (actual !== entry.sha256) {
    refuse(
      `sha256 mismatch for ${binary}: expected ${entry.sha256}, got ${actual}; ` +
        `refusing to run it (reinstall agent-flow-kit, ${INSTALL_SH})`
    );
  }

  const child = spawn(binary, process.argv.slice(2), { stdio: 'inherit' });
  const forwarded = ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT'];
  const forward = (signal) => {
    child.kill(signal);
  };
  for (const signal of forwarded) {
    process.on(signal, forward);
  }
  child.on('error', (error) => {
    refuse(`cannot run ${binary}: ${error.message}`);
  });
  child.on('exit', (code, signal) => {
    for (const each of forwarded) {
      process.removeListener(each, forward);
    }
    if (signal !== null) {
      // Die of the same signal; if it does not end this process, exit with
      // the shell's 128 + n.
      process.exitCode = 128 + (os.constants.signals[signal] || 0);
      process.kill(process.pid, signal);
      return;
    }
    process.exit(code === null ? 1 : code);
  });
}

main();
