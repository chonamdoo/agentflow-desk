import { execFileSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { existsSync, readFileSync, realpathSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { classify, fixtureList, gitChanges, needsList, planQa, ruleTableHash } from './qa-scope.mjs'

const here = fileURLToPath(import.meta.url)
const digest = value => createHash('sha256').update(value).digest('hex')
const check = (ok, message) => { if (!ok) throw new Error(message) }
const commit = /^[0-9a-f]{40}$/
const name = /^[\w.:-]{1,64}$/
const list = value => Array.isArray(value) && value.length<=64 && value.every(item => typeof item==='string' && name.test(item))
const limit = 256*1024

export const existingChecks = ['independent_reviews','lint','policy_model','check_model_drift','build_server_and_runner','regression_journeys']

const git = (cwd, ...args) => execFileSync('git',['--no-replace-objects','--no-optional-locks',...args],{cwd,encoding:'utf8',timeout:10000,stdio:['ignore','pipe','pipe'],
  env:{...Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_'))),
    GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',GIT_NO_LAZY_FETCH:'1',GIT_GRAFT_FILE:'/dev/null',LC_ALL:'C'}}).trim()
const policy = () => Object.fromEntries(['qa-scope.mjs','qa-shadow.mjs']
  .map(file => [file,digest(readFileSync(new URL(file,import.meta.url)))]))

export function buildRecord({base,head,required,explicitQa,phase}, changes, fixtures, cwd, plan=planQa({changes,required,explicitQa,phase,fixtures})) {
  const identity = {
    version:1,base,head,phase,explicitQa,existing:required,
    inputs:{changes:changes.length,sha256:digest(JSON.stringify(changes))},
    rules:ruleTableHash,fixtures:fixtures?.sha256 ?? null,
    policy:policy(),
    selection:{
      extra:plan.extra,blocked:plan.blocked,dropped:required.filter(id => !plan.required.includes(id)),
      reasons:plan.reasons.slice(0,100).map(reason => reason.slice(0,300)),
      reasonCount:plan.reasons.length,reasonsSha256:digest(JSON.stringify(plan.reasons))
    }
  }
  return {
    mode:'shadow',authoritative:false,purpose:phase==='fast' ? 'local-feedback' : 'final-comparison',
    id:digest(JSON.stringify(identity)),...identity,
    environment:{node:process.version,platform:process.platform,arch:process.arch,git:git(cwd,'--version')}
  }
}

const valid = ({base,head,required,explicitQa,phase}) => commit.test(base) && commit.test(head) && list(required) &&
  typeof explicitQa==='boolean' && ['fast','final'].includes(phase)

export function select({base,head,required=[],explicitQa=false,phase='final'}, cwd, options={}) {
  const request = {base,head,required,explicitQa,phase}
  check(valid(request),'invalid_shadow_request')
  const changes = gitChanges(base,head,cwd,options)
  const fixtures = changes.some(needsList) ? fixtureList(base,cwd,options) : null
  return buildRecord(request,changes,fixtures,cwd)
}

export const fastChange = ({path,oldPath,status,oldMode,newMode}) => /^[AMD]$/.test(status) && !oldPath &&
  [oldMode,newMode].every(mode => mode==='000000' || mode==='100644') && classify(path).every(name => name==='doc' || name==='copy')

export function recordFast({base,head,plan,timing}, folder, cwd, {timeoutMs=2500,signal}={}) {
  const request = {base,head,required:existingChecks,explicitQa:false,phase:'final'}
  check(valid(request),'invalid_shadow_request')
  let changes
  try { changes = gitChanges(base,head,cwd,{timeoutMs,signal}) }
  catch {
    if (signal?.aborted) throw new Error('shadow_interrupted')
    return null
  }
  if (!changes.length || !changes.every(fastChange)) return null
  const entry = {...buildRecord(request,changes,null,cwd),plan,timing}
  return summary(entry,publish(entry,folder))
}

export function replay(record, cwd) {
  check(record?.mode==='shadow' && record.version===1,'invalid_shadow_record')
  const {base,head,existing:required,explicitQa,phase} = record
  const again = select({base,head,required,explicitQa,phase},cwd)
  const fields = Object.keys(again).filter(key => key!=='environment')
  const changed = fields.filter(key => JSON.stringify(again[key])!==JSON.stringify(record[key]))
  return {mode:'shadow',authoritative:false,id:again.id,same:changed.length===0,changed,
    sameEnvironment:JSON.stringify(again.environment)===JSON.stringify(record.environment)}
}

export function devCheck(text) {
  const events = text.split('\n').filter(line => line.startsWith('{')).flatMap(line => {
    try { return [JSON.parse(line)] } catch { return [] }
  })
  const seconds = value => Number.isFinite(value) && value>=0 ? value : null
  const latest = events.findLastIndex(event => event.event==='af-dev-check-plan')
  const planned = events[latest]?.tasks
  const runs = events.slice(latest+1).filter(event => event.event==='af-dev-check' && typeof event.task==='string' && name.test(event.task))
    .slice(-64).map(({task,exit,cached,wait_s,run_s}) => ({task,exit:Number.isInteger(exit) ? exit : null,
      cached:cached===true,wait_s:seconds(wait_s),run_s:seconds(run_s)}))
  return {existing:list(planned) ? planned : [...new Set(runs.map(run => run.task))],runs}
}

export function publish(record, folder) {
  const text = JSON.stringify(record)
  check(record.mode==='shadow' && record.authoritative===false && /^[0-9a-f]{64}$/.test(record.id) && text.length<limit,'invalid_shadow_record')
  const sha256 = digest(text)
  const path = join(folder,'shadow-'+record.id.slice(0,16)+'-'+sha256.slice(0,16)+'.json')
  const draft = path+'.'+randomUUID()
  writeFileSync(draft,text,{mode:0o600,flag:'wx'})
  renameSync(draft,path)
  return {path,sha256}
}

export function summary(record, evidence=null) {
  const {mode,authoritative,purpose,id,selection:{extra,blocked,dropped,reasonCount}} = record
  return {mode,authoritative,purpose,id,extra,blocked,dropped,reasonCount,evidence}
}

export function record({base,head,plan,timing}, folder, cwd) {
  const entry = {...select({base,head,required:existingChecks},cwd),plan,timing}
  return summary(entry,publish(entry,folder))
}

function main([action,...args], cwd) {
  if (action==='record' && args.length===1) return record(JSON.parse(readFileSync(0,'utf8')),args[0],cwd)
  if (action==='replay' && args.length===1) return replay(JSON.parse(readFileSync(args[0],'utf8')),cwd)
  check(action==='compare' && args.length>=2,'expected_compare_base_head_or_replay_record')
  const [from,to,...rest] = args
  const options = {}
  for (let i=0;i<rest.length;i++) {
    const option = rest[i]
    if (['--final','--explicit-qa'].includes(option)) options[option]=true
    else {
      check(['--dev-check-log','--evidence'].includes(option) && rest[i+1],'invalid_shadow_option')
      options[option]=rest[++i]
    }
  }
  const resolve = ref => git(cwd,'rev-parse','--verify','--end-of-options',ref+'^{commit}')
  const head = resolve(to)
  const observed = options['--dev-check-log'] && devCheck(readFileSync(options['--dev-check-log'],'utf8'))
  const entry = select({base:git(cwd,'merge-base',resolve(from),head),head,
    required:[...new Set([...(options['--final'] ? existingChecks : []),...(observed?.existing ?? [])])],
    explicitQa:options['--explicit-qa']===true,phase:options['--final'] ? 'final' : 'fast'},cwd)
  entry.timing = {runs:observed?.runs ?? null}
  const folder = options['--evidence']
  check(!folder || existsSync(folder),'missing_evidence_folder')
  return {...summary(entry,folder ? publish(entry,realpathSync(folder)) : null),
    existing:entry.existing,reasons:entry.selection.reasons.slice(0,10),timing:entry.timing}
}

if (process.argv[1] && realpathSync(process.argv[1])===here) {
  try {
    const result = main(process.argv.slice(2),process.cwd())
    console.log(JSON.stringify(result))
    if (result.same===false) process.exitCode=1
  } catch(error) {
    console.error(/^[a-z_]+$/.test(error.message) ? error.message : 'shadow_qa_failed')
    process.exitCode=1
  }
}
