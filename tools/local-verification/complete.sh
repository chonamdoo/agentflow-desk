#!/bin/sh
set -eu
LC_ALL=C
export LC_ALL
unset GIT_DIR GIT_WORK_TREE GIT_IMPLICIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_PREFIX GIT_NAMESPACE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_GRAFT_FILE GIT_SHALLOW_FILE \
  GIT_NO_REPLACE_OBJECTS GIT_REPLACE_REF_BASE GIT_CEILING_DIRECTORIES GIT_DISCOVERY_ACROSS_FILESYSTEM \
  GIT_CONFIG GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT GIT_CONFIG_GLOBAL GIT_CONFIG_SYSTEM GIT_CONFIG_NOSYSTEM GIT_EXEC_PATH

fail() {
  echo "local-verification: $1" >&2
  exit "${2:-3}"
}

MODE=complete
if [ "${1:-}" = "--preflight" ]; then
  MODE=preflight
  shift
fi
[ "$#" -eq 1 ] || fail "usage: complete.sh [--preflight] <claude|codex|agy|grok>"
PROVIDER=$1
PR=${AF_VERIFY_PR:-}
TASK=${AF_VERIFY_TASK:-}
PROJECT=${AF_VERIFY_PROJECT:-}

case "$PROVIDER" in
  claude|codex|agy|grok) ;;
  *) fail "unsupported provider: $PROVIDER" ;;
esac
case "$PR" in
  ''|0*|*[!0-9]*) fail "AF_VERIFY_PR must be a positive decimal" ;;
esac
[ "${#PR}" -le 15 ] || fail "AF_VERIFY_PR is out of range"
case "$TASK" in
  ''|*[!A-Za-z0-9_.:-]*) fail "AF_VERIFY_TASK must contain only letters, digits and _.:-" ;;
esac
[ "${#TASK}" -le 256 ] || fail "AF_VERIFY_TASK exceeds 256 characters"
case "$PROJECT" in
  ''|-*|*[!A-Za-z0-9_.-]*) fail "AF_VERIFY_PROJECT must contain only letters, digits and _.- and not start with -" ;;
esac
[ "${#PROJECT}" -le 128 ] || fail "AF_VERIFY_PROJECT exceeds 128 characters"

command -v node >/dev/null 2>&1 || fail "node is required to run the installed verifier"
HEAD_SHA=$(git rev-parse --verify HEAD 2>/dev/null) || fail "cannot resolve the checked-out commit"
case "$HEAD_SHA" in
  *[!0-9a-f]*) fail "invalid checked-out commit" ;;
esac
[ "${#HEAD_SHA}" -eq 40 ] || fail "invalid checked-out commit"

exec node - "$PROVIDER" "$PR" "$TASK" "$PROJECT" "$HEAD_SHA" "$MODE" <<'EOF'
const { spawnSync } = require('node:child_process')
const { createHash } = require('node:crypto')
const { homedir } = require('node:os')
const { join } = require('node:path')

const [provider, pr, task, project, head, mode] = process.argv.slice(2)
const target = `PR #${pr} task ${task} provider ${provider} project ${project} at ${head}`
const expected = { number: Number(pr), head, provider, task, project, action: 'complete', ready: true }
const { existsSync, lstatSync, readFileSync, realpathSync } = require('node:fs')
const { verify } = require('node:crypto')
const { dirname } = require('node:path')
const unfixablePattern = /(?:^|\n)(alias_already_in_use|ambiguous_history|different_checkout|different_policy|foreign_lock|history_rollback|history_too_large|human_review_required|infra_human_review_required|install_arguments|integrity_mismatch|invalid_arguments|invalid_checkpoint|invalid_checkpoint_signature|invalid_floor|invalid_floor_signature|invalid_history|invalid_history_signature|invalid_integrity_signature|invalid_path|invalid_repository|invalid_signature|key_mismatch|local_only|managed_target_mismatch|merge_in_progress|merge_not_confirmed|merged_unverified_do_not_retry|missing_integrity_pin|missing_managed_context|missing_signing_key|project_mismatch|reservation_not_persisted|shadow_integrity_mismatch|unsafe_directory|wrong_merge|wrong_origin|wrong_parent|wrong_policy)(?::|\r?\n|$)/
const run = (bin, args) => spawnSync(bin, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] })
const parse = text => { try { return JSON.parse(text) } catch { return null } }
const reject = (reason, code = 1) => {
  console.error(`local-verification: ${reason}`)
  process.exit(code)
}

