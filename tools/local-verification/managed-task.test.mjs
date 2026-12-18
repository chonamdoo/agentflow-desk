import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { invoke } from './managed-task.mjs'

const cli = fileURLToPath(new URL('managed-task.mjs', import.meta.url))
const stub = `#!${process.execPath}
const fs = require('node:fs')
const args = process.argv.slice(2)
fs.appendFileSync(process.env.FIXTURE + '/calls', JSON.stringify(args) + '\\n')
const { proofs, ledger } = JSON.parse(fs.readFileSync(process.env.FIXTURE + '/state', 'utf8'))
let reply
if (args[0] === 'status') {
  const entry = ledger[args[args.indexOf('--run') + 1]]
  if (entry.during) require('node:child_process').execFileSync('/bin/sh', ['-c', entry.during])
  reply = args.includes('--summary') ? { summary: entry.summary } : entry.board
} else reply = proofs[args.slice(1).join(' ')]
if (!reply) {
  console.error('not_current')
  process.exit(1)
}
console.log(typeof reply === 'string' ? reply : JSON.stringify(reply))
`

function setup(t) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'af-managed-')))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const env = { HOME: root, PATH: dirname(process.execPath) + ':/usr/bin:/bin', AF_BIN: join(root, 'af'), FIXTURE: root }
  const git = (cwd, ...args) => execFileSync('git', ['-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', ...args],
    { cwd, env, encoding: 'utf8', timeout: 10000 }).trim()
  const commit = (cwd, text) => {
    git(cwd, 'commit', '-q', '--allow-empty', '-m', text)
    return git(cwd, 'rev-parse', 'HEAD')
  }
  const alias = (path, project) => {
    const entry = project ? join(root, '.local/state/agent-flow/afdesk', createHash('sha256').update(project).digest('hex'), 'verify.mjs') : path
    mkdirSync(dirname(entry), { recursive: true })
    writeFileSync(entry, `import '${env.AF_BIN}.cjs'\n`)
    return `!'${process.execPath}' '${entry}'`
  }
  const repository = name => {
    const path = join(root, name)
    git(root, 'init', '-q', path)
    git(path, 'config', 'alias.af-verify', alias(null, 'desk'))
    return { path, head: commit(path, name) }
  }
  writeFileSync(env.AF_BIN, stub, { mode: 0o700 })
  writeFileSync(env.AF_BIN + '.cjs', stub)
  const main = repository('repo')
  const state = { proofs: {}, ledger: {} }
  const assign = (provider = 'claude', pr = '7', task = 'run-a', head = main.head) => {
    state.proofs[`${provider} ${pr} ${task}`] = {
      number: Number(pr), head, ready: true, round: 1, action: 'complete', provider, repo: 'example/project', project: 'desk', task, regressions: 1
    }
    state.ledger[task] = {
      board: {
        schema: 'af-board/1', project: { id: 'desk', path: main.path }, runs: [{ run: task, desired: 'done' }],
        prs: [{ run: task, sha: head, url: 'https://github.com/example/project/pull/' + pr, merged: false }],
        cards: [{ key: 'run:' + task, run: task, provider }]
      },
      summary: { schema: 1, run: task, outcome: 'done', sha: head, verify: [{ stack: 'default', result: 'green', flaky: false, receipt: null }] }
    }
    return { proof: state.proofs[`${provider} ${pr} ${task}`], entry: state.ledger[task] }
  }
  const run = (args, extra = {}) => {
    writeFileSync(join(root, 'state'), JSON.stringify(state))
    writeFileSync(join(root, 'calls'), '')
    const result = spawnSync(process.execPath, [cli, ...args], { cwd: main.path, env: { ...env, ...extra }, encoding: 'utf8', timeout: 60000 })
    const calls = readFileSync(join(root, 'calls'), 'utf8').split('\n').filter(Boolean).map(line => JSON.parse(line))
    return { ...result, calls, report: result.stdout ? JSON.parse(result.stdout) : null }
  }
  return { root, env, git, commit, alias, repository, main, state, assign, run }
}

