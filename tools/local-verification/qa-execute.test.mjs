import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const source=fileURLToPath(new URL('../../',import.meta.url))
const scope='tools/local-verification/qa-scope.mjs', scopeTest='tools/local-verification/qa-scope.test.mjs'
const needed=['tools/local-verification','tools/skill-eval-loop/qa-behavior.mjs','tools/skill-eval-loop/qa-behavior-replay.mjs','skills/skills.lock.json']
const all=['focused','pair','property','mutation','model']
const digest=value=>createHash('sha256').update(value).digest('hex')

function setup(t) {
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-qa-execute-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const cwd=join(home,'repo'), evidence=join(home,'evidence')
  for (const path of [cwd,evidence]) mkdirSync(path)
  const env={HOME:home,PATH:process.env.PATH,TMPDIR:home}
  const git=(...args)=>execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  const save=()=>{
    git('add','-A')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','change')
    return git('rev-parse','HEAD')
  }
  const commit=(path,content)=>{
    mkdirSync(dirname(join(cwd,path)),{recursive:true})
    writeFileSync(join(cwd,path),content)
    return save()
  }
  for (const path of needed) cpSync(join(source,path),join(cwd,path),{recursive:true})
  writeFileSync(join(cwd,'README.md'),'first\n')
  git('init','-q')
  const base=save()
  const call=(args,extra={},from=cwd)=>spawnSync(process.execPath,[join(cwd,'tools/local-verification/qa-execute.mjs'),...args],
    {cwd:from,env:{...env,...extra},encoding:'utf8'})
  const args=(head,change={})=>['run',...Object.entries({base,head,evidence,provider:'claude',task:'task-1',...change}).flatMap(([key,value])=>['--'+key,value])]
  const run=(head,change,extra)=>{
    const out=call(args(head,change),extra)
    return {status:out.status,error:out.stderr.trim(),result:out.stdout ? JSON.parse(out.stdout) : null}
  }
  const edit=(path,from,to)=>{
    const text=readFileSync(join(cwd,path),'utf8')
    assert.equal(text.split(from).length,2)
    return commit(path,text.replace(from,()=>to))
  }
  return {home,cwd,evidence,git,commit,edit,base,args,call,run}
}
const probeFolders=evidence=>readdirSync(evidence).filter(name=>/^qa-(?:focused|pair|property|mutation|model)-/.test(name))

test('a receipt change requires the documented check command and all five local probes',t=>{
  const {cwd,commit,run}=setup(t)
  const guide='docs/qa/factory-readiness.md'
  const text=readFileSync(join(source,guide),'utf8')
  const broken=commit(guide,text.replace('git af-verify check "$PR_NUMBER" "$RUN_ID"','git af-verify check "$PR_NUMBER"'))
  const invalid=run(broken)
  assert.deepEqual([invalid.status,invalid.error],[2,'missing_receipt_example'])
  for (const file of ['verify.mjs','integrity.test.mjs']) {
    const path='tools/local-verification/'+file
    appendFileSync(join(cwd,path),'\n')
  }
  const {status,result}=run(commit(guide,text))
  assert.equal(status,0,JSON.stringify(result?.reasons))
  assert.deepEqual(result.coverage,[{target:'receipts',checks:all}])
  assert.deepEqual([result.metrics.started,result.metrics.passed,result.metrics.modelCalls],[5,5,0])
  assert.equal(result.authoritative,false)
})

test('a small document change starts no probe and still binds the checkout',t=>{
  const {evidence,commit,run}=setup(t)
  const {status,result}=run(commit('README.md','second\n'))
  assert.equal(status,0)
  assert.deepEqual([result.state,result.authoritative,result.selected,result.metrics.started,result.metrics.executed],['not_needed',false,[],0,0])
  assert.equal(result.requiredChecks.status,'not_executed_here')
  assert.deepEqual(probeFolders(evidence),[])
})

