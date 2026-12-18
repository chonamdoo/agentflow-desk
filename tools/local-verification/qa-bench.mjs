import { execFileSync, spawnSync } from 'node:child_process'
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { rollupQa } from '../skill-eval-loop/qa-behavior-metrics.mjs'
import { fixtureList, fixturePath, gitChanges, needsList, planQa } from './qa-scope.mjs'
import { buildRecord, existingChecks, fastChange, publish, recordFast } from './qa-shadow.mjs'

const here = fileURLToPath(import.meta.url)
const shadowScript = join(dirname(here),'qa-shadow.mjs')
const countFields = ['uncachedInputTokens','outputTokens','cacheReadTokens','cacheWriteTokens','modelCalls','checks']
const timeFields = ['firstFeedbackMs','waitMs','checkMs','reviewMs','endToEndMs']
const verdicts = new Set(['green','request-changes','blocked'])

export function quantile(values, q) {
  if (!Array.isArray(values) || !values.length) return null
  const sorted = [...values].sort((a,b) => a-b)
  const at = (sorted.length-1)*q
  const low = sorted[Math.floor(at)]
  return low+(sorted[Math.ceil(at)]-low)*(at%1)
}

export function stats(values) {
  if (!Array.isArray(values) || !values.length) return {count:0,min:null,p50:null,p95:null,max:null,mean:null}
  const sorted = [...values].sort((a,b) => a-b)
  const total = sorted.reduce((sum,value) => sum+value,0)
  return {
    count:sorted.length,
    min:sorted[0],
    p50:quantile(sorted,0.5),
    p95:quantile(sorted,0.95),
    max:sorted.at(-1),
    mean:total/sorted.length
  }
}

export function measureSelection({base,head,required=existingChecks,explicitQa=false,phase='final',folder=null,plan=null,timing=null}, cwd) {
  const started = performance.now()
  const changes = gitChanges(base,head,cwd)
  const fixtures = changes.some(needsList) ? fixtureList(base,cwd) : null
  const gitMs = performance.now()-started
  const classifyStart = performance.now()
  const planned = planQa({changes,required,explicitQa,phase,fixtures})
  const classifyMs = performance.now()-classifyStart
  const recordStart = performance.now()
  const record = buildRecord({base,head,required,explicitQa,phase},changes,fixtures,cwd,planned)
  const entry = plan!==null || timing!==null ? {...record,plan,timing} : record
  const evidence = folder ? publish(entry,realpathSync(folder)) : null
  const recordMs = performance.now()-recordStart
  const totalMs = performance.now()-started
  const paths = changes.flatMap(change => change.oldPath && change.oldPath!==change.path ? [change.oldPath,change.path] : [change.path])
  return {
    record:entry,
    evidence,
    telemetry:{
      fastPathEligible:changes.length>0 && changes.every(fastChange),
      paths,
      changeCount:changes.length,
      extra:planned.extra,
      blocked:planned.blocked,
      gitMs,
      classifyMs,
      recordMs,
      totalMs
    }
  }
}

export async function benchmarkPairs({pairs=30,warmup=2,thresholdMs=100,baseline,candidate}) {
  if (!Number.isInteger(pairs) || pairs<1) throw new RangeError('invalid_pairs')
  if (!Number.isInteger(warmup) || warmup<0) throw new RangeError('invalid_warmup')
  if (!Number.isFinite(thresholdMs) || thresholdMs<=0) throw new RangeError('invalid_threshold')
  if (typeof baseline!=='function' || typeof candidate!=='function') throw new TypeError('invalid_benchmark_callbacks')
  const time = async fn => {
    const start = performance.now()
    await fn()
    return performance.now()-start
  }
  for (let i=0;i<warmup;i++) {
    await time(baseline)
    await time(candidate)
  }
  const raw = []
  for (let i=0;i<pairs;i++) {
    let baseMs, candMs
    if (i%2===0) {
      baseMs = await time(baseline)
      candMs = await time(candidate)
    } else {
      candMs = await time(candidate)
      baseMs = await time(baseline)
    }
    raw.push([baseMs,candMs])
  }
  const baseStats = stats(raw.map(([b]) => b))
  const candStats = stats(raw.map(([,c]) => c))
  const deltaStats = stats(raw.map(([b,c]) => c-b))
  return {
    pairs,
    thresholdMs,
    baseline:baseStats,
    candidate:candStats,
    pairedDelta:deltaStats,
    withinThreshold:deltaStats.p95!==null && deltaStats.p95<=thresholdMs,
    raw
  }
}