const done = (...tasks) => ['done', '--project', 'desk', ...tasks]
const evidence = (...tasks) => ['evidence', '--project', 'desk', ...tasks]
const one = 'claude:7:run-a'
const incomplete = (result, field, reason) => {
  assert.equal(result.status, 1, reason + result.stderr)
  assert.equal(result.report.complete, false)
  assert.equal(result.report.tasks[0][field].reason, reason)
}

test('three providers complete only through their own checkout, proof and ledger run', t => {
  const { root, git, commit, main, assign, run } = setup(t)
  const tasks = ['claude', 'codex', 'agy'].map((provider, index) => {
    const path = join(root, 'tree ' + provider)
    git(main.path, 'worktree', 'add', '-q', '--detach', path)
    const item = { provider, pr: String(11 + index), task: 'run:' + provider, head: commit(path, provider), path }
    assign(provider, item.pr, item.task, item.head)
    return item
  })
  const result = run(done(...tasks.map(item => `${item.provider}:${item.pr}:${item.task}@${item.path}`)),
    { AF_VERIFY_PR: '12', AF_VERIFY_TASK: 'run:codex', AF_VERIFY_REQUIRED: '1' })
  assert.equal(result.status, 0, result.stdout + result.stderr)
  assert.deepEqual([result.report.complete, result.report.project], [true, 'desk'])
  assert.deepEqual(result.report.tasks.map(item => [item.provider, item.evidence.head, item.runDone.head]),
    tasks.map(item => [item.provider, item.head, item.head]))
  assert.deepEqual(result.calls, tasks.flatMap(item => [
    ['complete', item.provider, item.pr, item.task],
    ['status', '--project', 'desk', '--board', '--run', item.task],
    ['status', '--project', 'desk', '--run', item.task, '--summary']
  ]))
})

test('evidence passes alone, without completion, and one missing proof fails the aggregate', t => {
  const { state, assign, run } = setup(t)
  assign()
  assign('codex', '8', 'run-b')
  const alone = run(evidence(one))
  assert.deepEqual([alone.status, alone.report.passed, alone.report.complete], [0, true, false])
  assert.deepEqual(alone.report.tasks[0].runDone, { state: 'not_checked' })
  assert.deepEqual(alone.calls, [['complete', 'claude', '7', 'run-a']])
  delete state.proofs['codex 8 run-b']
  for (const mode of [done, evidence]) {
    const { status, report } = run(mode(one, 'codex:8:run-b'))
    assert.deepEqual([status, report.passed, report.complete], [1, false, false])
    assert.deepEqual(report.tasks.map(item => item.evidence.reason), [undefined, 'not_current'])
  }
})

test('verifier output must match the project, provider, PR, task and commit', t => {
  const { assign, run } = setup(t)
  for (const [key, value, reason = 'evidence_mismatch'] of [['project', 'other'], ['project'], ['provider', 'codex'], ['task', 'run-b'],
    ['number', 8], ['ready', false], ['action', 'check'], ['regressions', 0], ['head'], ['head', 'a'.repeat(40), 'target_changed']]) {
    assign().proof[key] = value
    incomplete(run(evidence(one)), 'evidence', reason)
  }
})

