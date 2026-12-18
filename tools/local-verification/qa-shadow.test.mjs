import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { devCheck, existingChecks, publish, record as keep, recordFast, replay, select, summary } from './qa-shadow.mjs'
import { listPath, ruleTableHash } from './qa-scope.mjs'

const command=fileURLToPath(new URL('qa-shadow.mjs',import.meta.url))
const digest=value=>createHash('sha256').update(value).digest('hex')
const marker='UNIQUE_PATCH_CONTENT'

function setup(t) {
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-shadow-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const cwd=join(home,'repo'), evidence=join(home,'evidence')
  for (const path of [cwd,evidence]) mkdirSync(path)
  const env={HOME:home,PATH:process.env.PATH}
  const git=(...args)=>execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  const commit=(path,content)=>{
    mkdirSync(join(cwd,path,'..'),{recursive:true})
    writeFileSync(join(cwd,path),content)
    git('add','-A')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','change')
    return git('rev-parse','HEAD')
  }
  git('init','-q')
  const access='server-rs/crates/af-desk-server/src/permission.rs'
  commit('docs/note.md','first line\n')
  const base=commit(access,'fn allow(level: u8) -> bool { level > 2 }\n')
  const head=commit(access,`fn allow(level: u8) -> bool { level >= 2 }\nconst NOTE: &str = "${marker}";\n`)
  const docs=commit('docs/note.md','first sentence\n')
  const run=(args,extra={})=>spawnSync(process.execPath,[command,...args],{cwd,env:{...env,...extra},encoding:'utf8'})
  const accept=(...args)=>{
    const result=run(args)
    assert.equal(result.status,0,result.stderr)
    return JSON.parse(result.stdout)
  }
  return {home,cwd,evidence,git,base,head,docs,run,accept}
}

test('a record keeps every existing check, never claims a verdict and never holds patch text',t=>{
  const {cwd,evidence,base,head}=setup(t)
  const record=select({base,head,required:existingChecks},cwd)
  assert.deepEqual(record.existing,existingChecks)
  assert.deepEqual(record.selection.dropped,[])
  assert.equal(record.selection.extra.includes('pair'),true)
  assert.deepEqual([record.mode,record.authoritative,record.purpose],['shadow',false,'final-comparison'])
  for (const field of ['ready','verdict','passed','regressions','receipt']) assert.equal(field in record,false)
  assert.deepEqual(record.policy,Object.fromEntries(['qa-scope.mjs','qa-shadow.mjs']
    .map(file=>[file,digest(readFileSync(new URL(file,import.meta.url)))])))
  const proof=publish(record,evidence)
  const text=readFileSync(proof.path,'utf8')
  assert.equal(digest(text),proof.sha256)
  assert.equal(statSync(proof.path).mode & 0o077,0)
  assert.equal(text.includes(marker),false)
  assert.equal(JSON.stringify(summary(record,proof)).length<1024,true)
})

test('the in-process recorder and the command write the same record',t=>{
  const {cwd,evidence,base,head,run}=setup(t)
  const request={base,head,plan:{pr:7},timing:{wait_ms:null,run_ms:null}}
  const shown=keep(request,evidence,cwd)
  const result=spawnSync(process.execPath,[command,'record',evidence],{cwd,input:JSON.stringify(request),encoding:'utf8'})
  assert.deepEqual([result.status,JSON.parse(result.stdout)],[0,shown],result.stderr)
  assert.equal(readdirSync(evidence).length,1)
  const entry=JSON.parse(readFileSync(shown.evidence.path,'utf8'))
  const {environment,policy,existing}=select({base,head,required:existingChecks},cwd)
  assert.deepEqual([entry.environment,entry.policy,entry.existing,entry.plan],[environment,policy,existing,request.plan])
  assert.equal(run(['replay',shown.evidence.path]).status,0)
  assert.throws(()=>keep({...request,head:'HEAD'},evidence,cwd),/^Error: invalid_shadow_request$/)
  assert.equal(readdirSync(evidence).length,1)
})

