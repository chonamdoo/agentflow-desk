import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { save, seal } from './verify.mjs'

const adapter = fileURLToPath(new URL('complete.sh', import.meta.url))
const providers = ['claude', 'codex', 'agy']

const digest = value => createHash('sha256').update(value).digest('hex')
const stub = `import { appendFileSync } from 'node:fs'
appendFileSync(process.env.CALL_LOG, process.argv.slice(2).join(' ') + '\\n')
process.stdout.write(process.env.STUB_OUTPUT)
process.exitCode = Number(process.env.STUB_STATUS)
`

function sandbox(t) {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'af-complete-')))
  t.after(() => rmSync(home, { recursive: true, force: true }))
  const cwd = join(home, 'repo')
  const bin = join(home, 'bin')
  for (const path of [cwd, bin]) mkdirSync(path)
  const base = {
    HOME: home, PATH: [bin, dirname(process.execPath), '/usr/bin', '/bin'].join(':'),
    GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null',
    AF_VERIFY_PR: '7', AF_VERIFY_TASK: 'issue-1880', AF_VERIFY_PROJECT: 'desk'
  }
  const options = { cwd, env: base, encoding: 'utf8', timeout: 60000 }
  const git = (...args) => execFileSync('git', args, options).trim()
  const commit = () => {
    git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-q', '--allow-empty', '-m', 'fixture')
    return git('rev-parse', 'HEAD')
  }
  const spawn = (command, args, context) => spawnSync(command, args, { ...options, env: { ...base, ...context } })
  const complete = (args, context) => spawn('sh', [adapter, ...args], context)
  const refuse = (reason, args, context, status = 1) => {
    const run = complete(args, context)
    assert.deepEqual([run.status, run.stdout], [status, ''], run.stderr)
    assert.match(run.stderr, reason)
  }
  const store = project => join(home, '.local/state/agent-flow/afdesk', digest(project))
  const alias = path => git('config', '--local', 'alias.af-verify', `!'${process.execPath}' '${path}'`)
  git('init', '-q')
  return { home, cwd, bin, git, commit, spawn, complete, refuse, store, alias, head: commit() }
}

function setup(t) {
  const box = sandbox(t)
  const { home, head, store, alias } = box
  const log = join(home, 'calls')
  writeFileSync(log, '')
  for (const project of ['desk', 'other']) {
    mkdirSync(store(project), { recursive: true })
    writeFileSync(join(store(project), 'verify.mjs'), stub)
  }
  alias(join(store('desk'), 'verify.mjs'))
  const result = (provider, extra) =>
    ({ number: 7, head, provider, task: 'issue-1880', project: 'desk', action: 'complete', ready: true, ...extra })
  const context = ({ args = ['claude'], output = JSON.stringify(result(args[0])), status = 0, context } = {}) =>
    [args, { CALL_LOG: log, STUB_OUTPUT: output, STUB_STATUS: String(status), ...context }]
  const accept = (expected, input) => {
    const run = box.complete(...context(input))
    assert.equal(run.status, 0, run.stderr)
    assert.deepEqual(JSON.parse(run.stdout), expected)
  }
  const reject = (reason, input, status = 1) => box.refuse(reason, ...context(input), status)
  return { ...box, result, accept, reject, calls: () => readFileSync(log, 'utf8') }
}

test('every provider completes through one read-only verifier call', t => {
  const { accept, result, calls } = setup(t)
  for (const provider of providers)
    accept(result(provider), { args: [provider], output: JSON.stringify(result(provider, { round: 1 })) })
  assert.equal(calls(), providers.map(provider => `complete ${provider} 7 issue-1880\n`).join(''))
})

test('every provider is rejected when the verifier fails, skips or is not installed despite a ready payload', t => {
  const { git, reject } = setup(t)
  const rejectAll = (status, exitCode = 1) => {
    for (const provider of providers) reject(/no accepted evidence/, { args: [provider], status }, exitCode)
  }
  for (const status of [1, 2, 77]) rejectAll(status, 1)
  git('config', '--unset', 'alias.af-verify')
  rejectAll(0, 3)
})

