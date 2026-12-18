import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { detach, request, save, seal } from './verify.mjs'

const digest=value=>createHash('sha256').update(value).digest('hex')
const managed={AF_VERIFY_PR:'8',AF_VERIFY_TASK:'other',AF_VERIFY_REQUIRED:'true',AF_DESK_DEV_HOOKS:'1'}

test('every required marker except unset and 0 needs a managed context',()=>{
  for (const args of [['check','7'],['7'],['complete','claude','7','pr-7'],['merge','agy','7','pr-7']]) {
    for (const AF_VERIFY_REQUIRED of ['','1','true','yes','false',' '])
      assert.throws(()=>request(args,{AF_VERIFY_REQUIRED}),/^Error: missing_managed_context$/)
    for (const AF_VERIFY_REQUIRED of [undefined,'0'])
      assert.equal(request(args,{AF_VERIFY_REQUIRED}).number,7)
  }
})

test('children lose Git, managed task and CLI session state but keep credentials',()=>{
  const kept={PATH:'/bin',HOME:'/h',GH_TOKEN:'x',CODEX_HOME:'/c',CLAUDE_CONFIG_DIR:'/d',CLAUDE_CODE_OAUTH_TOKEN:'x'}
  const dropped={...managed,GIT_DIR:'/x',GIT_CONFIG_COUNT:'1',CLAUDECODE:'1',CLAUDE_EFFORT:'low',
    CLAUDE_CODE_SESSION_ID:'x',CLAUDE_CODE_MESSAGING_TOKEN:'x',CODEX_THREAD_ID:'x'}
  const env={...kept,...dropped}
  assert.deepEqual(detach(env),{...kept,...dropped})
  assert.deepEqual(env,kept)
})

test('metrics runs only from pinned files and ignores inherited Git and session state',t=>{
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-integrity-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const [cwd,other]=['repo','other'].map(name=>join(home,name))
  const env={HOME:home,PATH:home+':/usr/bin:/bin'}
  const git=(...args)=>execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  for (const path of [cwd,other]) {
    mkdirSync(path)
    git('init','-q',path)
  }
  git('remote','add','origin','https://github.com/example/project.git')
  writeFileSync(join(home,'gh'),`#!/bin/sh
env | grep -qE '^(GIT_|AF_VERIFY_|AF_DESK_DEV_HOOKS=|CLAUDECODE=)' && exit 3
case "$1" in repo) printf example/project ;; *) printf '{"default_branch":"main"}' ;; esac
`,{mode:0o700})
  writeFileSync(join(home,'tools'),'#!/bin/sh\nexit 1\n',{mode:0o700})
  const store=join(home,'.local','state','agent-flow','afdesk',digest('fixture'))
  const inherited={...managed,CLAUDECODE:'1',GIT_DIR:join(other,'.git'),GIT_WORK_TREE:other}
  const run=(file,...args)=>spawnSync(process.execPath,[file,...args],{cwd,env:{...env,...inherited},encoding:'utf8'})
  const install=()=>run(fileURLToPath(new URL('verify.mjs',import.meta.url)),'install','fixture',join(home,'tools'))
  const metrics=()=>run(join(store,'verify.mjs'),'metrics')
  const accepts=result=>assert.equal(result.status,0,result.stderr)
  accepts(install())
  const alias=git('config','--local','alias.af-verify')
  accepts(metrics())

  appendFileSync(join(store,'metrics.mjs'),'\nconsole.error("tampered")\n')
  const refuses=()=>{
    const result=metrics()
    assert.deepEqual([result.status,result.stdout,result.stderr],[1,'','integrity_mismatch\n'])
  }
  refuses()
  accepts(install())
  accepts(metrics())

  const pins=join(home,'.agentflow-desk','verified-projects',digest('fixture'),'integrity.json')
  const legacy=JSON.parse(JSON.parse(readFileSync(pins)).payload)
  delete legacy.files['metrics.mjs']
  save(pins,seal(legacy,readFileSync(join(store,'signing.pem'))))
  refuses()
  accepts(install())
  accepts(metrics())
  assert.equal(git('config','--local','alias.af-verify'),alias)
})

