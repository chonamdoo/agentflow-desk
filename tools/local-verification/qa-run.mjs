import { execFileSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, sep } from 'node:path'
import { isDeepStrictEqual } from 'node:util'
import { replayQa } from '../skill-eval-loop/qa-behavior-replay.mjs'
import { fileStore, observePair, shrinkFailure, signature, verifyModel, verifyMutation } from './qa-probes.mjs'
import { replay, select } from './qa-shadow.mjs'

const DEFAULT_CONCURRENCY = 2
const MAX_CONCURRENCY = 4
const classBDisabled = () => process.env.AFDESK_B_OFF === '1' || process.env.AF_B_OFF === '1'
const digest = value => createHash('sha256').update(value).digest('hex')
const check = (ok, message) => { if (!ok) throw new Error(message) }
const text = value => typeof value==='string' && value.trim().length>0
const record = value => value!==null && typeof value==='object' && !Array.isArray(value)
const clip = value => String(value).slice(0,500)
const runner = Object.fromEntries(['qa-run.mjs','qa-probes.mjs','../skill-eval-loop/qa-behavior.mjs',
  '../skill-eval-loop/qa-behavior-replay.mjs','../../skills/skills.lock.json']
  .map(file => [basename(file),digest(readFileSync(new URL(file,import.meta.url)))]))
const sessionFields = ['provider','runId','live','selected','loadedReceipt','delivered','reported','turn']
const turnFields = ['provider','runId','head','phase','isFinal','statusCode','reasonCode']
const executionFields = ['mode','isolation','locks','cancellable','dedup']
const executionModes = ['pure','read-only','mutating','action','serial']
const isolationModes = ['none','per-scratch','isolated-copy']
const only = (value, fields) => record(value) && Object.keys(value).every(key => fields.includes(key))
const pending = new WeakMap()

const inside = (path, root) => (path+sep).startsWith(root+sep)

