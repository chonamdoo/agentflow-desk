import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { procedureParts } from '../skill-eval-loop/qa-behavior-replay.mjs'
import { verifiedRelease } from '../skill-eval-loop/qa-behavior.mjs'
import { createPureMemo, runQa, summary } from './qa-run.mjs'
import { publish, select } from './qa-shadow.mjs'

const digest=value=>createHash('sha256').update(value).digest('hex')
const product='app/src/lease-store.mjs', guard='event.epoch < state.epoch'
const source=condition=>`export function apply(state, event) {
  if (${condition}) return state
  return { epoch: event.epoch, owner: event.owner, writes: state.writes + 1 }
}
`
const initial={epoch:2,owner:'a',writes:0}
let loads=0
const load=async root=>(await import(`${pathToFileURL(join(root,product)).href}?load=${++loads}`)).apply
const replayEvents=(apply,events)=>events.map(text=>JSON.parse(text)).reduce(apply,initial)
const staleFailures=(apply,events)=>{
  let state=initial
  const failures=[]
  for (const text of events) {
    const event=JSON.parse(text), next=apply(state,event)
    if (event.epoch<state.epoch && next!==state) failures.push({rule:'stale',kind:'stale_write'})
    if (event.epoch>=state.epoch && next.writes!==state.writes+1) failures.push({rule:'accept',kind:'lost_write'})
    state=next
  }
  return failures
}
const sequence=['{"epoch":3,"owner":"b"}','{"epoch":1,"owner":"stale"}','{"epoch":4,"owner":"c"}']

function explore({fresh}) {
  const failures=[], checks={stale:0,recovery:0}
  let states=0
  const visit=(epoch,trace)=>{
    states++
    checks.recovery++
    if (trace.length===2) return
    for (const next of [1,2,3]) {
      checks.stale++
      const path=[...trace,next]
      if (next<epoch && !fresh) failures.push({rule:'stale',kind:'reopened',trace:path})
      else visit(Math.max(epoch,next),path)
    }
  }
  visit(2,[])
  return {states,bounds:{depth:2,epochs:3},complete:true,checks,failures}
}

function handlersFor(cwd, home, calls={}) {
  const called=name=>{ calls[name]=(calls[name] ?? 0)+1 }
  const tools={node:process.version}
  const command='node --test lease-store.test.mjs'
  return {
    focused:{command,tools,probes:[{rules:['accept'],run:async()=>{
      called('focused')
      const apply=await load(cwd)
      return {checks:{accept:1},failures:staleFailures(apply,[sequence[0]])}
    }}]},
    pair:{command,tools,probes:[{rule:'stale',subjects:{store:async events=>{
      called('pair')
      const {owner,writes}=replayEvents(await load(cwd),events)
      return {owner,writes}
    }},positive:{input:[sequence[0]],expected:{owner:'b',writes:1}},
      negative:{input:[sequence[1]],expected:{owner:'a',writes:0}}}]},
    property:{command,tools,probes:[{rules:['stale','accept'],run:async()=>{
      called('property')
      return {checks:{stale:1,accept:2},failures:staleFailures(await load(cwd),sequence)}
    },shrink:()=>({events:sequence,replay:{seed:1,command,initial},maxMs:60_000,
      check:async events=>{
        const apply=await load(cwd)
        try { return staleFailures(apply,events) } catch { return [] }
      }})}]},
    mutation:{command,tools,probes:[{intended:[{rule:'stale',kind:'stale_write'}],source:cwd,
      create:root=>{
        called('mutation')
        const copy=mkdtempSync(join(home,'copy-'))
        mkdirSync(dirname(join(copy,product)),{recursive:true})
        cpSync(join(root,product),join(copy,product))
        return copy
      },
      digest:root=>digest(readFileSync(join(root,product))),
      mutate:copy=>writeFileSync(join(copy,product),readFileSync(join(copy,product),'utf8').replace(guard,'false')),
      restore:copy=>cpSync(join(cwd,product),join(copy,product)),
      run:async copy=>({checks:{stale:1},failures:staleFailures(await load(copy),[sequence[0],sequence[1]])}),
      dispose:copy=>rmSync(copy,{recursive:true,force:true})}]},
    model:{command,tools,probes:[{normal:{fresh:true},defect:{fresh:false},intended:[{rule:'stale',kind:'reopened'}],
      rules:{safety:['stale'],recovery:['recovery']},run:model=>{ called('model'); return explore(model) }}]}
  }
}

function setup(t) {
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-qa-run-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const cwd=join(home,'repo'), evidence=join(home,'evidence')
  for (const path of [cwd,evidence]) mkdirSync(path)
  const git=(...args)=>execFileSync('git',args,{cwd,env:{HOME:home,PATH:process.env.PATH},encoding:'utf8'}).trim()
  const commit=(path,content)=>{
    mkdirSync(dirname(join(cwd,path)),{recursive:true})
    writeFileSync(join(cwd,path),content)
    git('add','-A')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','change')
    return git('rev-parse','HEAD')
  }
  git('init','-q')
  const base=commit(product,source('event.epoch <= state.epoch'))
  const head=commit(product,source(guard))
  const calls={}
  const handlers=handlersFor(cwd,home,calls)
  const run=(record,options={})=>runQa({record,cwd,handlers,evidence,...options})
  return {home,cwd,evidence,git,commit,base,head,calls,handlers,run}
}

const ran=report=>report.counts.started+report.counts.shared
const read=(evidence,artifact)=>JSON.parse(readFileSync(join(evidence,artifact.path),'utf8'))