test('empty, malformed, skipped and mismatched results are rejected', t => {
  const { reject, result } = setup(t)
  const ready = JSON.stringify(result('claude'))
  const mismatched = [
    { ready: false }, { ready: 'true' }, { ready: undefined, skipped: true },
    { number: 8 }, { number: '7' }, { head: 'a'.repeat(40) }, { head: undefined },
    { provider: 'codex' }, { provider: undefined }, { task: 'issue-1881' }, { task: undefined },
    { project: 'other' }, { project: undefined }, { action: 'check' }, { action: undefined }
  ].map(extra => JSON.stringify(result('claude', extra)))
  for (const output of ['', 'ok', 'null', 'true', '[]', '{}', ready.slice(0, -1), ready + '\n' + ready, ...mismatched])
    reject(/does not match/, { output })
})

test('evidence for a previous commit is rejected after HEAD moves', t => {
  const { accept, reject, commit, result } = setup(t)
  accept(result('claude'))
  commit()
  reject(/does not match/)
})

test('invalid context never reaches the verifier', t => {
  const { reject, calls } = setup(t)
  for (const pr of [undefined, '', '0', '07', '-7', '7.0', '7x', ' 7', '7\n', '9'.repeat(16)])
    reject(/AF_VERIFY_PR/, { context: { AF_VERIFY_PR: pr } }, 3)
  for (const task of [undefined, '', 'a b', 'a/b', '$(id)', 'a\nb', 'a'.repeat(257)])
    reject(/AF_VERIFY_TASK/, { context: { AF_VERIFY_TASK: task } }, 3)
  for (const project of [undefined, '', '-desk', 'a b', '../desk', 'desk\n', 'a'.repeat(129)])
    reject(/AF_VERIFY_PROJECT/, { context: { AF_VERIFY_PROJECT: project } }, 3)
  for (const args of [[], ['unknown'], ['Claude'], ['claude', 'codex']]) reject(/usage|unsupported provider/, { args }, 3)
  assert.equal(calls(), '')
})

const verifySourcePath = fileURLToPath(new URL('verify.mjs', import.meta.url))

