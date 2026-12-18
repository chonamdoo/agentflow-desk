import { execFileSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, sep } from 'node:path'
import { replayQa } from '../skill-eval-loop/qa-behavior-replay.mjs'
import { fileStore, observePair, shrinkFailure, signature, verifyModel, verifyMutation } from './qa-probes.mjs'
import { replay, select } from './qa-shadow.mjs'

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

async function verifyRules({rules,run,timeoutMs=600_000}) {
  check(Array.isArray(rules) && rules.length>0 && rules.every(text),'rules_required')
  const controller = new AbortController(), started = performance.now()
  let timer
  const expiry = new Promise((_,reject) => {
    timer = setTimeout(() => { controller.abort(); reject(new Error('timeout')) },timeoutMs)
  })
  try {
    const raw = await Promise.race([Promise.resolve().then(() => run(controller.signal)),expiry])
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
    return {verdict:failures.length || missing.length ? 'request-changes' : 'green',
      reason:missing.length ? 'check_missing:'+missing.join(',') : undefined,failures,reports:{normal:{checks}}}
  } finally {
    clearTimeout(timer)
  }
}

const probes = {pair:observePair,mutation:verifyMutation,model:verifyModel}
const executedBy = ({observations,reports={}}) => observations ? observations.length
  : Object.values(reports).flatMap(report => Object.values(report.checks)).reduce((sum,count) => sum+count,0)

async function runProbe(id, {shrink,...probe}, folder) {
  let result
  try {
    result = await (probes[id] ?? verifyRules)(probe)
  } catch (error) {
    return {verdict:'blocked',reason:'probe_failed',detail:clip(error?.message ?? error)}
  }
  if (!shrink || !result.failures?.length) return result
  try {
    mkdirSync(folder)
    const {status,reason,attempts,confirmed} = await shrinkFailure({...shrink(result.failures),
      failures:result.failures,save:fileStore(folder)})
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

async function execute(id, handler, fingerprint, binding, evidence) {
  const started = performance.now(), results = []
  const folder = mkdtempSync(join(evidence,`qa-${id}-${fingerprint.slice(0,16)}-`))
  for (const [index,probe] of handler.probes.entries()) results.push(await runProbe(id,probe,join(folder,`shrink-${index}`)))
  const worst = ['request-changes','blocked'].map(verdict => results.find(result => result.verdict===verdict)).find(Boolean)
  const outcome = {verdict:worst?.verdict ?? 'green',reason:worst && clip(worst.reason ?? worst.gaps?.[0]?.reason ?? 'failed'),
    executed:results.reduce((sum,result) => sum+executedBy(result),0),runMs:Math.round(performance.now()-started)}
  let artifact = null
  try {
    const body = JSON.stringify({check:id,fingerprint,...binding,command:handler.command,tools:handler.tools,...outcome,
      results:results.map(storable)},null,2)+'\n'
    writeFileSync(join(folder,'result.json'),body,{flag:'wx',mode:0o600,flush:true})
    artifact = {path:join(basename(folder),'result.json'),sha256:digest(body)}
  } catch {
    if (outcome.verdict==='green') Object.assign(outcome,{verdict:'blocked',reason:'artifact_not_saved'})
  }
  return {id,fingerprint,...outcome,shrink:results.flatMap(result => result.shrink?.status ?? []),artifact}
}

function start(id, handler, binding, cwd, evidence) {
  const source = JSON.stringify(handler,(_,value) => typeof value==='function' ? String(value) : value)
  const fingerprint = digest(JSON.stringify([id,binding,source]))
  const key = JSON.stringify([fingerprint,cwd,evidence])
  const active = pending.get(handler) ?? new Map()
  pending.set(handler,active)
  if (active.has(key)) return active.get(key).then(outcome => ({...outcome,shared:true}))
  const work = execute(id,handler,fingerprint,binding,evidence).finally(() => active.delete(key))
  active.set(key,work)
  return work.then(outcome => ({...outcome,shared:false}))
}

function validate(ids, handlers, session) {
  for (const id of ids) {
    if (!Object.hasOwn(handlers,id)) continue
    const {command,tools,probes:list} = handlers[id] ?? {}
    check(text(command) && record(tools) && Object.keys(tools).length>0 && Object.values(tools).every(text) &&
      Array.isArray(list) && list.length>0 && list.every(record),'invalid_handler:'+id)
  }
  check(session===null || (only(session,sessionFields) && ['claude','codex','agy'].includes(session.provider) &&
    (session.runId===undefined || text(session.runId) && /^[\w.:-]{1,200}$/.test(session.runId)) &&
    (session.turn===undefined || session.turn===null || only(session.turn,turnFields)) &&
    [undefined,null,'green','blocked','request-changes'].includes(session.reported)),'invalid_session')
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

export async function runQa({record:shadow,cwd,handlers,evidence,session=null}) {
  const plan = structuredClone(shadow), delivery = structuredClone(session)
  const checkout = checkoutOf(cwd), folder = realpathSync(evidence)
  check(checkout,'wrong_worktree')
  const {root,store} = checkout
  check(!inside(folder,root),'evidence_inside_checkout')
  const verified = replay(plan,root)
  const {base,head,phase,explicitQa,existing,inputs,environment,policy,selection} = plan
  const ids = [...new Set([...existing,...selection.extra])]
  validate(ids,handlers,delivery)
  const holds = [...verified.changed.map(field => 'record_changed:'+field),verified.sameEnvironment ? null : 'environment_changed',
    checkoutProblem(root,plan,folder)].filter(Boolean)
  const binding = {base,head,inputs:inputs.sha256,environment,policy,runner}
  const runnable = holds.length===0, outcomes = []
  for (const id of ids) {
    if (runnable && Object.hasOwn(handlers,id))
      outcomes.push({...await start(id,handlers[id],binding,root,folder),command:handlers[id].command})
    else if (!runnable || existing.includes(id))
      outcomes.push({id,verdict:'blocked',reason:'not_executed_here',executed:0,artifact:null})
  }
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
  const report = {
    scope:'additional-local-checks',authoritative:false,verdict,reasons:[...new Set([...holds,...judged.reasons])],
    binding:{record:plan.id,phase,fingerprint:digest(JSON.stringify(binding)),...binding},
    counts:{required:ids.length,started:outcomes.filter(outcome => outcome.shared===false).length,
      shared:outcomes.filter(outcome => outcome.shared).length,passed:count('green'),failed:count('request-changes'),
      blocked:count('blocked'),missing:ids.length-outcomes.length},
    checks:outcomes.map(({command:_,...outcome}) => outcome),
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