test('a selected plan runs every probe against the recorded head and references its evidence',async t=>{
  const {evidence,cwd,base,head,run}=setup(t)
  const record=select({base,head},cwd)
  assert.deepEqual(record.selection.extra,['focused','pair','property','mutation','model'])
  const stored=JSON.parse(readFileSync(publish(record,evidence).path,'utf8'))
  const report=await run(stored)
  assert.equal(report.verdict,'green',JSON.stringify(report.reasons))
  assert.deepEqual(report.reasons,[])
  assert.deepEqual(report.counts,{required:5,started:5,shared:0,passed:5,failed:0,blocked:0,missing:0})
  assert.equal(report.authoritative,false)
  assert.deepEqual([report.binding.head,report.binding.inputs,report.binding.policy,report.binding.environment],
    [head,record.inputs.sha256,record.policy,record.environment])
  assert.equal(report.binding.runner['qa-run.mjs'],digest(readFileSync(new URL('qa-run.mjs',import.meta.url))))
  for (const item of report.checks) {
    assert.equal(digest(readFileSync(join(evidence,item.artifact.path))),item.artifact.sha256)
    const saved=read(evidence,item.artifact)
    assert.deepEqual([saved.head,saved.fingerprint,saved.verdict,saved.executed>0],[head,item.fingerprint,'green',true])
  }
  assert.deepEqual(Object.keys(read(evidence,report.checks[3].artifact).results[0].reports),['normal','defect','pristine'])
  assert.equal(digest(readFileSync(report.evidence.path)),report.evidence.sha256)
  assert.equal(readFileSync(report.evidence.path,'utf8').includes('stale_write'),false)
  assert.equal(JSON.stringify(summary(report)).length<700,true)
})

test('a defective head fails, keeps the first failure, shrinks it and ignores a green self report',async t=>{
  const {evidence,cwd,base,commit,run}=setup(t)
  const head=commit(product,source('event.epoch === state.epoch - 9'))
  const report=await run(select({base,head},cwd),{session:{provider:'codex',live:false,selected:false,reported:'green'}})
  assert.equal(report.verdict,'request-changes')
  assert.deepEqual(report.selfReport,{verdict:'green',matches:false})
  assert.deepEqual(report.checks.map(({id,verdict})=>[id,verdict]),[['focused','green'],['pair','request-changes'],
    ['property','request-changes'],['mutation','request-changes'],['model','green']])
  const [,pair,property,mutation]=report.checks
  assert.equal(mutation.reason,'normal_failed')
  assert.equal(read(evidence,pair.artifact).results[0].failures.some(({kind})=>kind.startsWith('negative:')),true)
  assert.deepEqual(property.shrink,['complete'])
  const folder=join(evidence,dirname(property.artifact.path),read(evidence,property.artifact).results[0].shrink.folder)
  const [original,shrunk]=['original','shrunk'].map(name=>JSON.parse(readFileSync(join(folder,name+'.json'),'utf8')))
  assert.equal(original.events.length,3)
  assert.equal(shrunk.events.length,1)
  assert.equal(shrunk.confirmed,true)
  assert.equal(summary(report).failed.length,3)
  assert.equal(JSON.stringify(summary(report)).length<1600,true)
})

const probe=(handlers,id,change)=>({...handlers,[id]:{...handlers[id],probes:[{...handlers[id].probes[0],...change}]}})
const weak=[
  ['an omitted handler','missing_evidence:pair','request-changes',({pair:_,...rest})=>rest],
  ['a rule that ran zero times','failed:focused','request-changes',
    all=>probe(all,'focused',{run:()=>({checks:{accept:0},failures:[]})})],
  ['a handler that only claims green','unavailable:focused','blocked',
    all=>probe(all,'focused',{run:()=>({verdict:'green'})})],
  ['a crash','unavailable:property','blocked',all=>probe(all,'property',{run:()=>{ throw Error('tool missing') }})],
  ['a timeout','unavailable:property','blocked',all=>probe(all,'property',{timeoutMs:5,run:()=>new Promise(()=>{})})],
  ['a broken observer','unavailable:pair','blocked',all=>probe(all,'pair',{subjects:{store:()=>({})}})],
  ['a defect that survives','failed:mutation','request-changes',
    all=>probe(all,'mutation',{run:()=>({checks:{stale:1},failures:[]})})],
  ['a mutation that changes nothing','unavailable:mutation','blocked',all=>probe(all,'mutation',{mutate:()=>{}})],
  ['a claimed mutation verdict','unavailable:mutation','blocked',
    all=>({...all,mutation:{...all.mutation,probes:[{verdict:'green'}]}})],
  ['an incomplete model search','unavailable:model','blocked',
    all=>probe(all,'model',{run:model=>({...explore(model),complete:false})})],
  ['a bad model that passes','failed:model','request-changes',
    all=>probe(all,'model',{run:()=>explore({fresh:true})})],
  ['one blocked probe beside a passing one','unavailable:focused','blocked',
    all=>({...all,focused:{...all.focused,probes:[...all.focused.probes,{rules:['accept'],run:()=>{ throw Error('gone') }}]}})]
]
for (const [name,reason,verdict,change] of weak) test(`${name} is never green`,async t=>{
  const {cwd,base,head,handlers,run}=setup(t)
  const report=await run(select({base,head},cwd),{handlers:change(handlers)})
  assert.deepEqual([report.verdict,report.reasons],[verdict,[reason]])
  assert.equal(report.counts.passed,4)
})