test('selection and coverage share their reads but replay checks the range independently',t=>{
  const {home,commit,run}=setup(t)
  const trace=join(home,'calls')
  const real=execFileSync('/usr/bin/which',['git'],{encoding:'utf8'}).trim()
  writeFileSync(join(home,'git'),'#!/bin/sh\nprintf "%s\\n" "$*" >> "$QA_TRACE"\nexec "$QA_GIT" "$@"\n',{mode:0o755})
  for (const [path,expected,lists] of [['README.md','not_needed',0],['app/src/lease-store.mjs','held',2]]) {
    writeFileSync(trace,'')
    const {result}=run(commit(path,'changed\n'),{},{PATH:home+':'+process.env.PATH,QA_GIT:real,QA_TRACE:trace})
    assert.equal(result.state,expected)
    const calls=readFileSync(trace,'utf8').trim().split('\n')
    assert.equal(calls.filter(line=>line.includes(' --find-renames=')).length,2)
    assert.equal(calls.filter(line=>line.includes(' --no-renames ')).length,1)
    assert.equal(calls.filter(line=>line.includes(' cat-file blob ') && line.endsWith(':tools/local-verification/fixture-sensitive-paths.txt')).length,lists)
    assert.deepEqual([result.metrics.modelCalls,result.metrics.tokens],[0,null])
  }
})

test('a covered risky change runs each selected check once and stores bound evidence',t=>{
  const {cwd,evidence,commit,run,base}=setup(t)
  commit(scope,readFileSync(join(cwd,scope),'utf8')+'\n')
  const head=commit(scopeTest,readFileSync(join(cwd,scopeTest),'utf8')+'\n')
  const {status,result}=run(head)
  assert.equal(status,0,JSON.stringify(result))
  assert.deepEqual([result.state,result.selected,result.targets,result.reasons],['passed',all,['qa-selection'],[]])
  assert.deepEqual([result.metrics.changes,result.metrics.started,result.metrics.passed,result.metrics.missing],[2,5,5,0])
  assert.ok(result.metrics.executed>16)
  assert.equal(probeFolders(evidence).length,5)
  assert.equal(digest(readFileSync(result.evidence.path)),result.evidence.sha256)
  const report=JSON.parse(readFileSync(result.report.path,'utf8'))
  assert.deepEqual([report.binding.base,report.binding.head,report.qa.runId],[base,head,'task-1'])
  for (const {artifact} of report.checks) assert.equal(digest(readFileSync(join(evidence,artifact.path))),artifact.sha256)
  assert.equal(readdirSync(evidence).some(name=>name.startsWith('work-')),false)
})

test('a defect in the selection code fails the probes',t=>{
  const {edit,run}=setup(t)
  const {status,result}=run(edit(scope,'{ blocked = true;','{ blocked = false;'))
  assert.equal(status,1)
  assert.equal(result.state,'held')
  for (const id of ['focused','property','mutation','model']) assert.ok(result.reasons.includes('failed:'+id),id)
})

test('a head that exempts its own selector is held',t=>{
  const {edit,run}=setup(t)
  const {status,result}=run(edit(scope,'policy:order}','policy:[]}'))
  assert.equal(status,1)
  assert.deepEqual([result.state,result.metrics.started],['held',0])
  assert.ok(result.reasons.includes('selector_weakened'))
})

test('a skipped test is not accepted as execution',t=>{
  const {cwd,commit,run}=setup(t)
  const text=readFileSync(join(cwd,scopeTest),'utf8')
  const {status,result}=run(commit(scopeTest,text+"\ntest('later',{skip:true},()=>{})\n"))
  assert.equal(status,1)
  assert.ok(result.reasons.includes('unavailable:focused'))
})