test('the same commits give one selection to claude, codex and agy',t=>{
  const {home,evidence,base,head,run}=setup(t)
  const sessions=[{CLAUDECODE:'1',CLAUDE_CODE_SESSION_ID:'a'},{CODEX_THREAD_ID:'b'},{AGY_SESSION:'c',GIT_DIR:join(home,'none')}]
  const results=sessions.map(extra=>run(['compare',base,head,'--final','--evidence',evidence],extra))
  for (const result of results) assert.equal(result.status,0,result.stderr)
  assert.equal(new Set(results.map(result=>result.stdout)).size,1)
  assert.equal(readdirSync(evidence).length,1)
  const {path}=JSON.parse(results[0].stdout).evidence
  const replays=sessions.map(extra=>run(['replay',path],extra))
  for (const result of replays) assert.deepEqual([result.status,JSON.parse(result.stdout).same],[0,true],result.stderr)
  assert.equal(new Set(replays.map(result=>result.stdout)).size,1)
})

test('replay reports any altered identifier, rule or selection',t=>{
  const {cwd,evidence,base,head,docs,run}=setup(t)
  const record=select({base,head,required:existingChecks},cwd)
  assert.equal(replay(record,cwd).same,true)
  for (const [field,value] of [['head',docs],['existing',['lint']],['explicitQa',true],['phase','fast'],['id','0'.repeat(64)],
    ['authoritative',true],['inputs',{...record.inputs,sha256:'0'.repeat(64)}],['policy',{...record.policy,'qa-scope.mjs':'0'.repeat(64)}],
    ['selection',{...record.selection,extra:[]}]]) {
    const path=join(evidence,'altered.json')
    writeFileSync(path,JSON.stringify({...record,[field]:value}))
    const result=run(['replay',path])
    assert.deepEqual([result.status,JSON.parse(result.stdout).same],[1,false],field)
  }
  const moved=replay({...record,environment:{node:'other'}},cwd)
  assert.deepEqual([moved.same,moved.sameEnvironment],[true,false])
})

test('local feedback stays separate, writes nothing by default and reports measured runs only',t=>{
  const {home,evidence,base,head,docs,git,accept}=setup(t)
  const local=accept('compare',base,head)
  assert.deepEqual([local.purpose,local.existing,local.evidence,local.timing],['local-feedback',[],null,{runs:null}])
  assert.notEqual(local.id,accept('compare',base,head,'--final').id)
  assert.equal(git('status','--porcelain'),'')
  assert.deepEqual(readdirSync(evidence),[])
  assert.deepEqual(accept('compare',head,docs).extra,[])
  assert.equal(accept('compare',head,docs,'--explicit-qa').extra.includes('focused'),true)
  const log=join(home,'dev-check.log')
  writeFileSync(log,['build output '+marker,'{broken',
    JSON.stringify({event:'af-dev-check-plan',tasks:['web','server']}),
    JSON.stringify({event:'af-dev-check',task:'web',cached:false,exit:0,wait_s:555.535,run_s:146.379,extra:marker}),
    JSON.stringify({event:'af-dev-check',task:'server',exit:75,wait_s:12})].join('\n'))
  const timed=accept('compare',base,head,'--dev-check-log',log)
  assert.deepEqual(timed.existing,['web','server'])
  assert.deepEqual(timed.timing.runs,[{task:'web',exit:0,cached:false,wait_s:555.535,run_s:146.379},
    {task:'server',exit:75,cached:false,wait_s:12,run_s:null}])
  assert.equal(JSON.stringify(timed).includes(marker),false)
  assert.deepEqual(devCheck('no events'),{existing:[],runs:[]})
})

