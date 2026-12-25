import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { rollupQa } from '../skill-eval-loop/qa-behavior-metrics.mjs'
import { benchmarkPairs, buildTelemetryRun, measureSelection, quantile, stats } from './qa-bench.mjs'

const cli = fileURLToPath(new URL('qa-bench.mjs',import.meta.url))

function repo(t) {
  const root = realpathSync(mkdtempSync(join(tmpdir(),'af-qa-bench-')))
  t.after(() => rmSync(root,{recursive:true,force:true}))
  const cwd = join(root,'repo'), evidence = join(root,'evidence')
  for (const dir of [cwd,evidence]) mkdirSync(dir)
  const env = {HOME:root,PATH:process.env.PATH}
  const git = (...args) => execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  git('init','-q')
  const commit = (path, content) => {
    mkdirSync(dirname(join(cwd,path)),{recursive:true})
    writeFileSync(join(cwd,path),content)
    git('add','-A')
    git('-c','user.name=t','-c','user.email=t@localhost','commit','-qm','step')
    return git('rev-parse','HEAD')
  }
  return {cwd,evidence,commit}
}

test('quantile and stats compute exact linear percentiles and handle empty input',() => {
  assert.equal(quantile([],0.5),null)
  assert.deepEqual(stats([]),{count:0,min:null,p50:null,p95:null,max:null,mean:null})
  const values = Array.from({length:30},(_,i) => i+1)
  const summary = stats(values)
  assert.equal(summary.count,30)
  assert.equal(summary.min,1)
  assert.equal(summary.max,30)
  assert.equal(summary.p50,15.5)
  assert.ok(Math.abs(summary.p95-28.55)<1e-9)
  assert.equal(summary.mean,15.5)
})

test('benchmarkPairs alternates execution order and checks p95 threshold',async () => {
  const order = []
  const result = await benchmarkPairs({
    pairs:6,
    warmup:1,
    thresholdMs:100,
    baseline:() => { order.push('B') },
    candidate:() => { order.push('C') }
  })
  assert.equal(result.pairs,6)
  assert.deepEqual(order,['B','C','B','C','C','B','B','C','C','B','B','C','C','B'])
  assert.equal(result.raw.length,6)
  assert.equal(result.withinThreshold,true)
  await assert.rejects(benchmarkPairs({pairs:0,baseline:() => {},candidate:() => {}}),/invalid_pairs/)
  await assert.rejects(benchmarkPairs({pairs:1,baseline:null,candidate:() => {}}),/invalid_benchmark_callbacks/)
})

test('measureSelection and bench CLI measure prose and UI copy latency under 100ms without mutating shadow id',t => {
  const {cwd,evidence,commit} = repo(t)
  const b1 = commit('README.md','첫 문장입니다.\n')
  const h1 = commit('README.md','수정된 문장입니다.\n')
  const first = measureSelection({base:b1,head:h1,folder:evidence},cwd)
  const second = measureSelection({base:b1,head:h1,folder:evidence},cwd)
  assert.equal(first.record.id,second.record.id)
  assert.equal(first.evidence.sha256,second.evidence.sha256)
  assert.deepEqual([first.telemetry.fastPathEligible,first.telemetry.extra,first.telemetry.blocked],[true,[],false])
  assert.ok(first.telemetry.totalMs>=0 && first.telemetry.gitMs>=0 && first.telemetry.classifyMs>=0)

  const b2 = commit('app/apps/web/src/index.css','.a { width: 4px }\n')
  const h2 = commit('app/apps/web/src/index.css','.a { width: 8px }\n')
  const copy = measureSelection({base:b2,head:h2,folder:evidence},cwd)
  assert.deepEqual([copy.telemetry.fastPathEligible,copy.telemetry.extra,copy.telemetry.blocked],[true,['focused'],false])

  const res = spawnSync(process.execPath,[cli,'latency',b1,h1,'--pairs','10','--evidence',evidence],{cwd,encoding:'utf8'})
  assert.equal(res.status,0,res.stderr)
  const parsed = JSON.parse(res.stdout)
  assert.equal(parsed.mode,'local-benchmark')
  assert.equal(parsed.measurementKind,'in-process-selection')
  assert.equal(parsed.fastPathEligible,true)
  assert.equal(parsed.latency.pairs,10)
  assert.equal(parsed.latency.withinThreshold,true)

  const copyRes = spawnSync(process.execPath,[cli,'latency',b2,h2,'--pairs','4','--evidence',evidence],{cwd,encoding:'utf8'})
  assert.equal(copyRes.status,0,copyRes.stderr)
  const copyParsed = JSON.parse(copyRes.stdout)
  assert.equal(copyParsed.measurementKind,'in-process-selection')
  assert.equal(copyParsed.fastPathEligible,true)

  const h2Logic = commit('app/apps/web/src/components/b.tsx','export function B(level: number) {\n  return level >= 1 ? <Button>확인</Button> : null\n}\n')
  const logicRes = spawnSync(process.execPath,[cli,'latency',h2,h2Logic,'--pairs','2'],{cwd,encoding:'utf8'})
  assert.equal(logicRes.status,0,logicRes.stderr)
  const logicParsed = JSON.parse(logicRes.stdout)
  assert.deepEqual([logicParsed.measurementKind,logicParsed.fastPathEligible,logicParsed.selection.blocked],['bounded-worker',false,true])

  const h1Dir = commit('README.md','$ npm test\n')
  const dirRes = spawnSync(process.execPath,[cli,'latency',h2Logic,h1Dir,'--pairs','2'],{cwd,encoding:'utf8'})
  assert.equal(dirRes.status,0,dirRes.stderr)
  const dirParsed = JSON.parse(dirRes.stdout)
  assert.equal(dirParsed.measurementKind,'in-process-selection')
  assert.equal(dirParsed.fastPathEligible,true)

  const b3 = commit('AGENTS.md','규칙 1\n')
  const h3 = commit('AGENTS.md','규칙 2\n')
  const workerRes = spawnSync(process.execPath,[cli,'latency',b3,h3,'--pairs','2'],{cwd,encoding:'utf8'})
  assert.equal(workerRes.status,0,workerRes.stderr)
  const workerParsed = JSON.parse(workerRes.stdout)
  assert.equal(workerParsed.measurementKind,'bounded-worker')
  assert.equal(workerParsed.fastPathEligible,false)
})