test('stale, edited or foreign plans run nothing',async t=>{
  const {cwd,base,head,commit,calls,run}=setup(t)
  const record=select({base,head},cwd)
  const edited=structuredClone(record)
  edited.selection.extra=['focused']
  const oldPolicy=structuredClone(record)
  oldPolicy.policy['qa-scope.mjs']='0'.repeat(64)
  const cases=[[edited,'record_changed:selection'],[oldPolicy,'record_changed:policy'],
    [{...record,environment:{...record.environment,node:'v0'}},'environment_changed']]
  writeFileSync(join(cwd,'stray.txt'),'x')
  cases.push([record,'dirty_checkout'])
  for (const [plan,reason] of cases) {
    if (reason!=='dirty_checkout') rmSync(join(cwd,'stray.txt'),{force:true})
    else writeFileSync(join(cwd,'stray.txt'),'x')
    const report=await run(plan)
    assert.equal(report.verdict,'blocked')
    assert.equal(report.reasons.includes(reason),true,JSON.stringify(report.reasons))
    assert.equal(ran(report),0)
  }
  rmSync(join(cwd,'stray.txt'))
  commit('docs/note.md','later\n')
  const moved=await run(record)
  assert.deepEqual([moved.verdict,moved.reasons[0],ran(moved)],['blocked','other_head',0])
  assert.deepEqual(calls,{})
})

test('a checkout that changes during the run cannot pass',async t=>{
  const {cwd,base,head,handlers,run}=setup(t)
  const report=await run(select({base,head},cwd),{handlers:probe(handlers,'focused',{run:()=>{
    writeFileSync(join(cwd,'generated.txt'),'x')
    return {checks:{accept:1},failures:[]}
  }})})
  assert.deepEqual([report.verdict,report.reasons],['blocked',['checkout_changed']])
})

test('removing an empty untracked start subdirectory records checkout_changed without losing the report',async t=>{
  const {cwd,evidence,base,head,handlers,run}=setup(t)
  const subdir=join(cwd,'scratch-empty')
  mkdirSync(subdir)
  const report=await run(select({base,head},cwd),{cwd:subdir,handlers:probe(handlers,'focused',{run:()=>{
    rmSync(subdir,{recursive:true,force:true})
    return {checks:{accept:1},failures:[]}
  }})})
  assert.deepEqual([report.verdict,report.reasons,report.counts.passed],['blocked',['checkout_changed'],5])
  assert.equal(existsSync(report.evidence.path),true)
  assert.equal(digest(readFileSync(report.evidence.path)),report.evidence.sha256)
})

test('a working tree file altered under Git ident conversion is rejected as dirty_checkout',async t=>{
  const {cwd,base,head:_,git,commit,calls,run}=setup(t)
  writeFileSync(join(cwd,'.gitattributes'),'*.mjs ident\n')
  git('add','.gitattributes')
  const head=commit(product,source(guard)+'export const tag = "$Id$"\n')
  rmSync(join(cwd,product))
  git('checkout','--',product)
  writeFileSync(join(cwd,product),readFileSync(join(cwd,product),'utf8').replace(/\$Id[^$]*\$/,`$Id: ${'a'.repeat(40)} $`))
  assert.equal(git('status','--porcelain'),'')
  const report=await run(select({base,head},cwd))
  assert.deepEqual([report.verdict,report.reasons[0],ran(report),calls],['blocked','dirty_checkout',0,{}])
})

test('clean checkout with Git ident attribute and tracked symlink does not crash',async t=>{
  const {cwd,git,commit,run}=setup(t)
  writeFileSync(join(cwd,'.gitattributes'),'*.mjs ident\n')
  writeFileSync(join(cwd,'other.txt'),'plain\n')
  symlinkSync('other.txt',join(cwd,'alias.mjs'))
  git('add','.gitattributes','other.txt','alias.mjs')
  const base=commit(product,source(guard)+'export const tag = "$Id$"\nexport const n = 1\n')
  const head=commit(product,source(guard)+'export const tag = "$Id$"\nexport const n = 2\n')
  rmSync(join(cwd,product))
  git('checkout','--',product)
  const report=await run(select({base,head},cwd))
  assert.deepEqual([report.verdict,report.reasons],['green',[]])
})

test('a non-JSON-serializable probe failure detail is blocked without losing the report',async t=>{
  const {cwd,base,head,handlers,run}=setup(t)
  const report=await run(select({base,head},cwd),{handlers:probe(handlers,'focused',{run:()=>({
    checks:{accept:1},failures:[{rule:'accept',kind:'lost_write',detail:1n}]
  })})})
  assert.deepEqual([report.verdict,report.reasons],['blocked',['unavailable:focused']])
  assert.equal(existsSync(report.evidence.path),true)
})

const disguised={
  'a replaced target commit':['replaced_commit',({git,head,fixed})=>{ git('replace',head,fixed); git('reset','-q','--hard') }],
  'a replaced base commit':['replaced_commit',({git,head,base,fixed})=>{ git('reset','-q','--hard',head); git('replace',base,fixed) }],
  'a replaced target tree':['dirty_checkout',({git,head,fixed})=>{
    git('replace',`${head}^{tree}`,`${fixed}^{tree}`)
    git('reset','-q','--hard')
  }],
  'an edit hidden from the index':['dirty_checkout',({cwd,git})=>{
    git('update-index','--assume-unchanged',product)
    writeFileSync(join(cwd,product),source(guard))
  }]
}
for (const [name,[reason,disguise]] of Object.entries(disguised)) test(`${name} runs nothing`,async t=>{
  const fixture=setup(t), {cwd,evidence,base,head:fixed,git,commit,calls,run}=fixture
  const head=commit(product,source('event.epoch === state.epoch - 9'))
  disguise({cwd,git,base,head,fixed})
  assert.deepEqual([git('rev-parse','HEAD'),git('status','--porcelain')],[head,''])
  const report=await run(select({base,head},cwd))
  assert.deepEqual([report.verdict,report.reasons[0],ran(report),calls],['blocked',reason,0,{}])
  assert.deepEqual(readdirSync(evidence).filter(entry=>!entry.startsWith('qa-report-')),[])
})