for (const [label,path,reason] of [
  ['product code','app/src/lease-store.mjs','uncovered:model:app/src/lease-store.mjs'],
  ['another verification tool','tools/local-verification/extra.mjs','uncovered:focused:tools/local-verification/extra.mjs'],
  ['an unclassified path','unknown.bin','selection_blocked']
]) test(`missing coverage for ${label} is held without starting a probe`,t=>{
  const {evidence,commit,run}=setup(t)
  const {status,result}=run(commit(path,'export const value = 1\n'))
  assert.equal(status,1)
  assert.equal(result.state,'held')
  const stored=JSON.parse(readFileSync(result.evidence.path,'utf8'))
  assert.ok(stored.reasons.includes(reason),JSON.stringify(stored.reasons))
  assert.deepEqual(probeFolders(evidence),[])
})

test('a dirty checkout, another head and an empty range are held',t=>{
  const {cwd,commit,run,base}=setup(t)
  const head=commit('README.md','second\n')
  assert.deepEqual([run(head,{base:head}).status,run(head,{base:head}).result.reasons.includes('selection_blocked')],[1,true])
  const last=commit('README.md','third\n')
  const other=run(head)
  assert.deepEqual([other.status,other.result.reasons.includes('other_head')],[1,true])
  appendFileSync(join(cwd,'README.md'),'local\n')
  const dirty=run(last,{base})
  assert.deepEqual([dirty.status,dirty.result.state,dirty.result.reasons.includes('dirty_checkout')],[1,'held',true])
})

test('invalid inputs are rejected before anything runs',t=>{
  const {home,cwd,evidence,commit,args,call,run,base}=setup(t)
  const head=commit('README.md','second\n'), marker=join(home,'pwned')
  for (const [change,reason] of [
    [{base:'HEAD~1'},'invalid_commit'],[{head:'0'.repeat(39)},'invalid_commit'],[{provider:'other'},'invalid_provider'],
    [{task:`$(touch ${marker})`},'invalid_task'],[{task:'--run'},'invalid_task'],[{evidence:'evidence'},'invalid_evidence_folder'],
    [{evidence:join(home,'absent')},'missing_evidence_folder'],[{evidence:join(cwd,'tools')},'evidence_inside_checkout'],
    [{base:head,head:base},'base_not_ancestor'],[{base:'a'.repeat(40)},'base_not_ancestor'],[{handlers:marker},'invalid_arguments']
  ]) {
    const out=run(head,change)
    assert.deepEqual([out.status,out.error,out.result],[2,reason,null])
  }
  assert.equal(call([]).status,2)
  assert.equal(call([...args(head).slice(0,-2),'--base',base]).stderr.trim(),'invalid_arguments')
  const outside=join(home,'other')
  mkdirSync(outside)
  execFileSync('git',['init','-q'],{cwd:outside,env:{HOME:home,PATH:process.env.PATH}})
  assert.equal(call(args(head),{},outside).stderr.trim(),'foreign_checkout')
  assert.equal(existsSync(marker),false)
  assert.deepEqual(readdirSync(evidence),[])
})

test('a supported file cannot borrow a missing probe from a different target',t=>{
  const {cwd,commit,run,evidence}=setup(t)
  const sidebar='app/apps/web/test/sidebar-project-group-layout.test.tsx'
  commit(sidebar,'test input')
  const path='tools/local-verification/qa-execute.mjs'
  const text=readFileSync(join(cwd,path),'utf8')
  const restricted=text.replace("checks:['focused','pair','mutation']","checks:['focused','pair']")
  assert.notEqual(text,restricted)
  const {status,result}=run(commit(path,restricted))
  assert.equal(status,1)
  assert.equal(result.state,'held')
  assert.ok(result.reasons.includes('uncovered:mutation:'+sidebar))
  assert.equal(result.metrics.started,0)
  assert.deepEqual(probeFolders(evidence),[])
})

test('importing a probe uses the parser without starting another CLI',t=>{
  const {cwd}=setup(t)
  const file=join(cwd,'tools/local-verification/qa-execute.mjs')
  const out=spawnSync(process.execPath,['--input-type=module','-e',
    "const {pathToFileURL}=await import('node:url'); await import(pathToFileURL(process.argv[1]).href+'?again');",file],
    {cwd,encoding:'utf8'})
  assert.deepEqual([out.status,out.stdout,out.stderr],[0,'',''])
})
