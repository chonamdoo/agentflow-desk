import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { assignment } from './managed-run.mjs'

const source = fileURLToPath(new URL('../../', import.meta.url))
const tools = 'tools/local-verification'

function setup(t) {
  const home = realpathSync(mkdtempSync(join(tmpdir(), 'af-run-managed-')))
  t.after(() => rmSync(home, { recursive: true, force: true }))
  const cwd = join(home, 'repo'), folder = join(home, 'evidence')
  mkdirSync(folder)
  for (const file of [tools, 'tools/skill-eval-loop/qa-behavior.mjs', 'tools/skill-eval-loop/qa-behavior-replay.mjs', 'skills/skills.lock.json'])
    cpSync(join(source,file),join(cwd,file),{recursive:true})
  const env = { HOME: home, PATH: home+':'+dirname(process.execPath)+':/usr/bin:/bin', AF_BIN: join(home,'af') }
  const git = (...args) => execFileSync('git',args,{cwd,env,encoding:'utf8'}).trim()
  const commit = () => {
    git('add','-A')
    git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','fixture')
    return git('rev-parse','HEAD')
  }
  const set = (name,body) => writeFileSync(join(home,name),'#!'+process.execPath+'\n'+body,{mode:0o700})
  const record = join(home,'calls')
  for (const name of ['claude','codex','agy']) set(name,`
    const {AF_VERIFY_PROJECT,AF_VERIFY_PR,AF_VERIFY_TASK,AF_VERIFY_REQUIRED,HOME}=process.env
    require('node:fs').appendFileSync(HOME+'/calls',JSON.stringify([require('node:path').basename(process.argv[1]),
      AF_VERIFY_PROJECT,AF_VERIFY_PR,AF_VERIFY_TASK,AF_VERIFY_REQUIRED])+'\\n')
    console.log('{"complete":true,"source":"provider"}')
    if(process.env.BAD)process.exit(1)
  `)
  writeFileSync(join(cwd,tools,'complete.sh'),`
  test "$1" = --preflight && test "$AF_VERIFY_REQUIRED" = 1 && test "$AF_VERIFY_PROJECT" = desk || exit 1
  test -z "$REJECT" || exit 1
  printf '{"action":"preflight","installed":true,"provider":"%s"}' "$2"
  `)
  git('init','-q')
  const base = commit()
  writeFileSync(join(cwd,'README.md'),'Changed')
  const head = commit()
  const entry = join(home,'.local/state/agent-flow/afdesk',createHash('sha256').update('desk').digest('hex'),'verify.mjs')
  mkdirSync(dirname(entry),{recursive:true})
  writeFileSync(entry,`
    const [, , action, provider, number, task] = process.argv
    if (process.env.STALE) process.exit(1)
    console.log(JSON.stringify({action,ready:true,provider,number:Number(number),task,project:'desk',base:process.env.BASE,
      head:process.env.HEAD,repo:'owner/project',regressions:1}))
  `)
  git('config','alias.af-verify',"!'"+process.execPath+"' '"+entry+"'")
  set('af',`
    const run='run-1', {PROVIDER,HEAD,MISSING} = process.env
    console.log(JSON.stringify(process.argv.includes('--summary')
      ? {summary:{run,outcome:'done',sha:HEAD,verify:[{result:'green'}]}}
      : {schema:'af-board/1',project:{id:'desk',path:process.cwd()},runs:[{run,desired:MISSING?'live':'done'}],
      cards:[{run,provider:PROVIDER}],prs:[{run,url:'https://github.com/owner/project/pull/7'}]}))
  `)
  const run = (provider,extra={},finish=false) => {
    const out = spawnSync(process.execPath,[join(cwd,tools,'managed-run.mjs'),finish?'finish':'run','--project','desk',
      provider+':7:run-1','--evidence',folder,...(finish?[]:['--'])],
      {cwd,env:{...env,HEAD:head,BASE:base,PROVIDER:provider,...extra},encoding:'utf8',timeout:30000})
    assert.ok(out.stdout, String(out.error ?? out.stderr))
    if (!finish && !extra.REJECT) assert.match(out.stderr, /"source":"provider"/)
    assert.doesNotMatch(out.stdout, /"source":"provider"/)
    return { code: out.status, result: JSON.parse(out.stdout || out.stderr) }
  }
  const calls = () => existsSync(record)?readFileSync(record,'utf8').trim().split('\n').map(row=>JSON.parse(row)):[]
  return {home,folder,cwd,run,calls}
}

test('managed providers receive the same scoped context and only finish on proof, ledger and QA',t=>{
  const {run,calls} = setup(t)
  for(const provider of ['claude','codex','agy']){
    const {result,code} = run(provider)
    assert.equal(code,0,JSON.stringify(result))
    assert.equal(result.complete,true)
    assert.equal(result.qa.state,'not_needed')
    assert.deepEqual(calls().at(-1),[provider,'desk','7','run-1','1'])
    assert.equal(run(provider,{},true).code,0)
  }
  assert.equal(calls().length,3)
})

test('no launch on missing installation, no fallback on error, no completion on clean exit alone',t=>{
  const {run,calls} = setup(t)
  assert.equal(run('codex',{REJECT:'1'}).result.reason,'preflight_failed')
  assert.equal(calls().length,0)
  assert.equal(run('codex',{BAD:'1'}).result.reason,'provider_failed')
  for(const flags of [{STALE:'1'},{MISSING:'1'},{BASE:'bad'}]){
    const {code,result}=run('codex',flags)
    assert.equal(code,1)
    assert.equal(result.complete,false)
  }
  const timedOutAgy = run('agy', { STALE: '1' })
  assert.equal(timedOutAgy.code, 1)
  assert.equal(timedOutAgy.result.complete, false)
  assert.equal(calls().length,5)
})

test('assignment rejects foreign worktrees, CI, conflicting targets, unsupported providers and embedded evidence',t=>{
  const {cwd,folder}=setup(t)
  const args=['run','--project','desk','codex:7:run-1','--evidence',folder,'--']
  const scoped = [...args.slice(0,6),'--screens','updates,look']
  const selected = assignment([...scoped,'--','--screens','provider'],{},cwd)
  assert.deepEqual([selected.screens,selected.options],['updates,look',['--screens','provider']])
  assert.equal(assignment(scoped.with(0,'finish'),{},cwd).screens,'updates,look')
  for (const invalid of ['', 'updates,', ' ', '--']) assert.throws(()=>assignment(scoped.with(7,invalid),{},cwd),/invalid_screens/)
  for(const env of [{CI:'1'},{AF_VERIFY_REQUIRED:'1'},{AF_VERIFY_PR:'8',AF_VERIFY_TASK:'run-1'}])
    assert.throws(()=>assignment(args,env,cwd))
  for(const bad of [args.with(3,'other:7:run-1'),args.with(3,'codex:7:run-1@/other'),args.with(5,cwd)])
    assert.throws(()=>assignment(bad,{},cwd))
})