test('a folder whose Git metadata points at another worktree is rejected',async t=>{
  const {home,cwd,evidence,base,head,git,calls,run}=setup(t)
  const other=join(home,'other')
  git('worktree','add','-q','--detach',other,head)
  const record=select({base,head},cwd)
  git('config','core.worktree',other)
  writeFileSync(join(cwd,product),source('false'))
  assert.deepEqual([git('rev-parse','HEAD'),git('status','--porcelain')],[head,''])
  await assert.rejects(run(record),/wrong_worktree/)
  assert.deepEqual([calls,readdirSync(evidence)],[{},[]])
})

const nest=({cwd})=>{
  writeFileSync(join(cwd,'.git/info/exclude'),'nested/\n')
  return join(cwd,'nested')
}
const misleading={
  'its own repository':({cwd,nested,git})=>{
    git('clone','-q',cwd,nested)
    writeFileSync(join(nested,'.git/info/exclude'),'nested/\n')
    git('-C',nested,'config','core.worktree',cwd)
  },
  'a linked worktree':({cwd,nested,head,git})=>{
    git('worktree','add','-q','--detach',nested,head)
    git('config','extensions.worktreeConfig','true')
    git('-C',nested,'config','--worktree','core.worktree',cwd)
  },
  'a Git file shared with the outer checkout':({cwd,nested,git})=>{
    cpSync(join(cwd,'app'),join(nested,'app'),{recursive:true})
    writeFileSync(join(nested,'.git'),`gitdir: ${join(cwd,'.git')}\n`)
    git('config','core.worktree',cwd)
  },
  'a bare Git directory':({cwd,nested,git})=>{
    git('clone','-q','--bare',cwd,nested)
    writeFileSync(join(nested,'info/exclude'),'nested/\n')
    git('-C',nested,'config','core.bare','false')
    git('-C',nested,'config','core.worktree',cwd)
    git('-C',nested,'read-tree','HEAD')
  }
}
for (const [name,prepare] of Object.entries(misleading)) test(`a nested folder with ${name} cannot borrow the outer checkout`,async t=>{
  const fixture=setup(t), {cwd,evidence,base,head,git,calls,run}=fixture
  const nested=nest(fixture), record=select({base,head},cwd)
  prepare({...fixture,nested})
  mkdirSync(dirname(join(nested,product)),{recursive:true})
  writeFileSync(join(nested,product),source('false'))
  for (const path of [nested,dirname(join(nested,product))]) {
    assert.deepEqual([git('-C',path,'rev-parse','--show-toplevel'),git('-C',path,'rev-parse','HEAD'),git('-C',path,'status','--porcelain')],
      [cwd,head,''])
    await assert.rejects(run(record,{cwd:path}),/wrong_worktree/)
  }
  assert.deepEqual([calls,readdirSync(evidence)],[{},[]])
})

test('subfolders, nested worktrees, clones and separate Git directories are judged by their own files',async t=>{
  const fixture=setup(t), {home,cwd,base,head,git,run}=fixture
  const nested=nest(fixture), record=select({base,head},cwd), folder=dirname(product)
  const inherited={GIT_DIR:join(cwd,'.git'),GIT_WORK_TREE:cwd,GIT_INDEX_FILE:join(cwd,'.git/index')}
  t.after(()=>{ for (const key of Object.keys(inherited)) delete process.env[key] })
  assert.equal((await run(record,{cwd:join(cwd,folder)})).verdict,'green')
  git('worktree','add','-q','--detach',join(nested,'linked'),head)
  git('clone','-q',cwd,join(nested,'clone'))
  git('clone','-q','--separate-git-dir',join(home,'separate'),cwd,join(nested,'separate'))
  for (const name of ['linked','clone','separate']) {
    const root=join(nested,name)
    for (const path of [root,join(root,folder)]) assert.equal((await run(record,{cwd:path})).verdict,'green',path)
    writeFileSync(join(root,product),source('false'))
    Object.assign(process.env,inherited)
    for (const path of [root,join(root,folder)]) {
      const report=await run(record,{cwd:path})
      assert.deepEqual([report.verdict,report.reasons[0],ran(report)],['blocked','dirty_checkout',0],path)
    }
    for (const key of Object.keys(inherited)) delete process.env[key]
  }
})

const diverted={
  'the worktree setting':({cwd,other,git})=>{
    git('config','core.worktree',other)
    writeFileSync(join(cwd,product),source('false'))
  },
  'the Git directory':({cwd,other})=>{
    rmSync(join(cwd,'.git'),{recursive:true})
    writeFileSync(join(cwd,'.git'),`gitdir: ${join(other,'.git')}\n`)
  }
}
for (const [name,divert] of Object.entries(diverted)) test(`a run that redirects ${name} cannot pass`,async t=>{
  const fixture=setup(t), {home,cwd,base,head,git,handlers,run}=fixture
  const other=join(home,'other')
  git('clone','-q',cwd,other)
  const report=await run(select({base,head},cwd),{handlers:probe(handlers,'model',{run:model=>{
    divert({...fixture,other})
    return explore(model)
  }})})
  assert.equal(git('status','--porcelain'),'')
  assert.deepEqual([report.verdict,report.reasons,report.counts.passed],['blocked',['checkout_changed'],5])
})