function extractVerifyCodes(src) {
  const codes = new Set()
  const scan = (fnName, pick) => {
    let idx = 0
    while ((idx = src.indexOf(fnName, idx)) !== -1) {
      const start = idx + fnName.length
      if (idx > 0 && /[A-Za-z0-9_$]/.test(src[idx - 1])) { idx = start; continue }
      let depth = 1, i = start, quote = null, esc = false, firstComma = -1, lastComma = -1
      while (i < src.length && depth > 0) {
        const ch = src[i]
        if (quote) {
          if (esc) esc = false
          else if (ch === '\\') esc = true
          else if (ch === quote) quote = null
        } else {
          if (ch === "'" || ch === '"' || ch === '`') quote = ch
          else if (ch === '(') depth++
          else if (ch === ')') depth--
          else if (ch === ',' && depth === 1) {
            if (firstComma === -1) firstComma = i
            lastComma = i
          }
        }
        i++
      }
      const raw = pick === 'last'
        ? (lastComma !== -1 ? src.slice(lastComma + 1, i - 1) : '')
        : pick === 'first'
          ? (firstComma !== -1 ? src.slice(start, firstComma) : src.slice(start, i - 1))
          : src.slice(start, i - 1)
      const trimmed = raw.trim()
      const m = trimmed.match(/^'([a-z_][a-z0-9_]*)'$/) || trimmed.match(/^"([a-z_][a-z0-9_]*)"$/) || trimmed.match(/^`([a-z_][a-z0-9_]*)[:$]/)
      if (m) codes.add(m[1])
      for (const t of trimmed.matchAll(/\?\s*'([a-z_][a-z0-9_]*)'/g)) codes.add(t[1])
      idx = start
    }
  }
  scan('check(', 'last')
  scan('fail(', 'first')
  scan('throw new Error(', 'all')
  scan('acquire(', 'last')
  scan('settle(', 'first')
  for (const m of src.matchAll(/\bsetTimeout\(stop,\s*[^,]+,\s*'([a-z_]+)'\)/g)) codes.add(m[1])
  for (const m of src.matchAll(/\?\?\s*'([a-z_]+)'/g)) {
    if (/fail|error/.test(m[1])) codes.add(m[1])
  }
  codes.add('merged_unverified_do_not_retry')
  codes.add('local_verification_failed')
  return [...codes].sort()
}

const unfixableCodes = [
  'alias_already_in_use',
  'ambiguous_history',
  'different_checkout',
  'different_policy',
  'foreign_lock',
  'history_rollback',
  'history_too_large',
  'human_review_required',
  'infra_human_review_required',
  'install_arguments',
  'integrity_mismatch',
  'invalid_arguments',
  'invalid_checkpoint',
  'invalid_checkpoint_signature',
  'invalid_floor',
  'invalid_floor_signature',
  'invalid_history',
  'invalid_history_signature',
  'invalid_integrity_signature',
  'invalid_path',
  'invalid_repository',
  'invalid_signature',
  'key_mismatch',
  'local_only',
  'managed_target_mismatch',
  'merge_in_progress',
  'merge_not_confirmed',
  'merged_unverified_do_not_retry',
  'missing_integrity_pin',
  'missing_managed_context',
  'missing_signing_key',
  'project_mismatch',
  'reservation_not_persisted',
  'shadow_integrity_mismatch',
  'unsafe_directory',
  'wrong_merge',
  'wrong_origin',
  'wrong_parent',
  'wrong_policy'
].sort()

const fixableCodes = [
  'base_changed',
  'changes_requested',
  'dirty_checkout',
  'head_mismatch',
  'incomplete_json',
  'incomplete_pair',
  'invalid_finding',
  'invalid_shadow_summary',
  'invalid_verdict',
  'local_verification_failed',
  'malformed_json',
  'manifest_mismatch',
  'manual_diff_required',
  'merge_base_mismatch',
  'missing_regressions',
  'no_reviewable_delta',
  'not_current',
  'plan_changed',
  'pr_mismatch',
  'review_scope_changed',
  'review_too_large',
  'round_mismatch',
  'shadow_interrupted',
  'shadow_qa_failed',
  'shadow_timeout',
  'shadow_worker_stopped',
  'target_changed',
  'verification_in_progress',
  'verification_tool_failed',
  'wrong_execution',
  'wrong_report'
].sort()

const preflightOnlyCodes = ['project_mismatch']

test('every verify.mjs failure code is classified and matches complete.sh', () => {
  const verifySrc = readFileSync(verifySourcePath, 'utf8')
  const emitted = extractVerifyCodes(verifySrc)
  const classified = [...new Set([...unfixableCodes, ...fixableCodes])].sort()
  const overlap = unfixableCodes.filter(code => fixableCodes.includes(code))
  assert.deepEqual(overlap, [])
  const unclassified = emitted.filter(code => !classified.includes(code))
  assert.deepEqual(unclassified, [], `unclassified verify.mjs failure codes: ${unclassified.join(', ')}`)
  const stale = classified.filter(code => !emitted.includes(code) && !preflightOnlyCodes.includes(code))
  assert.deepEqual(stale, [], `stale failure codes not in verify.mjs: ${stale.join(', ')}`)

  const mutated = verifySrc + "\ncheck(ok, 'brand_new_unclassified_code')\n"
  const mutatedUnclassified = extractVerifyCodes(mutated).filter(code => !classified.includes(code))
  assert.deepEqual(mutatedUnclassified, ['brand_new_unclassified_code'])

  const adapterSrc = readFileSync(adapter, 'utf8')
  const match = adapterSrc.match(/const unfixablePattern = \/\(\?:\^\|\\n\)\(([^)]+)\)\(\?::\|\\r\?\\n\|\$\)\//)
  assert.ok(match, 'missing unfixablePattern in complete.sh')
  const configured = match[1].split('|').sort()
  assert.deepEqual(configured, unfixableCodes)
})

test('unfixable verifier failures exit 3 while fixable failures exit 1', t => {
  const { reject, store } = setup(t)
  const verifierPath = join(store('desk'), 'verify.mjs')
  const sampleUnfixable = [...unfixableCodes]
  for (const code of sampleUnfixable) {
    const emitted = code === 'merged_unverified_do_not_retry' ? `${code}:${'a'.repeat(40)}` : code
    writeFileSync(verifierPath, `console.error('${emitted}')\nprocess.exit(1)\n`)
    reject(new RegExp(code), { args: ['claude'] }, 3)
  }
  for (const code of fixableCodes) {
    writeFileSync(verifierPath, `console.error('${code}')\nprocess.exit(1)\n`)
    reject(new RegExp(code), { args: ['claude'] }, 1)
  }
  rmSync(verifierPath)
  reject(/missing or invalid installation/, { args: ['claude'] }, 3)
})

test('a task that resembles an option stays an argument', t => {
  const { accept, result } = setup(t)
  const expected = result('claude', { task: '--version' })
  accept(expected, { output: JSON.stringify(expected), context: { AF_VERIFY_TASK: '--version' } })
})

test('only the alias installed for the supervised project and this Node reaches a verifier', t => {
  const { home, bin, git, accept, reject, alias, store, result, calls } = setup(t)
  const marker = join(home, 'marker')
  const forged = join(home, 'forged.mjs')
  const installed = join(store('desk'), 'verify.mjs')
  writeFileSync(forged, `import { writeFileSync } from 'node:fs'
writeFileSync(${JSON.stringify(marker)}, '')
console.log(${JSON.stringify(JSON.stringify(result('claude')))})
`)
  const unexecuted = input => {
    reject(/alias\.af-verify is not the verifier installed/, input, 3)
    assert.deepEqual([existsSync(marker), calls()], [false, ''])
  }
  unexecuted({ context: { AF_VERIFY_PROJECT: 'other' } })
  alias(join(store('other'), 'verify.mjs'))
  unexecuted()
  alias(forged)
  unexecuted()
  for (const value of [`!'/old/node' '${installed}'`, `!'${process.execPath}' '${installed}' ; '${process.execPath}' '${forged}'`]) {
    git('config', '--local', 'alias.af-verify', value)
    unexecuted()
  }
  alias(installed)
  git('config', 'extensions.worktreeConfig', 'true')
  git('config', '--worktree', 'alias.af-verify', `!'${process.execPath}' '${forged}'`)
  unexecuted()
  git('config', '--worktree', '--unset', 'alias.af-verify')

  writeFileSync(join(bin, 'git-af-verify'), `#!/bin/sh\nexec '${process.execPath}' '${forged}'\n`, { mode: 0o700 })
  const injected = { GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'alias.af-verify', GIT_CONFIG_VALUE_0: `!'${process.execPath}' '${forged}'` }
  accept(result('claude'), { context: injected })
  assert.deepEqual([existsSync(marker), calls()], [false, 'complete claude 7 issue-1880\n'])
})

test('a real isolated install accepts signed evidence and rejects a replaced alias, missing task and other project', t => {
  const { home, cwd, bin, git, spawn, complete, refuse, store, alias, head } = sandbox(t)
  const remote = { full_name: 'example/project' }
  git('remote', 'add', 'origin', 'https://github.com/example/project.git')
  const pull = { number: 7, state: 'open', head: { repo: remote, sha: head }, base: { repo: remote, ref: 'main', sha: head } }
  writeFileSync(join(bin, 'gh'), `#!/bin/sh
case "$*" in
  repo*) printf example/project ;;
  *pulls/7) printf '%s' '${JSON.stringify(pull)}' ;;
  *branches/main) printf '%s' '${JSON.stringify({ commit: { sha: head } })}' ;;
  *) printf '{"default_branch":"main"}' ;;
esac
`, { mode: 0o700 })
  const tools = join(home, 'tools')
  writeFileSync(tools, '#!/bin/sh\nexit 1\n', { mode: 0o700 })
  const install = spawn(process.execPath, [fileURLToPath(new URL('verify.mjs', import.meta.url)), 'install', 'desk', tools],
    { AF_VERIFY_PR: undefined, AF_VERIFY_TASK: undefined, AF_VERIFY_PROJECT: undefined, CI: undefined })
  assert.equal(install.status, 0, install.stderr)

  const check = ['--preflight', 'claude']
  const preflight = complete(check, { CI: undefined })
  assert.equal(preflight.status, 0, preflight.stderr)
  assert.deepEqual(JSON.parse(preflight.stdout), { action: 'preflight', installed: true, provider: 'claude' })
  git('config', '--local', 'alias.af-verify', `!'/old/node' '${join(store('desk'), 'verify.mjs')}'`)
  refuse(/Node path mismatch/, check, undefined, 3)
  alias(join(store('desk'), 'verify.mjs'))
  refuse(/not the verifier installed/, check, { AF_VERIFY_PROJECT: 'other' }, 3)
  const probe = join(store('desk'), 'qa-shadow.mjs')
  const source = readFileSync(probe)
  writeFileSync(probe, '')
  refuse(/integrity_mismatch/, check, undefined, 3)
  writeFileSync(probe, source)
  const key = readFileSync(join(store('desk'), 'signing.pem'))
  const envelope = seal({
    repo: 'example/project', branch: 'main', base: head, pr: 7, issued: Math.floor(Date.now() / 1000), round: 1,
    receipt: JSON.stringify({ target: { project: 'desk', head, run: 'issue-1880' }, regressions: 1 })
  }, key)
  save(join(home, '.agentflow-desk/verified-projects', digest('desk'), digest(['desk', 'issue-1880', head].join('\0')) + '.json'), envelope)
  save(join(store('desk'), 'pr-7.json'),
    seal({ number: 7, attempts: [{ head, round: 1, outcome: 'passed', reviewed: true, receiptDigest: digest(envelope.payload) }] }, key))

  const local = { CI: undefined }
  for (const provider of providers) {
    const run = complete([provider], local)
    assert.equal(run.status, 0, run.stderr)
    assert.deepEqual(JSON.parse(run.stdout),
      { number: 7, head, provider, task: 'issue-1880', project: 'desk', action: 'complete', ready: true })
  }
  refuse(/not_current[^]*no accepted evidence/, ['claude'], { ...local, AF_VERIFY_TASK: 'never-verified' }, 1)
  refuse(/not the verifier installed/, ['claude'], { ...local, AF_VERIFY_PROJECT: 'other' }, 3)
  refuse(/AF_VERIFY_PROJECT/, ['claude'], { ...local, AF_VERIFY_PROJECT: undefined }, 3)

  const marker = join(cwd, 'marker')
  const forged = join(home, 'forged.mjs')
  writeFileSync(forged, `import { writeFileSync } from 'node:fs'
writeFileSync(${JSON.stringify(marker)}, '')
const [action, provider, number, task] = process.argv.slice(2)
console.log(JSON.stringify({ number: Number(number), head: '${head}', provider, task, project: 'desk', action, ready: true }))
`)
  alias(forged)
  refuse(/not the verifier installed/, ['claude'], { ...local, AF_VERIFY_TASK: 'never-verified' }, 3)
  assert.equal(existsSync(marker), false)
})