test('a final comparison keeps every existing check whatever the log holds',t=>{
  const {home,evidence,base,head,accept}=setup(t)
  const log=join(home,'dev-check.log')
  const plan=tasks=>JSON.stringify({event:'af-dev-check-plan',tasks})
  const ran=(task,run_s)=>JSON.stringify({event:'af-dev-check',task,exit:0,wait_s:0,run_s})
  const final=(...lines)=>{
    writeFileSync(log,lines.join('\n'))
    return accept('compare',base,head,'--final','--dev-check-log',log,'--evidence',evidence)
  }
  for (const lines of [[],['no events'],[plan([])],[plan('broken')]]) {
    const result=final(...lines)
    assert.deepEqual([result.existing,result.dropped,result.timing.runs],[existingChecks,[],[]])
    assert.deepEqual(JSON.parse(readFileSync(result.evidence.path,'utf8')).existing,existingChecks)
  }
  assert.deepEqual(final(plan(['web','lint']),ran('web',3)).existing,[...existingChecks,'web'])
})

test('replaced or grafted history cannot hide a change',t=>{
  const {cwd,base,head,git,accept}=setup(t)
  const expected=accept('compare',base,head,'--final')
  assert.equal(expected.extra.includes('pair'),true)
  const forge=(...args)=>git('-c','user.name=Test','-c','user.email=test@example.invalid','commit-tree',head+'^{tree}',...args)
  const root=forge('-m','root')
  const later=forge('-p',head,'-m','later')
  git('replace',head,root)
  git('replace',base,later)
  assert.equal(git('merge-base',base,head),head)
  assert.equal(git('--no-replace-objects','merge-base',base,head),base)
  assert.deepEqual(accept('compare',base,head,'--final'),expected)
  git('replace','-d',base,head)
  assert.equal(git('merge-base',base,head),base)
  writeFileSync(join(cwd,'.git/info/grafts'),head+'\n'+base+' '+head+'\n')
  assert.equal(git('merge-base',base,head),head)
  assert.deepEqual(accept('compare',base,head,'--final'),expected)
})

test('only runs after the last plan are measured',()=>{
  const plan=JSON.stringify({event:'af-dev-check-plan',tasks:['web']})
  const ran=run_s=>JSON.stringify({event:'af-dev-check',task:'web',exit:0,wait_s:0,run_s})
  const seconds=(...lines)=>devCheck(lines.join('\n')).runs.map(run=>run.run_s)
  assert.deepEqual(devCheck([plan,ran(100),plan].join('\n')),{existing:['web'],runs:[]})
  assert.deepEqual(seconds(plan,ran(100),plan,ran(5)),[5])
  assert.deepEqual(seconds(ran(1),ran(2)),[1,2])
})

test('too many changed files are recorded as unsettled',t=>{
  const {cwd,evidence,head,git}=setup(t)
  for (let i=0;i<2001;i++) writeFileSync(join(cwd,'docs','n'+i+'.md'),'a\n')
  git('add','-A')
  git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','change')
  const shown=keep({base:head,head:git('rev-parse','HEAD'),plan:null,timing:null},evidence,cwd)
  assert.deepEqual([shown.blocked,shown.dropped,shown.authoritative],[true,[],false])
  const record=JSON.parse(readFileSync(shown.evidence.path,'utf8'))
  assert.deepEqual([record.existing,record.selection.reasons],[existingChecks,['oversized-changes']])
  assert.equal(replay(record,cwd).same,true)
})

test('replay pins the changed paths, statuses, modes, rule table and trusted fixture list',t=>{
  const {cwd,evidence,docs,run}=setup(t)
  const screen='app/apps/web/src/components/table.tsx'
  const write=(path,content)=>{
    mkdirSync(join(cwd,path,'..'),{recursive:true})
    writeFileSync(join(cwd,path),content)
  }
  const git=(...args)=>execFileSync('git',args,{cwd,encoding:'utf8'}).trim()
  const commit=()=>{
    git('add','-A')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','change')
    return git('rev-parse','HEAD')
  }
  write(listPath,screen+'\n')
  write(screen,'export const a = 1\n')
  const base=commit()
  write(screen,'export const a = 2\n')
  const head=commit()
  const record=select({base,head,required:existingChecks},cwd)
  assert.equal(record.rules,ruleTableHash)
  assert.equal(record.fixtures,digest(screen+'\n'))
  assert.equal(record.selection.extra.includes('mutation'),true)
  assert.equal(select({base:docs,head:base},cwd).fixtures,null)
  assert.equal(replay(record,cwd).same,true)
  for (const [field,value] of [['rules','0'.repeat(64)],['fixtures',null],['inputs',{...record.inputs,changes:2}]]) {
    const path=join(evidence,'altered.json')
    writeFileSync(path,JSON.stringify({...record,[field]:value}))
    const result=run(['replay',path])
    assert.deepEqual([result.status,JSON.parse(result.stdout).same,JSON.parse(result.stdout).changed.includes(field)],[1,false,true],field)
  }
})