const gitRaw = (cwd, args, settings={}, input=undefined) => execFileSync('git',['--no-replace-objects','--no-optional-locks',...args],{cwd,
  encoding:'utf8',timeout:90000,maxBuffer:64*1024*1024,input,stdio:[input===undefined ? 'ignore' : 'pipe','pipe','pipe'],
  env:{...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_'))),
    GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',GIT_NO_LAZY_FETCH:'1',LC_ALL:'C',...settings}})
const git = (cwd, args, settings={}) => gitRaw(cwd,args,settings).trim()

function checkoutOf(cwd) {
  const from = realpathSync(cwd), root = realpathSync(git(from,['rev-parse','--show-toplevel']))
  const store = path => realpathSync(git(path,['rev-parse','--absolute-git-dir']))
  let nearest = from
  while (!existsSync(join(nearest,'.git')) && nearest!==dirname(nearest)) nearest = dirname(nearest)
  return nearest===root && store(from)===store(root) ? {root,store:store(root)} : null
}

function convertedMismatch(cwd, fresh, scratch) {
  const entries = gitRaw(cwd,['ls-files','-s','-z'],fresh).split('\0').filter(Boolean)
  const tracked = []
  for (const entry of entries) {
    const tab = entry.indexOf('\t')
    if (tab<0) continue
    const mode = entry.slice(0,entry.indexOf(' '))
    if (mode==='100644' || mode==='100755') tracked.push(entry.slice(tab+1))
  }
  if (!tracked.length) return false
  const attrs = gitRaw(cwd,['check-attr','--stdin','-z','ident','filter','working-tree-encoding'],fresh,tracked.join('\0')+'\0').split('\0')
  const converted = new Set()
  for (let i=0;i+2<attrs.length;i+=3) {
    const [path,,value] = [attrs[i],attrs[i+1],attrs[i+2]]
    if (path && value!=='unspecified' && value!=='unset') converted.add(path)
  }
  if (!converted.size) return false
  const cleanDir = join(scratch,'clean')
  mkdirSync(cleanDir)
  gitRaw(cwd,['checkout-index','--prefix='+cleanDir+sep,'-f','--stdin','-z'],fresh,[...converted].join('\0')+'\0')
  for (const path of converted) {
    const actualPath = join(cwd,path)
    if (!existsSync(actualPath) || !lstatSync(actualPath).isFile()) return true
    const actual = readFileSync(actualPath)
    const expected = readFileSync(join(cleanDir,path))
    if (Buffer.compare(actual,expected)!==0) return true
  }
  return false
}

function checkoutProblem(cwd, {base,head}, scratch) {
  const dirty = settings => git(cwd,['status','--porcelain','--untracked-files=normal','--ignore-submodules=none'],settings)!==''
  if (git(cwd,['rev-parse','HEAD'])!==head) return 'other_head'
  if (git(cwd,['for-each-ref',`refs/replace/${base}`,`refs/replace/${head}`])) return 'replaced_commit'
  if (dirty()) return 'dirty_checkout'
  const folder = mkdtempSync(join(scratch,'index-'))
  try {
    const fresh = {GIT_INDEX_FILE:join(folder,'index')}
    git(cwd,['read-tree',head],fresh)
    if (dirty(fresh)) return 'dirty_checkout'
    return convertedMismatch(cwd,fresh,folder) ? 'dirty_checkout' : null
  } finally {
    rmSync(folder,{recursive:true,force:true})
  }
}

async function verifyRules({rules,run,timeoutMs=600_000,expectedHead,signal}) {
  check(Array.isArray(rules) && rules.length>0 && rules.every(text),'rules_required')
  check(Number.isFinite(timeoutMs) && timeoutMs>0,'invalid_timeout')
  check(!signal?.aborted,'cancelled')
  const controller = new AbortController(), started = performance.now()
  let timer, onAbort
  const expiry = new Promise((_,reject) => {
    timer = setTimeout(() => { controller.abort(); reject(new Error('timeout')) },timeoutMs)
    if (signal) {
      onAbort = () => { controller.abort(); reject(new Error('cancelled')) }
      signal.addEventListener('abort',onAbort,{once:true})
    }
  })
  try {
    const raw = await Promise.race([Promise.resolve().then(() => run(controller.signal)),expiry])
    check(!signal?.aborted,'cancelled')
    let report
    try { report = JSON.parse(JSON.stringify(structuredClone(raw))) }
    catch { throw new Error('malformed_report') }
    check(performance.now()-started<=timeoutMs,'timeout')
    check(record(report) && record(report.checks) &&
      Object.values(report.checks).every(count => Number.isSafeInteger(count) && count>=0),'malformed_report')
    const {checks,failures} = report
    const count = rule => Object.hasOwn(checks,rule) ? checks[rule] : 0
    signature(failures)
    check(failures.every(({rule}) => count(rule)>0),'failure_without_execution')
    const missing = rules.filter(rule => !count(rule))
    const totalChecks = Object.values(checks).reduce((sum,value) => sum+value,0)
    const passing = failures.length===0 && missing.length===0
    if (report.head!==undefined) check(typeof report.head==='string' && (!expectedHead || report.head===expectedHead),'stale_report')
    if (report.build!==undefined) check(typeof report.build==='string' && (!expectedHead || report.build===expectedHead),'stale_report')
    if (report.verdict!==undefined) check(report.verdict===(passing ? 'green' : 'request-changes'),'conflicting_report')
    if (report.ok!==undefined) check(typeof report.ok==='boolean' && report.ok===passing,'conflicting_report')
    if (report.exit!==undefined) check(Number.isInteger(report.exit) && (report.exit===0)===passing,'conflicting_report')
    if (report.status!==undefined) {
      const allowed = passing ? ['passed','green','ok'] : ['failed','request-changes']
      check(typeof report.status==='string' && allowed.includes(report.status),'conflicting_report')
    }
    if (report.executed!==undefined) check(Number.isSafeInteger(report.executed) && report.executed>0 && report.executed===totalChecks,'conflicting_report')
    return {verdict:passing ? 'green' : 'request-changes',
      reason:missing.length ? 'check_missing:'+missing.join(',') : undefined,failures,reports:{normal:{checks}}}
  } finally {
    clearTimeout(timer)
    if (signal && onAbort) signal.removeEventListener('abort',onAbort)
  }
}

const probes = {pair:observePair,mutation:verifyMutation,model:verifyModel}
const executedBy = ({observations,reports={}}) => observations ? observations.length
  : Object.values(reports).flatMap(report => Object.values(report.checks)).reduce((sum,count) => sum+count,0)

async function runProbe(id, {shrink,...probe}, folder, expectedHead, signal) {
  let result
  try {
    result = await (probes[id] ?? verifyRules)({...probe,expectedHead,signal})
  } catch (error) {
    return {verdict:'blocked',reason:error?.message==='cancelled' ? 'cancelled' : 'probe_failed',detail:clip(error?.message ?? error)}
  }
  if (!shrink || !result.failures?.length || !folder) return result
  try {
    mkdirSync(folder)
    const {status,reason,attempts,confirmed} = await shrinkFailure({...shrink(result.failures),
      failures:result.failures,save:fileStore(folder),signal})
    return {...result,shrink:{status,reason,attempts,confirmed,folder:basename(folder)}}
  } catch (error) {
    return {...result,shrink:{status:'blocked',reason:clip(error?.message ?? error)}}
  }
}

const brief = item => typeof item?.detail==='string' ? {...item,detail:clip(item.detail)} : item
const briefed = item => ({...brief(item),...Object.fromEntries(['failures','gaps','problems']
  .filter(field => Array.isArray(item[field])).map(field => [field,item[field].map(brief)]))})
const storable = result => result.reports ? {...briefed(result),
  reports:Object.fromEntries(Object.entries(result.reports).map(([phase,report]) => [phase,briefed(report)]))} : briefed(result)

const handlerExecution = handler => handler?.execution ?? {mode:'serial',isolation:'none',locks:[],cancellable:false,dedup:false}
const normalizeLocks = handler => [...new Set(handlerExecution(handler).locks ?? [])].sort()

const isConcurrentEligible = (id, handler) => {
  if (classBDisabled() || id==='mutation') return false
  const exec = handlerExecution(handler)
  if (exec.mode!=='pure' && exec.mode!=='read-only') return false
  if (exec.cancellable!==true) return false
  return exec.isolation==='per-scratch' || (exec.mode==='pure' && exec.isolation==='none')
}

const isPureDedupEligible = (id, handler, session) => {
  if (classBDisabled() || id==='mutation') return false
  if (!session || session.live===true || !text(session.provider) || !text(session.runId)) return false
  const exec = handlerExecution(handler)
  if (exec.dedup!==true) return false
  if (exec.mode!=='pure' && exec.mode!=='read-only') return false
  if (handler.probes.some(item => typeof item?.shrink==='function')) return false
  return exec.isolation==='per-scratch' || (exec.mode==='pure' && exec.isolation==='none')
}

const turnIdentity = session => session ? {
  provider:session.provider ?? null,
  runId:session.runId ?? null,
  live:session.live===true,
  turn:session.turn ? {
    provider:session.turn.provider ?? null,
    runId:session.turn.runId ?? null,
    head:session.turn.head ?? null,
    phase:session.turn.phase ?? null,
    isFinal:session.turn.isFinal ?? null
  } : null
} : null

const exactDedupKey = (id, handler, fingerprint, binding, cwd, evidence, session) => {
  const exec = handlerExecution(handler)
  return digest(JSON.stringify({
    session:turnIdentity(session),
    input:{id,fingerprint,base:binding.base,head:binding.head,inputs:binding.inputs,policy:binding.policy},
    runtime:{environment:binding.environment,cwd},
    tool:{command:handler.command,tools:handler.tools,runner:binding.runner},
    isolation:{mode:exec.mode,isolation:exec.isolation,locks:normalizeLocks(handler),cancellable:exec.cancellable===true,evidence}
  }))
}

export function createPureMemo({session,base,head,environment,cwd,evidence}) {
  const enabled = !classBDisabled() &&
    record(session) && session.live!==true && text(session.provider) && text(session.runId) &&
    text(base) && text(head) && record(environment) && text(cwd) && text(evidence)
  const entries = new Map()
  let executions = 0
  let reuses = 0
  const turn = enabled ? turnIdentity(session) : null
  const run = async ({input,tool,isolation,bypass=false,verifyMatch=false}, fn) => {
    if (!enabled || !text(isolation) || isolation==='mutating' || isolation==='action' || isolation==='serial') {
      executions++
      return fn()
    }
    const key = digest(JSON.stringify({
      session:turn,
      input:{base,head,...input},
      runtime:{environment,cwd},
      tool,
      isolation:{scope:isolation,evidence}
    }))
    if (bypass) {
      executions++
      const fresh = await fn()
      if (entries.has(key)) {
        const prior = await entries.get(key)
        if (!isDeepStrictEqual(prior,fresh)) {
          entries.delete(key)
          if (verifyMatch) throw new Error('conflicting_observation')
        }
      }
      return structuredClone(fresh)
    }
    if (entries.has(key)) {
      reuses++
      return structuredClone(await entries.get(key))
    }
    executions++
    const promise = Promise.resolve().then(() => fn()).then(
      value => structuredClone(value),
      error => {
        entries.delete(key)
        throw error
      }
    )
    entries.set(key,promise)
    return structuredClone(await promise)
  }
  return {run,stats:() => ({executions,reuses})}
}

async function evaluateProbes(id, handler, binding, folder, signal) {
  const started = performance.now(), results = []
  for (const [index,probe] of handler.probes.entries()) {
    results.push(await runProbe(id,probe,folder ? join(folder,`shrink-${index}`) : null,binding.head,signal))
  }
  const worst = ['request-changes','blocked'].map(verdict => results.find(result => result.verdict===verdict)).find(Boolean)
  const executed = results.reduce((sum,result) => sum+executedBy(result),0)
  const outcome = {
    verdict:worst?.verdict ?? (executed>0 ? 'green' : 'blocked'),
    reason:worst ? clip(worst.reason ?? worst.gaps?.[0]?.reason ?? 'failed') : (executed>0 ? undefined : 'zero_executed'),
    executed,
    runMs:Math.round(performance.now()-started)
  }
  return {results,outcome}
}

function persistCheckArtifact(id, handler, fingerprint, binding, evidence, baseOutcome, results, folder=null) {
  const outcome = {...baseOutcome}
  const dir = folder ?? mkdtempSync(join(evidence,`qa-${id}-${fingerprint.slice(0,16)}-`))
  let artifact = null
  try {
    const body = JSON.stringify({check:id,fingerprint,...binding,command:handler.command,tools:handler.tools,...outcome,
      results:results.map(storable)},null,2)+'\n'
    writeFileSync(join(dir,'result.json'),body,{flag:'wx',mode:0o600,flush:true})
    artifact = {path:join(basename(dir),'result.json'),sha256:digest(body)}
  } catch {
    if (outcome.verdict==='green') Object.assign(outcome,{verdict:'blocked',reason:'artifact_not_saved'})
  }
  return {id,fingerprint,...outcome,shrink:results.flatMap(result => result.shrink?.status ?? []),artifact}
}

async function start(id, handler, binding, cwd, evidence, session, signal) {
  const source = JSON.stringify(handler,(_,value) => typeof value==='function' ? String(value) : value)
  const fingerprint = digest(JSON.stringify([id,binding,source]))
  if (signal?.aborted) {
    return {id,fingerprint,verdict:'blocked',reason:'cancelled',executed:0,runMs:0,shrink:[],artifact:null,shared:false}
  }
  if (!isPureDedupEligible(id,handler,session)) {
    const folder = mkdtempSync(join(evidence,`qa-${id}-${fingerprint.slice(0,16)}-`))
    const {results,outcome} = await evaluateProbes(id,handler,binding,folder,signal)
    return {...persistCheckArtifact(id,handler,fingerprint,binding,evidence,outcome,results,folder),shared:false}
  }
  const key = exactDedupKey(id,handler,fingerprint,binding,cwd,evidence,session)
  const active = pending.get(handler) ?? new Map()
  pending.set(handler,active)
  let entry = active.get(key)
  const shared = Boolean(entry)
  if (!entry) {
    const controller = new AbortController()
    entry = {controller,waiters:0}
    entry.work = evaluateProbes(id,handler,binding,null,controller.signal).finally(() => {
      active.delete(key)
      if (active.size===0) pending.delete(handler)
    })
    active.set(key,entry)
  }
  entry.waiters++
  let onAbort
  let released = false
  const releaseWaiter = abortUnderlying => {
    if (released) return
    released = true
    entry.waiters--
    if (abortUnderlying && entry.waiters===0) entry.controller.abort()
  }
  try {
    const awaited = signal
      ? await Promise.race([
          entry.work,
          new Promise((_,reject) => {
            onAbort = () => {
              releaseWaiter(true)
              reject(new Error('cancelled'))
            }
            if (signal.aborted) onAbort()
            else signal.addEventListener('abort',onAbort,{once:true})
          })
        ])
      : await entry.work
    releaseWaiter(false)
    if (signal?.aborted) {
      return {id,fingerprint,verdict:'blocked',reason:'cancelled',executed:0,runMs:0,shrink:[],artifact:null,shared:false}
    }
    return {...persistCheckArtifact(id,handler,fingerprint,binding,evidence,structuredClone(awaited.outcome),structuredClone(awaited.results)),shared}
  } catch (error) {
    releaseWaiter(Boolean(signal?.aborted))
    if (error?.message==='cancelled' || signal?.aborted) {
      return {id,fingerprint,verdict:'blocked',reason:'cancelled',executed:0,runMs:0,shrink:[],artifact:null,shared:false}
    }
    throw error
  } finally {
    if (signal && onAbort) signal.removeEventListener('abort',onAbort)
  }
}

function validate(ids, handlers, session, concurrency) {
  if (concurrency!==undefined) check(Number.isInteger(concurrency) && concurrency>=1 && concurrency<=MAX_CONCURRENCY,'invalid_concurrency')
  for (const id of ids) {
    if (!Object.hasOwn(handlers,id)) continue
    const {command,tools,probes:list,execution} = handlers[id] ?? {}
    const validExec = execution===undefined || (
      only(execution,executionFields) &&
      executionModes.includes(execution.mode) &&
      isolationModes.includes(execution.isolation) &&
      (execution.locks===undefined || (Array.isArray(execution.locks) && execution.locks.every(text))) &&
      (execution.cancellable===undefined || typeof execution.cancellable==='boolean') &&
      (execution.dedup===undefined || typeof execution.dedup==='boolean')
    )
    check(text(command) && record(tools) && Object.keys(tools).length>0 && Object.values(tools).every(text) &&
      Array.isArray(list) && list.length>0 && list.every(record) && validExec,'invalid_handler:'+id)
  }
  check(session===null || (only(session,sessionFields) && ['claude','codex','agy','grok'].includes(session.provider) &&
    (session.runId===undefined || text(session.runId) && /^[\w.:-]{1,200}$/.test(session.runId)) &&
    (session.turn===undefined || session.turn===null || only(session.turn,turnFields)) &&
    [undefined,null,'green','blocked','request-changes'].includes(session.reported)),'invalid_session')
}

async function runScheduled(tasks, limit, signal) {
  const outcomes = new Array(tasks.length)
  const startedAt = performance.now()
  if (!tasks.length) return {outcomes,maxOverlap:0,overlappedChecks:0,wallMs:0}
  const heldLocks = new Set()
  let inFlight = 0
  let serialActive = false
  let maxOverlap = 0
  let overlappedChecks = 0
  const queue = tasks.map((task,index) => ({...task,index,done:false,started:false,overlapped:false}))
  const canStart = entry => {
    if (entry.started || entry.done || signal?.aborted || serialActive) return false
    if (!entry.concurrent || limit<=1) return inFlight===0
    if (inFlight>=limit) return false
    return entry.locks.every(lock => !heldLocks.has(lock))
  }
  let finishOnAbort
  await new Promise(resolve => {
    finishOnAbort = () => {
      for (const entry of queue) {
        if (!entry.started && !entry.done) {
          entry.done = true
          outcomes[entry.index] = entry.cancelledOutcome()
        }
      }
      if (inFlight===0) resolve()
    }
    const pump = () => {
      if (signal?.aborted) {
        finishOnAbort()
        return
      }
      let launched = true
      while (launched) {
        launched = false
        for (const entry of queue) {
          if (!canStart(entry)) continue
          entry.started = true
          launched = true
          const isSerial = !entry.concurrent || limit<=1
          if (isSerial) serialActive = true
          for (const lock of entry.locks) heldLocks.add(lock)
          inFlight++
          if (inFlight>maxOverlap) maxOverlap = inFlight
          if (inFlight>1) {
            for (const other of queue) {
              if (other.started && !other.done) other.overlapped = true
            }
          }
          Promise.resolve()
            .then(() => entry.run())
            .then(
              value => { outcomes[entry.index] = value },
              error => { outcomes[entry.index] = entry.errorOutcome(error) }
            )
            .finally(() => {
              inFlight--
              if (isSerial) serialActive = false
              for (const lock of entry.locks) heldLocks.delete(lock)
              entry.done = true
              if (entry.overlapped) overlappedChecks++
              if (queue.every(item => item.done)) resolve()
              else pump()
            })
          if (isSerial) break
        }
      }
      if (queue.every(item => item.done)) resolve()
    }
    if (signal) signal.addEventListener('abort',finishOnAbort,{once:true})
    pump()
  })
  if (signal && finishOnAbort) signal.removeEventListener('abort',finishOnAbort)
  return {outcomes,maxOverlap,overlappedChecks,wallMs:Math.round(performance.now()-startedAt)}
}

function turnConflicts(session, head) {
  const turn = session?.turn
  if (!turn) return []
  return [turn.provider===session.provider ? null : 'turn_other_provider',
    text(turn.runId) && turn.runId===session.runId ? null : 'turn_other_run',
    turn.head===head ? null : 'turn_other_head'].filter(Boolean)
}

function judge(plan, ids, outcomes, session) {
  const id = randomUUID(), slot = session?.provider ?? 'claude'
  const executions = outcomes.map(({id:name,verdict,reason,executed,artifact,command}) => ({check:name,build:plan.head,runId:id,
    ...(verdict==='blocked' ? {unavailable:reason} : {command,exit:verdict==='green' ? 0 : 1,executed,artifact:artifact?.path})}))
  const {provider:_,...evidence} = session ?? {}
  const [{runs}] = replayQa([{id:plan.id,request:plan.explicitQa ? 'explicit-qa' : 'changed-scope',head:plan.head,
    wantsQa:plan.explicitQa,required:ids,runs:{[slot]:{...evidence,id,executions}}}])
  return runs[slot]
}

function checkoutChanged(cwd, root, store, plan, folder) {
  try {
    const after = checkoutOf(cwd)
    return after?.root!==root || after.store!==store || Boolean(checkoutProblem(root,plan,folder))
  } catch {
    return true
  }
}

export async function runQa({record:shadow,cwd,handlers,evidence,session=null,concurrency,signal,probeStats=null}) {
  const plan = structuredClone(shadow), delivery = structuredClone(session)
  const checkout = checkoutOf(cwd), folder = realpathSync(evidence)
  check(checkout,'wrong_worktree')
  const {root,store} = checkout
  check(!inside(folder,root),'evidence_inside_checkout')
  const verified = replay(plan,root)
  const {base,head,phase,explicitQa,existing,inputs,environment,policy,selection} = plan
  const ids = [...new Set([...existing,...selection.extra])]
  validate(ids,handlers,delivery,concurrency)
  const effectiveConcurrency = classBDisabled() ? 1 : (concurrency ?? DEFAULT_CONCURRENCY)
  const holds = [...verified.changed.map(field => 'record_changed:'+field),verified.sameEnvironment ? null : 'environment_changed',
    checkoutProblem(root,plan,folder)].filter(Boolean)
  const binding = {base,head,inputs:inputs.sha256,environment,policy,runner}
  const runnable = holds.length===0
  const ordered = []
  const tasks = []
  for (const id of ids) {
    if (runnable && Object.hasOwn(handlers,id)) {
      const slot = ordered.length
      const handler = handlers[id]
      ordered.push(null)
      tasks.push({
        id,
        slot,
        concurrent:isConcurrentEligible(id,handler),
        locks:normalizeLocks(handler),
        run:async () => ({...await start(id,handler,binding,root,folder,delivery,signal),command:handler.command}),
        cancelledOutcome:() => ({id,verdict:'blocked',reason:'cancelled',executed:0,runMs:0,shrink:[],artifact:null,shared:false,command:handler.command}),
        errorOutcome:error => ({id,verdict:'blocked',reason:'probe_failed',detail:clip(error?.message ?? error),executed:0,runMs:0,shrink:[],artifact:null,shared:false,command:handler.command})
      })
    } else if (!runnable || existing.includes(id)) {
      ordered.push({id,verdict:'blocked',reason:'not_executed_here',executed:0,artifact:null})
    }
  }
  const scheduled = await runScheduled(tasks,effectiveConcurrency,signal)
  for (let i=0;i<tasks.length;i++) ordered[tasks[i].slot] = scheduled.outcomes[i]
  const outcomes = ordered
  if (signal?.aborted) holds.push('run_cancelled')
  if (runnable) {
    const changed = checkoutChanged(cwd,root,store,plan,folder)
    if (changed) holds.push('checkout_changed')
    if (selection.blocked) holds.push('selection_blocked')
    if (phase==='fast') {
      try {
        holds.push(...select({base,head,required:existing,explicitQa},root).selection.extra
          .filter(id => !ids.includes(id)).map(id => 'deferred_to_final:'+id))
      } catch {
        if (!changed) holds.push('checkout_changed')
      }
    }
  }
  const conflicts = turnConflicts(delivery,head)
  holds.push(...conflicts)
  const judged = judge(plan,ids,outcomes,delivery)
  const verdict = judged.verdict==='green' && holds.length ? 'blocked' : judged.verdict
  const count = wanted => outcomes.filter(outcome => outcome.verdict===wanted).length
  const reported = judged.reported
  const observedVerdict = outcomes.some(item => item.verdict==='request-changes') ||
    ids.some(id => !existing.includes(id) && !outcomes.some(item => item.id===id))
    ? 'request-changes'
    : (outcomes.some(item => item.verdict==='blocked') || !ids.length ? 'blocked' : 'green')
  const memoStats = typeof probeStats==='function' ? probeStats() : {executions:0,reuses:0}
  const sharedChecks = outcomes.filter(outcome => outcome.shared).length
  const report = {
    scope:'additional-local-checks',authoritative:false,verdict,reasons:[...new Set([...holds,...judged.reasons])],
    binding:{record:plan.id,phase,fingerprint:digest(JSON.stringify(binding)),...binding},
    counts:{required:ids.length,started:outcomes.filter(outcome => outcome.shared===false).length,
      shared:sharedChecks,passed:count('green'),failed:count('request-changes'),
      blocked:count('blocked'),missing:ids.length-outcomes.length},
    checks:outcomes.map(({command:_,...outcome}) => outcome),
    observations:{source:'observed',verdict:observedVerdict,executed:outcomes.reduce((sum,item) => sum+item.executed,0),
      checks:outcomes.map(({id,verdict:itemVerdict,executed}) => ({id,verdict:itemVerdict,executed}))},
    modelClaim:{source:'model_claim',verdict:reported,matches:reported===null ? null : reported===verdict,authoritative:false},
    execution:{concurrency:effectiveConcurrency,mode:effectiveConcurrency>1 ? 'bounded' : 'serial',
      maxOverlap:scheduled.maxOverlap,overlappedChecks:scheduled.overlappedChecks,
      duplicateChecksSuppressed:sharedChecks,duplicateProbesSuppressed:memoStats.reuses,
      probeExecutions:memoStats.executions,wallMs:scheduled.wallMs},
    qa:{requested:explicitQa,provider:delivery?.provider ?? null,runId:delivery?.runId ?? null,live:judged.live,
      turn:judged.turn && !conflicts.length,selection:judged.selection,digest:judged.digest,procedure:judged.procedure},
    selfReport:{verdict:reported,matches:reported===null ? null : reported===verdict}
  }
  const body = JSON.stringify(report)+'\n', path = join(folder,`qa-report-${judged.id}.json`)
  writeFileSync(path,body,{flag:'wx',mode:0o600,flush:true})
  return {...report,evidence:{path,sha256:digest(body)}}
}

export function summary({verdict,reasons,counts,binding,checks,evidence}) {
  return {verdict,reasons:reasons.slice(0,10),reasonCount:reasons.length,counts,head:binding.head,
    fingerprint:binding.fingerprint.slice(0,16),failed:checks.filter(item => item.verdict!=='green' && item.artifact)
      .map(({id,reason,shrink,artifact}) => ({id,reason,shrink,artifact:artifact.path})),evidence}
}
