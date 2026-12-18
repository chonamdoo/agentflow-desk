import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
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