const standIn=String.raw`
const {readFileSync,writeFileSync}=require('node:fs')
const {createHash}=require('node:crypto')
const {AFDESK_FACTORY_EVIDENCE_DIR:folder,BASE:base_sha,HEAD:head_sha,FAIL}=process.env
const [role,...args]=process.argv.slice(2)
const print=value=>console.log(JSON.stringify(value))
if (role!=='tools') print({...JSON.parse(args.at(-1).split('\n').find(line=>line.startsWith('{"head_sha"'))),verdict:'approve'})
else if (args.includes('--plan')) print({head_sha,base_sha,manifest_sha256:'a'.repeat(64),round:1,paths:['source']})
else if (FAIL) process.exit(1)
else {
  const [project,run]=args.slice(4,6)
  const report='d'.repeat(64)
  const name=createHash('sha256').update([project,run,head_sha].join('\0')).digest('hex')
  writeFileSync(folder+'/'+name+'.json',JSON.stringify({target:{project,run,head:head_sha},regressions:2,report}))
  print({head_sha,base_sha,regressions:2,report_sha256:report})
}
`

test('installed shadow QA runs only from signed files and never decides a required check',t=>{
  const home=realpathSync(mkdtempSync(join(tmpdir(),'af-shadow-install-')))
  t.after(()=>rmSync(home,{recursive:true,force:true}))
  const cwd=join(home,'repo')
  mkdirSync(cwd)
  const env={HOME:home,PATH:home+':/usr/bin:/bin',GH_TOKEN:'secret-value'}
  const git=(...args)=>execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  git('init','-q')
  git('remote','add','origin','https://github.com/example/project.git')
  const commit=content=>{
    writeFileSync(join(cwd,'source'),content)
    git('add','source')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm',content)
    return git('rev-parse','HEAD')
  }
  const base=commit('initial'), head=commit('changed')
  const script=(name,body)=>writeFileSync(join(home,name),'#!/bin/sh\n'+body+'\n',{mode:0o700})
  writeFileSync(join(home,'stand-in.cjs'),standIn)
  for (const [name,role] of [['tools','tools'],['claude','claude'],['agy','agy']])
    script(name,'exec "'+process.execPath+'" "'+home+'/stand-in.cjs" '+role+' "$@"')
  const repo={full_name:'example/project'}
  const pull=JSON.stringify({number:7,state:'open',head:{repo,sha:head},base:{repo,ref:'main',sha:base}})
  script('gh',['case "$*" in','"repo view"*) printf example/project ;;',"*/pulls/7) printf '%s' '"+pull+"' ;;",
    "*/branches/main) printf '%s' '"+JSON.stringify({commit:{sha:base}})+"' ;;",'*/statuses/*) exit 0 ;;',
    "*) printf '{\"default_branch\":\"main\"}' ;;",'esac'].join('\n'))
  const store=join(home,'.local','state','agent-flow','afdesk',digest('fixture'))
  const trust=join(home,'.agentflow-desk','verified-projects',digest('fixture'))
  const pins=join(trust,'integrity.json'), folder=join(store,'shadow')
  const run=(file,args,extra={})=>spawnSync(process.execPath,[file,...args],{cwd,env:{...env,...extra},encoding:'utf8'})
  const install=()=>{
    const result=run(fileURLToPath(new URL('verify.mjs',import.meta.url)),['install','fixture',join(home,'tools')])
    assert.equal(result.status,0,result.stderr)
  }
  install()
  script('git','[ "$1" = fetch ] && exit 0\nexec /usr/bin/git "$@"')
  const payload=()=>JSON.parse(JSON.parse(readFileSync(pins)).payload)
  const names=['qa-scope.mjs','qa-shadow.mjs']
  const digests=()=>Object.fromEntries(names.map(name=>[name,digest(readFileSync(join(store,name)))]))
  assert.deepEqual(payload().shadow,digests())

  const verify=extra=>run(join(store,'verify.mjs'),['7'],{BASE:base,HEAD:head,...extra})
  const line=result=>result.stderr.split('\n').filter(text=>text.startsWith('Shadow QA'))
  const prefix='Shadow QA, not a required check: '
  const ready={number:7,head,round:1,regressions:2,ready:true}
  const failed=verify({FAIL:'1'})
  assert.deepEqual([failed.status,failed.stdout,line(failed).length],[1,'',1])
  assert.match(failed.stderr,/verification_tool_failed\n$/)
  const check=()=>run(join(store,'verify.mjs'),['check','7'])
  assert.match(check().stderr,/^not_current\n$/)

  const passed=verify()
  assert.equal(passed.status,0,passed.stderr)
  assert.deepEqual(JSON.parse(passed.stdout),ready)
  const shown=JSON.parse(line(passed)[0].slice(prefix.length))
  const raw=readFileSync(shown.evidence.path,'utf8'), record=JSON.parse(raw)
  assert.equal(digest(raw),shown.evidence.sha256)
  assert.deepEqual([shown.mode,shown.authoritative,record.base,record.head,record.policy],['shadow',false,base,head,digests()])
  assert.deepEqual(record.plan,{pr:7,round:1,manifest_sha256:'a'.repeat(64),reviewable:1})
  assert.deepEqual([record.timing.wait_ms,record.timing.run_ms.review],[null,null])
  assert.equal(Number.isInteger(record.timing.run_ms.regression),true)
  assert.equal(readFileSync(join(store,'pr-7.json'),'utf8').includes('shadow'),false)
  const replayed=run(join(store,'qa-shadow.mjs'),['replay',shown.evidence.path])
  assert.deepEqual([replayed.status,JSON.parse(replayed.stdout).same],[0,true],replayed.stderr)

  const proof=join(trust,digest(['fixture','pr-7',head].join('\0'))+'.json')
  copyFileSync(shown.evidence.path,proof)
  const forged=check()
  assert.deepEqual([forged.status,forged.stdout],[1,''])
  const kept=readdirSync(folder)
  const ran=join(home,'shadow-ran')
  for (const name of names) {
    appendFileSync(join(store,name),'\n(await import("node:fs")).writeFileSync('+JSON.stringify(ran)+',"")\n')
    const result=verify()
    assert.deepEqual([result.status,JSON.parse(result.stdout)],[0,ready],result.stderr)
    assert.deepEqual(line(result),['Shadow QA unavailable: shadow_integrity_mismatch'])
    install()
  }
  assert.deepEqual([existsSync(ran),readdirSync(folder)],[false,kept])

  const sign=value=>save(pins,seal(value,readFileSync(join(store,'signing.pem'))))
  const {shadow,...legacy}=payload()
  assert.deepEqual(shadow,digests())
  sign(legacy)
  assert.deepEqual(line(verify()),['Shadow QA unavailable: shadow_integrity_mismatch'])
  writeFileSync(join(store,'qa-shadow.mjs'),'export const record=()=>({ready:true,pid:process.pid,parent:process.ppid,env:Object.keys(process.env)})')
  sign({...legacy,shadow:digests()})
  const claimed=verify({FAIL:'1'})
  assert.deepEqual([claimed.status,claimed.stdout],[1,''])
  const printed=JSON.parse(line(claimed)[0].slice(prefix.length))
  assert.deepEqual([printed.pid,printed.parent],[claimed.pid,process.pid])
  assert.deepEqual([printed.ready,printed.env.includes('HOME'),printed.env.includes('GH_TOKEN')],[true,true,false])
  assert.match(check().stderr,/^not_current\n$/)
  for (const [body,reason] of [['throw new Error("broken module")'],['export const record=()=>{throw null}'],['export {}'],
    ['export const record=()=>{}','invalid_shadow_summary'],['export const record=()=>"x".repeat(20000)','invalid_shadow_summary']]) {
    writeFileSync(join(store,'qa-shadow.mjs'),body)
    sign({...legacy,shadow:digests()})
    const broken=verify()
    assert.deepEqual([broken.status,JSON.parse(broken.stdout),line(broken)],
      [0,ready,['Shadow QA unavailable: '+(reason ?? 'shadow_qa_failed')]],broken.stderr)
  }
})
