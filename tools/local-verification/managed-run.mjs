import { spawn } from 'node:child_process'
import { realpathSync, statSync } from 'node:fs'
import { isAbsolute, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { invoke, parseRequest, supervise } from './managed-task.mjs'
import { parseScreens } from './qa-execute.mjs'
import { verifyAdditional } from './managed-qa.mjs'

const preflight = fileURLToPath(new URL('./complete.sh', import.meta.url))
const check = (ok, message) => { if (!ok) throw new Error(message) }
const hold = reason => ({ complete: false, state: 'held', reason })

export function assignment(args, environment, cwd) {
  const [mode, flag, project, spec, option, folder, ...rest] = args
  const hasScreens = rest[0] === '--screens'
  const screens = hasScreens ? rest[1] : undefined
  if (hasScreens) parseScreens(screens)
  const [separator, ...options] = hasScreens ? rest.slice(2) : rest
  check(!environment.CI, 'local_only')
  check(mode === 'run' || mode === 'finish', 'invalid_mode')
  check(mode === 'run' ? separator === '--' : separator === undefined, 'invalid_arguments')
  check(option === '--evidence' && folder && isAbsolute(folder), 'invalid_evidence_folder')
  const evidence = realpathSync(folder)
  check(statSync(evidence).isDirectory() && !(evidence + sep).startsWith(realpathSync(cwd) + sep), 'invalid_evidence_folder')
  check(typeof spec === 'string' && !spec.includes('@'), 'invalid_task')
  const request = ['done', flag, project, spec]
  const { tasks: [item] } = parseRequest(request, environment, cwd)
  check(item.task.length <= 200 && !item.task.startsWith('-'), 'invalid_task')
  const env = Object.fromEntries(Object.entries(environment).filter(([key]) => !key.startsWith('GIT_')))
  Object.assign(env, { AF_VERIFY_PR: item.pr, AF_VERIFY_PROJECT: project, AF_VERIFY_TASK: item.task, AF_VERIFY_REQUIRED: '1' })
  return { mode, request, item, options, evidence, screens, env }
}

function launch(provider, options, env, cwd) {
  return new Promise(resolve => {
    const child = spawn(provider, options, { cwd, env, stdio: ['inherit', 2, 2] })
    child.once('error', () => resolve(false))
    child.once('close', status => resolve(status === 0))
  })
}

export async function manage(args, environment, cwd) {
  const { mode, request, item, options, evidence, screens, env } = assignment(args, environment, cwd)
  const prepare = async () => {
    const probe = await invoke('/bin/sh', [preflight, '--preflight', item.provider], { cwd, env }, 15000)
    if (!probe.ok) return false
    const value = JSON.parse(probe.stdout)
    return value.action === 'preflight' && value.installed === true && value.provider === item.provider
  }
  if (!await prepare()) return hold('preflight_failed')
  if (mode === 'run') {
    if (!await launch(item.provider, options, env, cwd)) return hold('provider_failed')
    if (!await prepare()) return hold('preflight_failed')
  }
  const inspect = async () => (await supervise(request, env, cwd)).tasks[0]
  const verified = await inspect()
  if (!verified.complete) return { ...hold(verified.evidence.reason ?? verified.runDone.reason), task: verified }
  const qa = await verifyAdditional({ item: verified, cwd, evidence, screens })
  if (!qa.passed) return { ...hold('additional_qa_failed'), qa }
  const final = await inspect()
  if (!final.complete || final.evidence.head !== verified.evidence.head || final.evidence.base !== verified.evidence.base ||
      final.evidence.repo !== verified.evidence.repo) return hold('target_changed')
  return { state: 'confirmed', complete: true, task: final, qa }
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    const result = await manage(process.argv.slice(2), process.env, process.cwd())
    console.log(JSON.stringify(result))
    process.exitCode = result.complete ? 0 : 1
  } catch (error) {
    console.error(JSON.stringify(hold(/^[a-z_]+$/.test(error.message) ? error.message : 'managed_run_failed')))
    process.exitCode = 2
  }
}