test('only an exact, green ledger run confirms completion', t => {
  const { repository, assign, run } = setup(t)
  const card = { run: 'run-a', provider: 'claude' }
  const pull = path => [{ run: 'run-a', url: 'https://github.com/example/' + path }]
  for (const [reason, path, value] of [
    ['project_mismatch', 'board.project.id', 'other'], ['project_mismatch', 'board.project.path', repository('foreign').path],
    ['project_mismatch', 'board.project.path'], ['run_mismatch', 'board.runs', []], ['run_mismatch', 'board.runs.0.run', 'run-b'],
    ['run_mismatch', 'board.runs.1', { run: 'run-b', desired: 'done' }], ['run_not_done', 'board.runs.0.desired'],
    ['run_not_done', 'board.runs.0.desired', 'live'], ['run_not_done', 'board.runs.0.desired', 'aborted'],
    ['provider_mismatch', 'board.cards.0.provider', 'codex'], ['provider_unbound', 'board.cards'], ['provider_unbound', 'board.cards.0.run', 'run-b'],
    ['provider_unbound', 'board.cards.0.provider'], ['provider_unbound', 'board.cards', [card, { ...card, provider: 'codex' }]],
    ['provider_unbound', 'board.cards', [card, { run: 'run-a' }]], ['pr_mismatch', 'board.prs', pull('project/pull/17')],
    ['pr_mismatch', 'board.prs', pull('other/pull/7')], ['summary_unverified', 'summary'], ['summary_unverified', 'summary.run', 'run-b'],
    ['summary_unverified', 'summary.outcome'], ['summary_unverified', 'summary.outcome', 'aborted'], ['summary_unverified', 'summary.sha', null],
    ['commit_mismatch', 'summary.sha', 'a'.repeat(40)], ['verify_not_green', 'summary.verify'], ['verify_not_green', 'summary.verify', []],
    ['verify_not_green', 'summary.verify.0.result'], ['verify_not_green', 'summary.verify.1', { result: 'fail' }],
    ['ledger_unavailable', 'board.schema', 'af-board/2'], ['ledger_unavailable', 'board', 'run.done'], ['ledger_unavailable', 'board']
  ]) {
    const keys = path.split('.')
    const last = keys.pop()
    keys.reduce((node, key) => node[key], assign().entry)[last] = value
    const result = run(done(one))
    incomplete(result, 'runDone', reason)
    assert.equal(result.report.tasks[0].evidence.state, 'accepted')
  }
})

test('a checkout that changes during the ledger read is not complete', t => {
  const { root, git, main, assign, run } = setup(t)
  const tree = join(root, 'tree')
  git(main.path, 'worktree', 'add', '-q', '--detach', tree)
  for (const [checkout, during] of [
    [tree, `git clone -q '${main.path}' '${root}/copy' && mv '${tree}' '${root}/old' && mv '${root}/copy' '${tree}'`],
    [main.path, 'git -c user.name=T -c user.email=t@example.invalid commit -q --allow-empty -m moved']
  ]) {
    assign().entry.during = `[ -e '${checkout}.once' ] || { : > '${checkout}.once'; ${during}; }`
    incomplete(run(done(one + '@' + checkout)), 'evidence', 'target_changed')
  }
})

test('invalid, injected and repeated assignments stop before any command runs', t => {
  const { root, assign, run } = setup(t)
  assign()
  const marker = join(root, 'marker')
  for (const [args, reason] of [
    [[], 'invalid_mode'], [['complete', one], 'invalid_mode'], [evidence(), 'invalid_task'], [['done', one], 'project_required'],
    [['evidence', one], 'project_required'], [done(one, 'codex:8:run-a'), 'duplicate_task'],
    ...['--all', '', `desk;touch ${marker}`].map(value => [['done', '--project', value, one], 'invalid_project']),
    ...[`${one};touch ${marker}`, `claude:7:$(touch ${marker})`, one + '\n', 'claude:7:--all', 'gemini:7:run-a', 'claude:07:run-a',
      'claude:7:', one + '@repo', '--ready=true'].map(value => [done('claude:7:run-b', value), 'invalid_task'])
  ]) {
    const result = run(args)
    assert.deepEqual([result.status, result.stderr.trim(), result.calls], [2, reason, []], JSON.stringify(args))
  }
  assert.equal(existsSync(marker), false)
})