test('saved results keep structured observations and shorten only error text',async t=>{
  const {cwd,evidence,base,head,handlers,run}=setup(t)
  const long='x'.repeat(5000), note={text:long,writes:1}
  const observed=probe(handlers,'pair',{subjects:{store:events=>({detail:{writes:events.length,note}})},
    positive:{input:['a'],expected:{detail:{writes:1,note}}},negative:{input:[],expected:{detail:{writes:0,note}}}})
  const failures=[{rule:'accept',kind:'lost_write',detail:{writes:[0,1]}},{rule:'accept',kind:'lost_write',detail:long}]
  const changed=probe(probe(observed,'focused',{run:()=>({checks:{accept:1},failures})}),'property',{run:()=>{ throw Error(long) }})
  const record=select({base,head},cwd), report=await run(record,{handlers:changed})
  const saved=Object.fromEntries(report.checks.map(({id,artifact})=>[id,read(evidence,artifact).results[0]]))
  assert.deepEqual(saved.pair.observations.map(item=>item.observed.detail),[1,0,1].map(writes=>({writes,note})))
  assert.deepEqual(saved.focused.failures.map(item=>item.detail),[{writes:[0,1]},long.slice(0,500)])
  assert.equal(saved.property.detail,long.slice(0,500))
  const broken=await run(record,{handlers:probe(handlers,'pair',{subjects:{store:()=>{ throw Error(long) }}})})
  assert.equal(read(evidence,broken.checks[1].artifact).results[0].gaps[0].detail,long.slice(0,500))
  for (const item of [report,broken]) assert.equal(readFileSync(item.evidence.path,'utf8').includes('xxxx'),false)
})

test('existing, deferred, unresolved and empty selections stay visible and never pass',async t=>{
  const {cwd,base,head,commit,handlers,run}=setup(t)
  const existing=await run(select({base,head,required:['lint']},cwd))
  assert.deepEqual([existing.verdict,existing.reasons,existing.counts.passed],['blocked',['unavailable:lint'],5])
  const lint={...handlers.focused,probes:[{rules:['lint'],run:()=>({checks:{lint:1},failures:[]})}]}
  assert.equal((await run(select({base,head,required:['lint']},cwd),{handlers:{...handlers,lint}})).verdict,'green')
  const fast=await run(select({base,head,phase:'fast'},cwd))
  assert.deepEqual([fast.verdict,fast.reasons,fast.counts.passed],
    ['blocked',['deferred_to_final:mutation','deferred_to_final:model'],3])
  const docs=commit('docs/note.md','words\n')
  const plain=await run(select({base:head,head:docs},cwd))
  assert.deepEqual([plain.verdict,plain.reasons,ran(plain)],['blocked',['no_required_checks'],0])
  const unknown=commit('mystery.bin','words\n')
  const unresolved=await run(select({base:docs,head:unknown},cwd))
  assert.deepEqual([unresolved.verdict,unresolved.reasons.includes('selection_blocked')],['blocked',true])
})

const release=verifiedRelease('1.1.0').tree.sha256
const delivered=provider=>({provider,live:false,selected:true,delivered:procedureParts('1.1.0').join('\n\n'),
  loadedReceipt:[{slug:'qa',version:'1.1.0',source:'host_pre_turn_injection',sha256:release,pinnedRef:`qa@sha256:${release}`}]})

test('different providers, runIds, live jobs and mutating handlers never mix pending sessions while same-turn pure work reuses under exact key',async t=>{
  const {cwd,evidence,base,head,calls,handlers,run}=setup(t)
  const record=select({base,head,explicitQa:true},cwd)
  const reports=await Promise.all(['claude','codex','agy'].map(provider=>run(record,{session:delivered(provider)})))
  const outcome=({verdict,reasons,binding,checks})=>
    ({verdict,reasons,binding,checks:checks.map(({id,fingerprint,verdict:v,executed})=>({id,fingerprint,verdict:v,executed}))})
  for (const report of reports) {
    assert.equal(report.verdict,'green',JSON.stringify(report.reasons))
    assert.deepEqual(outcome(report),outcome(reports[0]))
  }
  assert.deepEqual(reports.map(({counts})=>[counts.started,counts.shared]),[[5,0],[5,0],[5,0]])
  assert.deepEqual([calls.focused,calls.mutation],[3,3])
  assert.equal(readdirSync(evidence).filter(name=>name.startsWith('qa-report-')).length,3)

  const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms))
  let pureCalls=0, mutCalls=0
  const pureHandlers={
    ...handlers,
    focused:{...handlers.focused,execution:{mode:'pure',isolation:'none',locks:[],cancellable:true,dedup:true},
      probes:[{rules:['accept'],run:async()=>{ pureCalls++; await sleep(40); return {checks:{accept:1},failures:[]} }}]},
    mutation:{...handlers.mutation,execution:{mode:'mutating',isolation:'isolated-copy',locks:[],cancellable:false,dedup:true},
      probes:[{...handlers.mutation.probes[0],run:async copy=>{ mutCalls++; await sleep(20); return handlers.mutation.probes[0].run(copy) }}]}
  }
  const sameTurn={...delivered('claude'),runId:'turn-same-1'}
  const [first,second]=await Promise.all([
    run(record,{handlers:pureHandlers,session:sameTurn}),
    run(record,{handlers:pureHandlers,session:sameTurn})
  ])
  assert.deepEqual([first.verdict,second.verdict],['green','green'])
  assert.equal(pureCalls,1)
  assert.equal(mutCalls,6)
  assert.deepEqual([first.counts.shared,second.counts.shared],[0,1])
  assert.equal(second.execution.duplicateChecksSuppressed,1)
  assert.notEqual(first.checks[0].artifact.path,second.checks[0].artifact.path)

  const afterTurn=await run(record,{handlers:pureHandlers,session:sameTurn})
  assert.equal(pureCalls,2)
  assert.equal(afterTurn.counts.shared,0)

  const [runA,runB]=await Promise.all([
    run(record,{handlers:pureHandlers,session:{...delivered('claude'),runId:'turn-a'}}),
    run(record,{handlers:pureHandlers,session:{...delivered('claude'),runId:'turn-b'}})
  ])
  assert.equal(pureCalls,4)
  assert.deepEqual([runA.counts.shared,runB.counts.shared],[0,0])

  const liveSession={...delivered('claude'),runId:'turn-live-1',live:true,
    turn:{provider:'claude',runId:'turn-live-1',head,phase:'done',isFinal:true,statusCode:null,reasonCode:null}}
  const [live1,live2]=await Promise.all([
    run(record,{handlers:pureHandlers,session:liveSession}),
    run(record,{handlers:pureHandlers,session:liveSession})
  ])
  assert.equal(pureCalls,6)
  assert.deepEqual([live1.counts.shared,live2.counts.shared],[0,0])

  const altEvidence=mkdtempSync(join(evidence,'..','ev-alt-'))
  const [ev1,ev2]=await Promise.all([
    run(record,{handlers:pureHandlers,session:{...delivered('claude'),runId:'turn-ev'}}),
    run(record,{handlers:pureHandlers,session:{...delivered('claude'),runId:'turn-ev'},evidence:altEvidence})
  ])
  assert.equal(pureCalls,8)
  assert.deepEqual([ev1.counts.shared,ev2.counts.shared],[0,0])

  const otherTools={...pureHandlers,focused:{...pureHandlers.focused,tools:{node:'another'}}}
  const [left,right]=await Promise.all([
    run(record,{handlers:pureHandlers,session:{...delivered('claude'),runId:'turn-tool'}}),
    run(record,{handlers:otherTools,session:{...delivered('claude'),runId:'turn-tool'}})
  ])
  assert.deepEqual([left.counts.shared,right.counts.shared],[0,0])
  assert.notEqual(left.checks[0].fingerprint,right.checks[0].fingerprint)
})