const store = createHash('sha256').update(project).digest('hex')
const verifier = join(homedir(), '.local', 'state', 'agent-flow', 'afdesk', store, 'verify.mjs')
const alias = run('git', ['config', '--get-all', 'alias.af-verify'])
if (alias.stderr) process.stderr.write(alias.stderr)
if (alias.status !== 0 || alias.stdout !== `!'${process.execPath}' '${verifier}'\n`)
  reject(`no accepted evidence for ${target}: alias.af-verify is not the verifier installed for this project and Node. Check project and Node path mismatch (current: ${process.execPath}).`, 3)
if (!existsSync(verifier))
  reject(`missing or invalid installation for ${target}. Reinstall from a reviewed main checkout.`, 3)
if (mode === 'preflight') {
  const root = dirname(verifier)
  const trust = join(homedir(), '.agentflow-desk', 'verified-projects', store)
  const read = path => JSON.parse(readFileSync(path, 'utf8'))
  try {
    const config = read(join(root, 'config.json'))
    const policy = read(join(trust, 'policy.json'))
    const common = run('git', ['rev-parse', '--git-common-dir'])
    if (common.stderr) process.stderr.write(common.stderr)
    const origin = run('git', ['remote', 'get-url', 'origin'])
    if (origin.stderr) process.stderr.write(origin.stderr)
    if (config.project !== project || common.status !== 0 || realpathSync(common.stdout.trim()) !== config.common ||
        origin.status !== 0 || config.repo !== policy.repo || config.branch !== policy.branch ||
        !['https://github.com/', 'git@github.com:', 'ssh://git@github.com/'].some(prefix =>
          origin.stdout.trim().replace(/\.git$/, '') === prefix + policy.repo)) reject('project_mismatch', 3)
    const { payload, signature } = read(join(trust, 'integrity.json'))
    const key = { key: Buffer.from(policy.key, 'base64'), format: 'der', type: 'spki' }
    if (!verify('sha256', Buffer.from(payload), key, Buffer.from(signature, 'base64'))) reject('invalid_integrity_signature', 3)
    const pins = JSON.parse(payload)
    const matches = (files, name) => {
      const path = join(root, name)
      return lstatSync(path).isFile() && files?.[name] === createHash('sha256').update(readFileSync(path)).digest('hex')
    }
    if (pins.project !== project ||
        !['verify.mjs', 'metrics.mjs', 'isolation.mjs', 'af-desk-tools'].every(name => matches(pins.files, name)) ||
        !['qa-scope.mjs', 'qa-shadow.mjs'].every(name => matches(pins.shadow, name))) reject('integrity_mismatch', 3)
  } catch {
    reject('missing or invalid installation. Reinstall from a reviewed main checkout.', 3)
  }
  console.log(JSON.stringify({ action: mode, installed: true, provider }))
  process.exit(0)
}
const proof = run(process.execPath, [verifier, 'complete', provider, pr, task])
if (proof.stderr) process.stderr.write(proof.stderr)
if (proof.status !== 0) reject(`no accepted evidence for ${target}`, unfixablePattern.test(proof.stderr || '') ? 3 : 1)
const result = parse(proof.stdout)
if (Object.entries(expected).some(([key, value]) => result?.[key] !== value))
  reject(`verifier result does not match ${target}`)
console.log(JSON.stringify(expected))
EOF