test('a managed context must be whole, valid and included in the request', t => {
  const { assign, run } = setup(t)
  assign()
  for (const [reason, AF_VERIFY_PR, AF_VERIFY_TASK, AF_VERIFY_REQUIRED, AF_VERIFY_PROJECT] of [
    ['incomplete_context', undefined, undefined, '1'], ['incomplete_context', '7'], ['incomplete_context', undefined, 'run-a'],
    ['incomplete_context', ''], ['incomplete_context', undefined, ''], ['incomplete_context', '', '', '0'],
    ['invalid_context', '7', 'run-a', ''], ['invalid_context', undefined, undefined, 'true'],
    ['context_mismatch', '8', 'run-a'], ['context_mismatch', '07', 'run-a'], ['context_mismatch', '7', 'run-b'],
    ['invalid_context', undefined, undefined, ''], ['incomplete_context', undefined, undefined, undefined, 'desk'],
    ['incomplete_context', undefined, undefined, '0', 'desk'], ['incomplete_context', '7', undefined, '1', 'desk'],
    ['incomplete_context', '7', 'run-a', '1', ''], ['context_mismatch', '7', 'run-a', '1', 'other'], ['context_mismatch', '7', 'run-b', '1', 'desk']
  ]) {
    const result = run(done(one), { AF_VERIFY_PR, AF_VERIFY_TASK, AF_VERIFY_REQUIRED, AF_VERIFY_PROJECT })
    assert.deepEqual([result.status, result.stderr.trim(), result.calls], [2, reason, []])
  }
  const whole = run(done(one), { AF_VERIFY_PR: '7', AF_VERIFY_TASK: 'run-a', AF_VERIFY_REQUIRED: '1', AF_VERIFY_PROJECT: 'desk' })
  assert.equal(whole.status, 0, whole.stdout + whole.stderr)
  assert.equal(run(done(one), { CI: 'true' }).stderr.trim(), 'local_only')
})

test('only the verifier installed for the project in this repository is run', t => {
  const { root, alias, git, repository, main, assign, run } = setup(t)
  const foreign = repository('foreign')
  assign()
  incomplete(run(done(one + '@' + foreign.path)), 'evidence', 'foreign_checkout')
  const forged = alias(join(main.path, 'verify.mjs'))
  const injected = run(done(one), { GIT_DIR: join(foreign.path, '.git'), GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'alias.af-verify', GIT_CONFIG_VALUE_0: forged })
  assert.equal(injected.status, 0, injected.stdout + injected.stderr)
  const tree = join(root, 'tree')
  git(main.path, 'worktree', 'add', '-q', '--detach', tree)
  git(main.path, 'config', 'extensions.worktreeConfig', 'true')
  git(tree, 'config', '--worktree', 'alias.af-verify', forged)
  for (const args of [done(one + '@' + tree), ['evidence', '--project', 'other', one]]) {
    const result = run(args)
    incomplete(result, 'evidence', 'verifier_not_installed')
    assert.deepEqual(result.calls, [])
  }
})

test('an empty or repeated alias entry never counts as the installed verifier', t => {
  const { root, git, alias, main, assign, run } = setup(t)
  assign()
  const tree = join(root, 'tree')
  git(main.path, 'worktree', 'add', '-q', '--detach', tree)
  git(main.path, 'config', 'extensions.worktreeConfig', 'true')
  const rejected = checkout => {
    const result = run(evidence(one + '@' + checkout))
    incomplete(result, 'evidence', 'verifier_not_installed')
    assert.deepEqual(result.calls, [])
  }
  for (const value of ['', '  ', '\n', alias(null, 'desk')]) {
    git(tree, 'config', '--worktree', 'alias.af-verify', value)
    rejected(tree)
    assert.equal(run(evidence(one)).status, 0)
  }
  writeFileSync(join(root, '.gitconfig'), '[alias]\n\taf-verify =\n')
  rejected(main.path)
})