export function buildTelemetryRun({id,kind,provider,model=null,live=false,verdict,metrics={},humanActions=null,task=null,build=null,input=null,tools=null,policy=null,loadedReceipt=null}) {
  if (typeof id!=='string' || !id) throw new TypeError('invalid_run_id')
  if (typeof kind!=='string' || !kind) throw new TypeError('invalid_kind')
  if (typeof provider!=='string' || !provider) throw new TypeError('invalid_provider')
  if (typeof live!=='boolean') throw new TypeError('invalid_live')
  if (!verdicts.has(verdict)) throw new TypeError('invalid_verdict')
  const cleaned = {}
  for (const field of countFields) {
    const val = metrics?.[field]
    if (Number.isSafeInteger(val) && val>=0) cleaned[field] = val
  }
  for (const field of timeFields) {
    const val = metrics?.[field]
    if (Number.isFinite(val) && val>=0) cleaned[field] = val
  }
  return {
    id,
    kind,
    provider,
    model,
    live,
    verdict,
    metrics:cleaned,
    humanActions:Array.isArray(humanActions) ? humanActions : null,
    ...(task!==null ? {task} : {}),
    ...(build!==null ? {build} : {}),
    ...(input!==null ? {input} : {}),
    ...(tools!==null ? {tools} : {}),
    ...(policy!==null ? {policy} : {}),
    ...(loadedReceipt!==null ? {loadedReceipt} : {})
  }
}

export function rollupTelemetry(pairs, declared) {
  return rollupQa(pairs,declared)
}