test('an explicit request needs trusted delivery while an inactive skill is fine for ordinary changes',async t=>{
  const {cwd,base,head,run}=setup(t)
  const explicit=select({base,head,explicitQa:true},cwd), ordinary=select({base,head},cwd)
  const absent=['qa_selection','qa_digest','qa_procedure']
  for (const session of [null,{provider:'agy',live:false,selected:false,reported:'green'}]) {
    const report=await run(explicit,{session})
    assert.deepEqual([report.verdict,report.reasons,report.counts.passed],['blocked',absent,5])
  }
  const partial={...delivered('codex'),delivered:procedureParts('1.1.0')[0]}
  assert.deepEqual((await run(explicit,{session:partial})).reasons,['qa_procedure'])
  const wrong=delivered('codex')
  wrong.loadedReceipt[0].sha256='0'.repeat(64)
  assert.deepEqual((await run(explicit,{session:wrong})).reasons,['qa_digest'])
  const inactive=await run(ordinary,{session:{provider:'claude',live:false,selected:false}})
  assert.equal(inactive.verdict,'green')
  assert.deepEqual(inactive.qa,{requested:false,provider:'claude',runId:null,live:false,turn:null,
    selection:true,digest:null,procedure:null})
  const {qa,verdict}=await run(ordinary)
  assert.deepEqual([qa.live,qa.turn,qa.runId,verdict],[null,null,null,'green'])
})

const live=(provider,head,change={})=>{
  const turn={provider,runId:`${provider}-run-1`,head,phase:'done',isFinal:true,statusCode:null,reasonCode:null}
  return {...delivered(provider),runId:turn.runId,live:true,reported:'green',
    turn:change===null ? undefined : {...turn,...change}}
}

for (const provider of ['claude','codex','agy']) test(`a live ${provider} run needs its own finished turn`,async t=>{
  const {cwd,evidence,base,head,run}=setup(t)
  const record=select({base,head,explicitQa:true},cwd)
  const other=provider==='claude' ? 'codex' : 'claude'
  const cases=[
    [{},[]],
    [null,['missing_turn']],
    [{phase:'failed',reasonCode:'empty_cli_response'},['failed_turn']],
    [{statusCode:500},['failed_turn']],
    [{phase:'streaming',isFinal:false},['incomplete_turn']],
    [{isFinal:'true'},['incomplete_turn']],
    [{runId:`${provider}-run-2`},['turn_other_run']],
    [{runId:undefined},['turn_other_run']],
    [{provider:other},['turn_other_provider']],
    [{head:base},['turn_other_head']],
    [{head:undefined},['turn_other_head']],
    [{head:base,phase:'failed'},['turn_other_head','failed_turn']]
  ]
  const reports=await Promise.all(cases.map(([change])=>run(record,{session:live(provider,head,change)})))
  for (const [index,[,reasons]] of cases.entries()) {
    const report=reports[index], green=reasons.length===0
    assert.deepEqual([report.verdict,report.reasons,report.counts.passed],[green ? 'green' : 'blocked',reasons,5])
    assert.deepEqual([report.qa.provider,report.qa.runId,report.qa.live,report.qa.turn],[provider,`${provider}-run-1`,true,green])
    assert.deepEqual(report.selfReport,{verdict:'green',matches:green})
  }
  const unbound=live(provider,head)
  delete unbound.runId
  delete unbound.turn.runId
  assert.deepEqual((await run(record,{session:unbound})).reasons,['turn_other_run'])
  const offline=await run(record,{session:{...live(provider,head,{phase:'failed'}),live:false}})
  assert.deepEqual([offline.verdict,offline.reasons,offline.qa.turn],['blocked',['failed_turn'],false])
  for (const name of readdirSync(evidence).filter(name=>name.startsWith('qa-report-'))) {
    const saved=readFileSync(join(evidence,name),'utf8')
    assert.equal(/empty_cli_response|isFinal|statusCode|streaming/.test(saved),false)
  }
})