test('history replay measures whole processes per commit and reports savings, fixture touches and both triggers',t => {
  const {cwd,commit} = repo(t)
  const mock = 'app/apps/web/src/lib/api/mock/world.ts'
  commit('tools/local-verification/fixture-sensitive-paths.txt','')
  commit(mock,'export const a = 1\n')
  commit('README.md','a\n')
  commit('app/apps/web/src/index.css','.a { width: 1px }\n')
  commit(mock,'export const a  = 1\n')
  commit('server-rs/crates/af-desk-server/src/lease.rs','fn a() {}\n')
  commit('AGENTS.md','rule\n')
  const res = spawnSync(process.execPath,[cli,'history','--commits','5'],{cwd,encoding:'utf8'})
  assert.equal(res.status,0,res.stderr)
  const shown = JSON.parse(res.stdout)
  assert.deepEqual([shown.mode,shown.commits,shown.failed,shown.endToEndMs.count],['history',5,0,5])
  assert.deepEqual(shown.selections,{'none':1,'focused':1,'focused,pair,mutation':1,'focused,pair,property,mutation,model':2})
  assert.equal(shown.heavySaving,0.4)
  assert.deepEqual([shown.fixtureTouches,shown.triviaOnlyFixtureTouches],[1,1])
  assert.deepEqual(shown.triggers,{lowSaving:false,reopenTriviaOnly:false})
  assert.match(shown.worst.head,/^[0-9a-f]{40}$/)
  for (const args of [['history','--commits','0'],['history','--unknown','1'],['other']])
    assert.equal(spawnSync(process.execPath,[cli,...args],{cwd,encoding:'utf8'}).status,1,args.join(' '))
})

test('telemetry builder preserves unknown humanActions and never fabricates redirect savings',() => {
  const makePair = (index, baseTok, candTok, baseMs, candMs, candActions) => ({
    baseline:buildTelemetryRun({
      id:`b-${index}`,kind:'simple',provider:'claude',model:'opus',live:false,verdict:'green',
      task:'t-'+index,build:'a'.repeat(40),input:'in-'+index,tools:'node-26',policy:'v1',
      humanActions:['redirect'],
      metrics:{uncachedInputTokens:baseTok,outputTokens:100,firstFeedbackMs:baseMs,endToEndMs:baseMs*2,modelCalls:2,checks:3}
    }),
    candidate:buildTelemetryRun({
      id:`c-${index}`,kind:'simple',provider:'claude',model:'opus',live:false,verdict:'green',
      task:'t-'+index,build:'a'.repeat(40),input:'in-'+index,tools:'node-26',policy:'v1',
      ...(candActions!==undefined ? {humanActions:candActions} : {}),
      metrics:{uncachedInputTokens:candTok,outputTokens:100,firstFeedbackMs:candMs,endToEndMs:candMs*2,modelCalls:2,checks:3}
    })
  })
  const few = rollupQa([makePair(0,1000,800,400,200,[])])
  assert.equal(few[0].metrics.uncachedInputTokens.withheld,'few_pairs')
  assert.equal(few[0].metrics.uncachedInputTokens.saving,null)

  const thirty = Array.from({length:30},(_,i) => makePair(i,1000,750,400,300,[]))
  const rolled = rollupQa(thirty)
  assert.equal(rolled.length,1)
  assert.equal(rolled[0].pairs,30)
  assert.equal(rolled[0].metrics.uncachedInputTokens.withheld,null)
  assert.ok(Math.abs(rolled[0].metrics.uncachedInputTokens.saving-0.25)<1e-9)
  assert.ok(Math.abs(rolled[0].metrics.firstFeedbackMs.saving-0.25)<1e-9)
  assert.equal(rolled[0].metrics.redirects.saving,1)

  const omitted = Array.from({length:30},(_,i) => makePair(i,1000,750,400,300,undefined))
  const rolledOmitted = rollupQa(omitted)
  assert.equal(rolledOmitted[0].metrics.redirects.unknown.candidate,30)
  assert.equal(rolledOmitted[0].metrics.redirects.saving,null)
  assert.equal(rolledOmitted[0].metrics.redirects.withheld,'incomplete')

  const absent = buildTelemetryRun({
    id:'x-1',kind:'simple',provider:'codex',model:'m',live:false,verdict:'green',
    metrics:{uncachedInputTokens:null,firstFeedbackMs:-1,endToEndMs:120}
  })
  assert.deepEqual(absent.metrics,{endToEndMs:120})
  assert.equal(absent.humanActions,null)
})