export function replayHistory({rev='HEAD',commits=200,thresholdMs=100,listFile=null}, cwd) {
  if (!Number.isInteger(commits) || commits<1 || commits>2000) throw new RangeError('invalid_commits')
  const given = listFile===null ? null : readFileSync(listFile,'utf8').split('\n').filter(Boolean)
  if (given && !given.every((path,index) => index===0 || given[index-1]<path)) throw new Error('invalid_fixture_list')
  const env = {PATH:process.env.PATH,HOME:process.env.HOME}
  const ids = execFileSync('git',['--no-replace-objects','rev-list','--first-parent','--max-count='+(commits+1),'--end-of-options',rev],
    {cwd,encoding:'utf8',env:{...env,GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',LC_ALL:'C'}}).split('\n').filter(Boolean)
  const scratch = mkdtempSync(join(tmpdir(),'af-bench-history-'))
  const rows = []
  try {
    for (let i=0;i+1<ids.length;i++) {
      const [head,base] = [ids[i],ids[i+1]]
      const started = performance.now()
      const res = spawnSync(process.execPath,[shadowScript,'record',scratch],
        {cwd,env,input:JSON.stringify({base,head,plan:null,timing:null}),encoding:'utf8',timeout:10000})
      const ms = performance.now()-started
      if (res.status!==0) { rows.push({head,ms,failed:true}); continue }
      const changes = gitChanges(base,head,cwd)
      const fixtures = given ? {paths:new Set(given),sha256:''} : fixtureList(base,cwd)
      const {extra,blocked} = planQa({changes,required:existingChecks,fixtures})
      const listed = fixtures?.paths ?? new Set()
      const touched = [...new Set(changes.flatMap(({oldPath,path}) => [oldPath,path]).filter(Boolean))]
        .filter(path => fixturePath(path) || listed.has(path))
      const trivia = touched.filter(path => spawnSync('git',['diff','--quiet','-w','--ignore-blank-lines',base,head,'--',path],{cwd,env}).status===0)
      rows.push({head,ms,extra,blocked,heavy:blocked || extra.some(id => id==='mutation' || id==='model'),
        fixtureTouched:touched.length>0,triviaOnly:touched.length>0 && trivia.length===touched.length})
    }
  } finally {
    rmSync(scratch,{recursive:true,force:true})
  }
  const done = rows.filter(row => !row.failed)
  const latency = stats(rows.map(row => row.ms))
  const worst = rows.reduce((top,row) => !top || row.ms>top.ms ? row : top,null)
  const selections = {}
  for (const row of done) {
    const key = row.blocked ? 'blocked' : row.extra.join(',') || 'none'
    selections[key] = (selections[key] ?? 0)+1
  }
  const heavySaving = done.length ? 1-done.filter(row => row.heavy).length/done.length : null
  const triviaOnly = done.filter(row => row.triviaOnly).length
  return {
    mode:'history',rev,commits:rows.length,failed:rows.length-done.length,fixtureSource:given ? 'file' : 'base',
    endToEndMs:latency,withinThreshold:latency.p95!==null && latency.p95<=thresholdMs,thresholdMs,
    worst:worst && {head:worst.head,ms:worst.ms},selections,heavySaving,
    fixtureTouches:done.filter(row => row.fixtureTouched).length,triviaOnlyFixtureTouches:triviaOnly,
    triggers:{lowSaving:heavySaving!==null && heavySaving<0.2,reopenTriviaOnly:triviaOnly>=5}
  }
}

function options(rest, known) {
  const found = {}
  for (let i=0;i<rest.length;i++) {
    const key = rest[i]?.replace(/^--/,'')
    if (!known.includes(key) || rest[i+1]===undefined) throw new Error('invalid_bench_option')
    found[key] = rest[++i]
  }
  return found
}

async function main([action,...args], cwd) {
  if (action==='history') {
    const {rev='HEAD',commits='200',threshold='100',list=null} = options(args,['rev','commits','threshold','list'])
    return replayHistory({rev,commits:Number(commits),thresholdMs:Number(threshold),listFile:list},cwd)
  }
  if (action!=='latency' || args.length<2) throw new Error('expected_latency_or_history')
  const [base,head,...rest] = args
  const chosen = options(rest,['pairs','evidence','threshold'])
  const pairs = Number(chosen.pairs ?? 30), folder = chosen.evidence ?? null, thresholdMs = Number(chosen.threshold ?? 100)
  if (folder && !existsSync(folder)) throw new Error('missing_evidence_folder')
  const sample = measureSelection({base,head,folder},cwd)
  const scratch = folder ? null : mkdtempSync(join(tmpdir(),'af-bench-'))
  const targetFolder = folder ? realpathSync(folder) : scratch
  let fastHits = 0, workerHits = 0
  try {
    const bench = await benchmarkPairs({
      pairs,
      thresholdMs,
      baseline:() => {},
      candidate:() => {
        const fast = recordFast({base,head,plan:null,timing:null},targetFolder,cwd)
        if (fast!==null) { fastHits++; return }
        workerHits++
        const res = spawnSync(process.execPath,['--max-old-space-size=256',shadowScript,'record',targetFolder],{
          cwd,
          env:{PATH:process.env.PATH,HOME:process.env.HOME},
          input:JSON.stringify({base,head,plan:null,timing:null}),
          encoding:'utf8',
          timeout:5000
        })
        if (res.status!==0) throw new Error('bench_worker_failed')
      }
    })
    const usedFast = fastHits>0 && workerHits===0
    return {
      mode:'local-benchmark',
      measurementKind:usedFast ? 'in-process-selection' : 'bounded-worker',
      fastPathEligible:usedFast,
      paths:sample.telemetry.paths,
      selection:{extra:sample.telemetry.extra,blocked:sample.telemetry.blocked},
      stageMs:{gitMs:sample.telemetry.gitMs,classifyMs:sample.telemetry.classifyMs,recordMs:sample.telemetry.recordMs,totalMs:sample.telemetry.totalMs},
      latency:bench
    }
  } finally {
    if (scratch) rmSync(scratch,{recursive:true,force:true})
  }
}

if (process.argv[1] && realpathSync(process.argv[1])===here) {
  try {
    console.log(JSON.stringify(await main(process.argv.slice(2),process.cwd())))
  } catch (error) {
    console.error(/^[a-z_]+$/.test(error?.message ?? '') ? error.message : 'bench_failed')
    process.exitCode = 1
  }
}
