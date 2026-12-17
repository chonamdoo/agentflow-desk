import test from 'node:test'
import assert from 'node:assert/strict'
import { generateKeyPairSync } from 'node:crypto'
import { scope, decision, nextReview, pin, seal, authentic } from './verify.mjs'

const head='a'.repeat(40)
const base='b'.repeat(40)
const cfg={repo:'owner/desk',branch:'main'}
const pr={number:9,state:'open',base:{repo:{full_name:cfg.repo},ref:'main',sha:base},head:{repo:{full_name:cfg.repo},sha:head}}

test('only the open PR in the selected repository and branch can proceed',()=>{
  assert.equal(pin(pr,cfg,head,9),base)
  for(const other of [{...pr,number:8},{...pr,state:'closed'},{...pr,base:{...pr.base,ref:'beta'}},{...pr,head:{...pr.head,sha:base}},{...pr,head:{...pr.head,repo:{full_name:'fork/desk'}}}])
    assert.throws(()=>pin(other,cfg,head,9))
})

test('responses need explicit current coverage and no major defect',()=>{
  const plan={head_sha:head,manifest_sha256:'a'.repeat(64),round:1}
  const check=extra=>decision(JSON.stringify({...plan,reviewed:['a','b'],verdict:'approve',findings:[],...extra}),plan,['b','a'])
  assert.equal(check({}).approved,true)
  assert.equal(check({verdict:'request_changes'}).approved,false)
  assert.equal(check({findings:[{severity:'major',path:'a',line:1,message:'mismatch'}]}).approved,false)
  for(const bad of [{reviewed:['a','a']},{round:2},{head_sha:base},{manifest_sha256:base},{findings:[{}]},{verdict:'maybe'}])
    assert.throws(()=>check(bad))
})

test('changed scope, duplicate input, bounded follow-ups and build retry',()=>{
  const prior={round:1,head,mergeBase:base,reviewed:true,outcome:'changes_requested'}
  assert.throws(()=>nextReview([prior],head,base),/changes_requested/)
  assert.deepEqual(nextReview([prior],'new',base),{round:2,from:head})
  assert.deepEqual(nextReview([prior],'new','other'),{round:2,from:'other'})
  const three=[prior,prior,{...prior,round:3}]
  assert.throws(()=>nextReview(three,'new',base),/human_review_required/)
  three[2].approvals=[{},{}]
  assert.equal(nextReview(three,head,base).round,3)
  assert.throws(()=>nextReview(three,head,'other'),/human_review_required/)
})

test('signed evidence rejects modified contents and a different signer',()=>{
  const pair=()=>generateKeyPairSync('ec',{namedCurve:'prime256v1'})
  const {privateKey,publicKey}=pair()
  const pub=k=>k.export({type:'spki',format:'der'}).toString('base64')
  const envelope=seal({head,base},privateKey)
  assert.ok(authentic(envelope,pub(publicKey)))
  assert.ok(!authentic(envelope,pub(pair().publicKey)))
  envelope.payload+=' '
  assert.ok(!authentic(envelope,pub(publicKey)))
})

test('a revert and an unresolved earlier finding survive a partial attempt',()=>{
  const previous={head,mergeBase:base,reviewed:true,paths:['a','b','c'],findings:[[{path:'a'}],[]]}
  const next=nextReview([previous,{head:'failed'}],'new',base)
  assert.deepEqual(next,{round:3,from:head})
  const plan={base_sha:base,paths:['a','c']}
  assert.deepEqual(scope(plan,next.from,['b'],previous),{delta:['b'],unresolved:['a']})
  assert.deepEqual(scope(plan,next.from,['c'],previous),{delta:['c'],unresolved:['a']})
  assert.throws(()=>scope(plan,next.from,['ignored'],previous),/no_reviewable_delta/)
})
