import { execFile } from 'node:child_process'
import { createHash } from 'node:crypto'
import { lstatSync, realpathSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, isAbsolute, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const commit = /^[0-9a-f]{40}$/
const projectId = /^[\w.][\w.-]{0,127}$/
const assignment = /^(claude|codex|agy|grok):([1-9][0-9]{0,14}):([A-Za-z0-9_.:][A-Za-z0-9_.:-]{0,255})(?:@(\/[^\0\r\n]*))?$/
const limits = { git: 10000, ledger: 10000, evidence: 300000, grace: 2000 }
const check = (ok, reason) => { if (!ok) throw new Error(reason) }
const blocked = reason => ({ state: 'blocked', reason })
const inode = path => { try { return lstatSync(path) } catch { return null } }
const rowsFor = (rows, task) => Array.isArray(rows) ? rows.filter(row => row?.run === task) : []
const parse = text => { try { return JSON.parse(text) } catch { return null } }

export function invoke(bin, args, options, limit) {
  return new Promise(resolve => {
    let expired = false
    const child = execFile(bin, args, { ...options, encoding: 'utf8', maxBuffer: 8 * 1024 * 1024 }, (error, stdout, stderr) => {
      clearTimeout(terminate)
      clearTimeout(kill)
      resolve({ ok: !error && !expired, expired, stdout, stderr })
    })
    const stop = signal => {
      expired = true
      child.stdout?.destroy()
      child.stderr?.destroy()
      child.kill(signal)
    }
    const terminate = setTimeout(stop, limit, 'SIGTERM')
    const kill = setTimeout(stop, limit + limits.grace, 'SIGKILL')
    child.stdin?.end()
  }).catch(() => ({ ok: false, expired: false, stdout: '', stderr: '' }))
}

export function parseRequest([mode, flag, project = '', ...rest], env, cwd) {
  check(mode === 'evidence' || mode === 'done', 'invalid_mode')
  check(flag === '--project', 'project_required')
  check(projectId.test(project), 'invalid_project')
  const matches = rest.map(value => value.match(assignment))
  check(matches.length > 0 && matches.every(Boolean), 'invalid_task')
  const tasks = matches.map(([, provider, pr, task, checkout]) => ({ provider, pr, task, checkout: checkout ?? cwd }))
  check(new Set(tasks.map(item => item.task)).size === tasks.length, 'duplicate_task')
  const { AF_VERIFY_PR: pr, AF_VERIFY_TASK: task, AF_VERIFY_PROJECT: owner, AF_VERIFY_REQUIRED: required } = env
  check([undefined, '0', '1'].includes(required), 'invalid_context')
  if ([pr, task, owner].some(value => value !== undefined) || required === '1') {
    check(pr && task && owner !== '', 'incomplete_context')
    check(owner === undefined || owner === project, 'context_mismatch')
    check(tasks.some(item => item.pr === pr && item.task === task), 'context_mismatch')
  }
  return { mode, project, tasks }
}

async function locate(cwd, env) {
  if (typeof cwd !== 'string' || !isAbsolute(cwd)) return null
  const out = await invoke('git', ['rev-parse', '--path-format=absolute', '--git-common-dir', 'HEAD'], { cwd, env }, limits.git)
  const [directory, head] = out.stdout.trim().split('\n')
  return out.ok && commit.test(head) ? { repository: realpathSync(directory), head } : null
}

async function readEvidence(item, { project, env, repository }) {
  const cwd = item.checkout
  if ((await locate(cwd, env))?.repository !== repository) return blocked('foreign_checkout')
  const store = join(homedir(), '.local', 'state', 'agent-flow', 'afdesk', createHash('sha256').update(project).digest('hex'))
  const entry = join(store, 'verify.mjs')
  const alias = await invoke('git', ['config', '--get-all', 'alias.af-verify'], { cwd, env }, limits.git)
  if (!alias.ok || alias.stdout !== `!'${process.execPath}' '${entry}'\n`) return blocked('verifier_not_installed')
  const out = await invoke(process.execPath, [entry, 'complete', item.provider, item.pr, item.task],
    { cwd, env: { ...env, AF_VERIFY_PR: item.pr, AF_VERIFY_TASK: item.task, AF_VERIFY_PROJECT: project } }, limits.evidence)
  if (out.expired) return blocked('evidence_timeout')
  if (!out.ok) return blocked(out.stderr.match(/^[a-z_]+$/m)?.[0] ?? 'evidence_rejected')
  const result = parse(out.stdout)
  const expected = { action: 'complete', ready: true, number: Number(item.pr), provider: item.provider, task: item.task, project }
  const bound = Object.entries(expected).every(([key, value]) => result?.[key] === value) &&
    commit.test(result.head) && result.regressions > 0 && typeof result.repo === 'string'
  return bound ? { state: 'accepted', head: result.head, base: result.base, repo: result.repo } : blocked('evidence_mismatch')
}

async function trustedLedger(path, env, repository) {
  if (!path || !isAbsolute(path)) return false
  const stat = inode(path)
  return Boolean(stat?.isFile() && stat.mode & 0o111) && (await locate(dirname(path), env))?.repository !== repository
}

async function readLedger(item, { project, env, repository }, evidence) {
  if (!await trustedLedger(env.AF_BIN, env, repository)) return blocked('af_unavailable')
  const status = async (...tail) => {
    const out = await invoke(env.AF_BIN, ['status', '--project', project, ...tail], { cwd: item.checkout, env }, limits.ledger)
    return out.ok ? parse(out.stdout) : null
  }
  const board = await status('--board', '--run', item.task)
  if (board?.schema !== 'af-board/1' || !Array.isArray(board.runs)) return blocked('ledger_unavailable')
  if (board.project?.id !== project || (await locate(board.project.path, env))?.repository !== repository) return blocked('project_mismatch')
  const [run] = board.runs
  if (board.runs.length !== 1 || run?.run !== item.task) return blocked('run_mismatch')
  if (run.desired === 'live') return { state: 'pending', reason: 'run_not_done' }
  if (run.desired !== 'done') return blocked('run_not_done')
  const [provider, ...others] = new Set(rowsFor(board.cards, item.task).map(card => card.provider))
  if (!provider || others.length) return blocked('provider_unbound')
  if (provider !== item.provider) return blocked('provider_mismatch')
  const url = `https://github.com/${evidence.repo}/pull/${item.pr}`
  if (rowsFor(board.prs, item.task).some(pr => pr.url !== url)) return blocked('pr_mismatch')
  const summary = (await status('--run', item.task, '--summary'))?.summary
  if (summary?.run !== item.task || summary.outcome !== 'done' || !commit.test(summary.sha)) return blocked('summary_unverified')
  if (!Array.isArray(summary.verify) || !summary.verify.length || summary.verify.some(row => row?.result !== 'green'))
    return blocked('verify_not_green')
  return summary.sha === evidence.head ? { state: 'confirmed', head: summary.sha } : blocked('commit_mismatch')
}

async function inspect(item, context) {
  let evidence = await readEvidence(item, context)
  let runDone = { state: 'not_checked' }
  if (evidence.state === 'accepted') {
    if (context.mode === 'done') runDone = await readLedger(item, context, evidence)
    const now = await locate(item.checkout, context.env)
    if (now?.repository !== context.repository || now.head !== evidence.head) evidence = blocked('target_changed')
  }
  return {
    provider: item.provider, pr: Number(item.pr), task: item.task, evidence, runDone,
    complete: evidence.state === 'accepted' && runDone.state === 'confirmed'
  }
}

export async function supervise(args, environment, cwd) {
  check(!environment.CI, 'local_only')
  const { mode, project, tasks: requested } = parseRequest(args, environment, cwd)
  const env = Object.fromEntries(Object.entries(environment).filter(([name]) => !name.startsWith('GIT_')))
  const repository = (await locate(cwd, env))?.repository
  check(repository, 'repository_unavailable')
  const tasks = []
  for (const item of requested) tasks.push(await inspect(item, { mode, project, env, repository }))
  const complete = tasks.every(item => item.complete)
  const passed = mode === 'done' ? complete : tasks.every(item => item.evidence.state === 'accepted')
  return { mode, project, passed, complete, tasks }
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    const report = await supervise(process.argv.slice(2), process.env, process.cwd())
    console.log(JSON.stringify(report))
    process.exitCode = report.passed ? 0 : 1
  } catch (error) {
    console.error(/^[a-z_]+$/.test(error.message) ? error.message : 'managed_task_failed')
    process.exitCode = 2
  }
}