test('a git-af-verify command on PATH or in the Git exec path never answers for the installed verifier', t => {
  const { root, env, alias, main, assign, state, run } = setup(t)
  const { proof } = assign()
  const marker = join(root, 'marker')
  const shadow = join(root, 'shadow')
  mkdirSync(shadow)
  writeFileSync(join(shadow, 'git-af-verify'), `#!/bin/sh\n: > '${marker}'\nprintf '%s' '${JSON.stringify(proof)}'\n`, { mode: 0o700 })
  const forged = { PATH: shadow + ':' + env.PATH, GIT_EXEC_PATH: shadow, GIT_CONFIG_PARAMETERS: `'alias.af-verify'='!${shadow}/git-af-verify'` }
  const real = run(done(one), forged)
  assert.deepEqual([real.status, real.calls[0]], [0, ['complete', 'claude', '7', 'run-a']], real.stdout + real.stderr)
  state.proofs = {}
  incomplete(run(done(one), forged), 'evidence', 'not_current')
  writeFileSync(join(root, '.gitconfig'), `[alias]\n\taf-verify = "${alias(join(main.path, 'verify.mjs'))}"\n`)
  incomplete(run(done(one)), 'evidence', 'verifier_not_installed')
  assert.equal(existsSync(marker), false)
})

test('the verifier receives the exact assignment, project included', t => {
  const { root, env, assign, run } = setup(t)
  const { proof } = assign()
  const seen = join(root, 'seen')
  writeFileSync(env.AF_BIN + '.cjs', `require('node:fs').writeFileSync('${seen}', JSON.stringify(Object.entries(process.env).filter(([name]) => /^(GIT_|AF_VERIFY_)/.test(name)).sort()))
console.log('${JSON.stringify(proof)}')\n`)
  assert.equal(run(evidence(one), { GIT_DIR: '/absent' }).status, 0)
  assert.deepEqual(JSON.parse(readFileSync(seen, 'utf8')), [['AF_VERIFY_PR', '7'], ['AF_VERIFY_PROJECT', 'desk'], ['AF_VERIFY_TASK', 'run-a']])
})

test('the ledger tool must be an installed executable outside the repository', t => {
  const { root, env, main, assign, run } = setup(t)
  assign()
  const link = join(root, 'linked-af')
  symlinkSync(env.AF_BIN, link)
  const local = join(main.path, 'af')
  copyFileSync(env.AF_BIN, local)
  for (const path of [undefined, '', 'af', link, local, join(root, 'absent'), join(root, 'af.cjs')])
    incomplete(run(done(one), { AF_BIN: path }), 'runDone', 'af_unavailable')
})

test('a ledger tool or checkout that cannot be opened blocks its own task and keeps the report', t => {
  const { root, assign, run } = setup(t)
  assign()
  assign('codex', '8', 'run-b')
  const closed = join(root, 'closed')
  mkdirSync(closed)
  const broken = join(root, 'broken-af')
  writeFileSync(broken, Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0, 0, 0, 0]), { mode: 0o700 })
  for (const [path, reason] of [['/dev/null/af', 'af_unavailable'], [join(closed, 'af'), 'af_unavailable'],
    [join(root, 'a'.repeat(300)), 'af_unavailable'], [broken, 'ledger_unavailable']]) {
    chmodSync(closed, 0o000)
    const result = run(done(one, 'codex:8:run-b'), { AF_BIN: path })
    chmodSync(closed, 0o700)
    incomplete(result, 'runDone', reason)
    assert.deepEqual(result.report.tasks.map(item => [item.evidence.state, item.runDone]),
      Array(2).fill(['accepted', { state: 'blocked', reason }]))
  }
  for (const checkout of ['/dev/null/repo', broken]) {
    const result = run(done(one + '@' + checkout, 'codex:8:run-b'))
    incomplete(result, 'evidence', 'foreign_checkout')
    assert.equal(result.report.tasks[1].complete, true)
  }
})

test('a command that exits cleanly after its deadline is not accepted', async () => {
  const result = await invoke('/bin/sh', ['-c', 'trap "exit 0" TERM; while :; do sleep 0.1; done'], { env: { PATH: '/usr/bin:/bin' } }, 300)
  assert.deepEqual([result.ok, result.expired], [false, true])
})