test('a finished turn never replaces failed, missing or stale executions',async t=>{
  const {cwd,base,head,commit,calls,handlers,run}=setup(t)
  const record=select({base,head},cwd), session={...live('codex',head),selected:false}
  delete session.delivered
  delete session.loadedReceipt
  const {pair:_,...rest}=handlers
  const omitted=await run(record,{session,handlers:rest})
  assert.deepEqual([omitted.verdict,omitted.reasons,omitted.qa.turn],['request-changes',['missing_evidence:pair'],true])
  const failing=probe(handlers,'focused',{run:()=>({checks:{accept:1},failures:[{rule:'accept',kind:'lost_write'}]})})
  const mixed=await run(record,{session:{...session,turn:{...session.turn,head:base}},handlers:failing})
  assert.deepEqual([mixed.verdict,mixed.reasons],['request-changes',['turn_other_head','failed:focused']])
  const before={...calls}
  commit('docs/note.md','later\n')
  const moved=await run(record,{session})
  assert.deepEqual([moved.verdict,moved.reasons[0],ran(moved)],['blocked','other_head',0])
  assert.deepEqual(calls,before)
})

test('invalid handlers, sessions and evidence folders are rejected before execution',async t=>{
  const {cwd,evidence,base,head,calls,handlers,run}=setup(t)
  const record=select({base,head},cwd)
  for (const change of [{command:''},{tools:{}},{probes:[]},{probes:['npm test']}])
    await assert.rejects(run(record,{handlers:{...handlers,pair:{...handlers.pair,...change}}}),/invalid_handler:pair/)
  for (const session of [{provider:'other'},{provider:'codex',executions:[{check:'pair',exit:0}]},{provider:'codex',reported:'PASS'},
    {provider:'codex',live:true,turn:'done'},{provider:'codex',live:true,turn:[]},{provider:'codex',runId:'spoken reply'},{provider:'codex',runId:['run-1']},
    {provider:'codex',live:true,turn:{phase:'done',isFinal:true,content:'reply'}},
    {provider:'codex',live:true,turn:{phase:'done',isFinal:true,executions:[{check:'pair',exit:0}]}}])
    await assert.rejects(run(record,{session}),/invalid_session/)
  mkdirSync(join(cwd,'proof'))
  await assert.rejects(run(record,{evidence:join(cwd,'proof')}),/evidence_inside_checkout/)
  await assert.rejects(run({...record,mode:'final'}),/invalid_shadow_record/)
  for (const bad of [0,-1,5,1.5,'2',null]) await assert.rejects(run(record,{concurrency:bad}),/invalid_concurrency/)
  for (const badExec of [{mode:'other',isolation:'none'},{mode:'pure',isolation:'bad'},{mode:'pure',isolation:'none',extra:1},{mode:'pure',isolation:'none',locks:[1]}])
    await assert.rejects(run(record,{handlers:{...handlers,pair:{...handlers.pair,execution:badExec}}}),/invalid_handler:pair/)
  assert.deepEqual(calls,{})
  assert.equal(existsSync(evidence) && readdirSync(evidence).length,0)
})

test('bounded concurrency overlaps only isolated read-only probes, enforces locks, keeps order and supports cancellation',async t=>{
  const {cwd,base,head,handlers,run}=setup(t)
  const record=select({base,head},cwd)
  const sleep=(ms,signal)=>new Promise((resolve,reject)=>{
    const timer=setTimeout(resolve,ms)
    if (signal) signal.addEventListener('abort',()=>{ clearTimeout(timer); reject(new Error('aborted')) },{once:true})
  })
  let active=0, peak=0, mutationSawOther=false
  const timed=(delay,rule)=>async signal=>{
    active++
    if (active>peak) peak=active
    try { await sleep(delay,signal); return {checks:{[rule]:1},failures:[]} }
    finally { active-- }
  }
  const makeConcurrent=({locks=[]}={})=>({
    focused:{...handlers.focused,execution:{mode:'read-only',isolation:'per-scratch',locks,cancellable:true,dedup:false},
      probes:[{rules:['accept'],run:timed(50,'accept')}]},
    pair:{...handlers.pair,execution:{mode:'pure',isolation:'none',locks,cancellable:true,dedup:true},
      probes:[{...handlers.pair.probes[0],subjects:{store:async (events,signal)=>{
        active++
        if (active>peak) peak=active
        try { await sleep(25,signal); return await handlers.pair.probes[0].subjects.store(events) }
        finally { active-- }
      }}}]},
    property:{...handlers.property,execution:{mode:'read-only',isolation:'per-scratch',locks:[],cancellable:true,dedup:false},
      probes:[{rules:['stale'],run:timed(45,'stale')}]},
    mutation:{...handlers.mutation,execution:{mode:'mutating',isolation:'isolated-copy',locks:[],cancellable:false,dedup:false},
      probes:[{...handlers.mutation.probes[0],run:async copy=>{
        if (active>0) mutationSawOther=true
        return handlers.mutation.probes[0].run(copy)
      }}]},
    model:{...handlers.model,execution:{mode:'pure',isolation:'none',locks:[],cancellable:true,dedup:true},
      probes:[{...handlers.model.probes[0],run:async (model,signal)=>{
        active++
        if (active>peak) peak=active
        try { await sleep(20,signal); return handlers.model.probes[0].run(model) }
        finally { active-- }
      }}]}
  })

  const defaultRun=await run(record,{handlers:makeConcurrent()})
  assert.equal(defaultRun.verdict,'green',JSON.stringify(defaultRun.reasons))
  assert.deepEqual(defaultRun.checks.map(c=>c.id),['focused','pair','property','mutation','model'])
  assert.deepEqual([defaultRun.execution.concurrency,defaultRun.execution.mode,defaultRun.execution.maxOverlap],[2,'bounded',2])
  assert.ok(defaultRun.execution.overlappedChecks>=2)
  assert.equal(peak,2)
  assert.equal(mutationSawOther,false)

  peak=0
  const wide=await run(record,{handlers:makeConcurrent(),concurrency:4})
  assert.equal(wide.verdict,'green')
  assert.deepEqual(wide.checks.map(c=>c.id),['focused','pair','property','mutation','model'])
  assert.deepEqual([wide.execution.concurrency,wide.execution.maxOverlap,peak],[4,4,4])

  peak=0
  const serial=await run(record,{handlers:makeConcurrent(),concurrency:1})
  assert.equal(serial.verdict,'green')
  assert.deepEqual([serial.execution.concurrency,serial.execution.mode,serial.execution.maxOverlap,serial.execution.overlappedChecks,peak],[1,'serial',1,0,1])

  let lockActive=0, lockPeak=0
  const lockedHandlers=makeConcurrent({locks:['web-vitest']})
  lockedHandlers.focused.probes=[{rules:['accept'],run:async signal=>{
    lockActive++; if (lockActive>lockPeak) lockPeak=lockActive
    try { await sleep(40,signal); return {checks:{accept:1},failures:[]} } finally { lockActive-- }
  }}]
  lockedHandlers.pair.probes=[{...handlers.pair.probes[0],subjects:{store:async (events,signal)=>{
    lockActive++; if (lockActive>lockPeak) lockPeak=lockActive
    try { await sleep(20,signal); return await handlers.pair.probes[0].subjects.store(events) } finally { lockActive-- }
  }}}]
  const locked=await run(record,{handlers:lockedHandlers,concurrency:4})
  assert.equal(locked.verdict,'green')
  assert.equal(lockPeak,1)

  const controller=new AbortController()
  setTimeout(()=>controller.abort(),15)
  const cancelled=await run(record,{handlers:makeConcurrent(),concurrency:2,signal:controller.signal})
  assert.equal(cancelled.verdict,'blocked')
  assert.ok(cancelled.reasons.includes('run_cancelled'))
  assert.ok(cancelled.checks.some(c=>c.reason==='cancelled'))
})