test('the in-process fast path records only plain documents and copy and leaves the rest to the worker',t=>{
  const {cwd,evidence,base,head,docs,git}=setup(t)
  const commit=(path,content,mode)=>{
    mkdirSync(join(cwd,path,'..'),{recursive:true})
    writeFileSync(join(cwd,path),content,mode ? {mode} : undefined)
    git('add','-A')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','change')
    return git('rev-parse','HEAD')
  }
  const fast=recordFast({base:head,head:docs,plan:{task:'doc'},timing:null},evidence,cwd)
  const stored=JSON.parse(readFileSync(fast.evidence.path,'utf8'))
  assert.deepEqual([fast.mode,fast.authoritative,fast.extra,fast.blocked,stored.plan],['shadow',false,[],false,{task:'doc'}])
  assert.equal(fast.id,keep({base:head,head:docs,plan:{task:'doc'},timing:null},evidence,cwd).id)
  const css=commit('app/apps/web/src/index.css','.a { width: 4px }\n')
  const wider=commit('app/apps/web/src/index.css','.a { width: 8px }\n')
  assert.deepEqual(recordFast({base:css,head:wider,plan:null,timing:null},evidence,cwd).extra,['focused'])
  const screen=commit('app/apps/web/src/components/a.tsx','export const a = 1\n')
  const policy=commit('AGENTS.md','규칙 1\n')
  const executable=commit('docs/run.md','a\n',0o755)
  for (const [from,to] of [[base,head],[wider,screen],[screen,policy],[policy,executable]])
    assert.equal(recordFast({base:from,head:to,plan:null,timing:null},evidence,cwd),null)
  assert.equal(recordFast({base:'f'.repeat(40),head:docs,plan:null,timing:null},evidence,cwd),null)
  const stopped=new AbortController()
  stopped.abort()
  assert.throws(()=>recordFast({base:head,head:docs,plan:null,timing:null},evidence,cwd,{signal:stopped.signal}),/^Error: shadow_interrupted$/)
  assert.throws(()=>recordFast({base:'HEAD',head:docs,plan:null,timing:null},evidence,cwd),/^Error: invalid_shadow_request$/)
})

test('bad targets and forged records are refused instead of reported',t=>{
  const {cwd,evidence,base,head,run}=setup(t)
  for (const args of [[],['compare',base],['compare',base,'missing'],['compare',base,'--output=x'],['compare',base,head,'--unknown'],
    ['compare',base,head,'--evidence'],['compare',base,head,'--evidence',join(evidence,'missing')],['replay',join(evidence,'missing')],
    ['record'],['record',evidence]]) {
    const result=run(args)
    assert.deepEqual([result.status,result.stdout],[1,''],args.join(' '))
    assert.match(result.stderr,/^[a-z_]+\n$/)
  }
  for (const change of [{base:'HEAD'},{head:head.slice(1)},{required:['a\nb']},{required:'lint'},{explicitQa:'yes'},{phase:'done'}])
    assert.throws(()=>select({base,head,required:existingChecks,...change},cwd),/^Error: invalid_shadow_request$/)
  const record=select({base,head},cwd)
  for (const change of [{mode:'verify'},{authoritative:true},{id:'../../escape'},{plan:'x'.repeat(300000)}])
    assert.throws(()=>publish({...record,...change},evidence),/^Error: invalid_shadow_record$/)
  assert.throws(()=>replay({ready:true},cwd),/^Error: invalid_shadow_record$/)
  assert.deepEqual(readdirSync(evidence),[])
})