test('stale or conflicting reported evidence cannot pass and observations are separated from model claims',async t=>{
  const {cwd,base,head,handlers,run}=setup(t)
  const record=select({base,head},cwd)
  for (const extra of [{head:'0'.repeat(40)},{build:'0'.repeat(40)},{verdict:'blocked'},{ok:false},{exit:1},{status:'failed'},{executed:0}]) {
    const report=await run(record,{handlers:probe(handlers,'focused',{run:()=>({checks:{accept:1},failures:[],...extra})})})
    assert.deepEqual([report.verdict,report.reasons],['blocked',['unavailable:focused']],JSON.stringify(extra))
    assert.equal(report.observations.verdict,'blocked')
  }
  const badTimeout=await run(record,{handlers:probe(handlers,'focused',{timeoutMs:0})})
  assert.deepEqual([badTimeout.verdict,badTimeout.reasons],['blocked',['unavailable:focused']])
  const claimedBad=await run(record,{session:{provider:'codex',live:false,selected:false,reported:'request-changes'}})
  assert.deepEqual([claimedBad.verdict,claimedBad.observations.source,claimedBad.observations.verdict],['green','observed','green'])
  assert.deepEqual(claimedBad.modelClaim,{source:'model_claim',verdict:'request-changes',matches:false,authoritative:false})
})

test('pure turn memo enforces exact key, skips live/errors and detects bypass observation conflicts',async()=>{
  const base='a'.repeat(40), head='b'.repeat(40), environment={node:process.version,platform:'darwin',arch:'arm64',git:'2'}
  const memo=createPureMemo({session:{provider:'claude',runId:'r1',live:false},base,head,environment,cwd:'/repo',evidence:'/ev'})
  let n=0
  const first=await memo.run({input:{k:1},tool:{v:'1'},isolation:'none'},async()=>({ok:true,n:++n}))
  const second=await memo.run({input:{k:1},tool:{v:'1'},isolation:'none'},async()=>({ok:true,n:++n}))
  const diffTool=await memo.run({input:{k:1},tool:{v:'2'},isolation:'none'},async()=>({ok:true,n:++n}))
  const diffIso=await memo.run({input:{k:1},tool:{v:'1'},isolation:'per-scratch'},async()=>({ok:true,n:++n}))
  assert.deepEqual([first.n,second.n,diffTool.n,diffIso.n],[1,1,2,3])
  assert.deepEqual(memo.stats(),{executions:3,reuses:1})
  await assert.rejects(memo.run({input:{k:1},tool:{v:'1'},isolation:'none',bypass:true,verifyMatch:true},async()=>({ok:false,n:99})),/conflicting_observation/)
  const afterEvict=await memo.run({input:{k:1},tool:{v:'1'},isolation:'none'},async()=>({ok:true,n:++n}))
  assert.equal(afterEvict.n,4)
  let errCount=0
  await assert.rejects(memo.run({input:{k:'err'},tool:{v:'1'},isolation:'none'},async()=>{ errCount++; throw new Error('boom') }),/boom/)
  const recovered=await memo.run({input:{k:'err'},tool:{v:'1'},isolation:'none'},async()=>({ok:true,n:++errCount}))
  assert.equal(recovered.n,2)
  const liveMemo=createPureMemo({session:{provider:'claude',runId:'r1',live:true},base,head,environment,cwd:'/repo',evidence:'/ev'})
  let liveCalls=0
  await liveMemo.run({input:{k:1},tool:{v:'1'},isolation:'none'},async()=>++liveCalls)
  await liveMemo.run({input:{k:1},tool:{v:'1'},isolation:'none'},async()=>++liveCalls)
  assert.deepEqual([liveCalls,liveMemo.stats().reuses],[2,0])
})
