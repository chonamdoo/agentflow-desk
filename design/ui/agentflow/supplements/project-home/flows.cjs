const {devices,homeURL,page,snap,chromium,write}=require('./base.cjs'),assert=require('node:assert/strict')
;(async()=>{
const b=await chromium.launch(),results={},errors=[]
try{await Promise.all(Object.entries(devices).map(async([d,size])=>{
let p,key,log=results[d]={}
const start=async s=>{const [scene,...options]=s.split('&');const url=homeURL(d,scene);for(const [k,v] of new URLSearchParams(options.join('&')))url.searchParams.set(k,v);if(p)await p.close();key=s;p=await page(b,size,url);p.on('pageerror',e=>errors.push(e.message))}
const id=k=>p.locator('[data-k="'+k+'"]:visible').last()
const click=async(...ks)=>{for(const k of ks)await id(k).click()}
const shot=async n=>{await p.mouse.move(0,0);await snap(p,d+'-'+n)}
const trace=()=>p.evaluate(()=>window.events)
const saved=async(name,assertion,bot)=>{await p.locator('.card.result').waitFor();const out=await p.locator('.card.result').innerText(),ev=await trace();assert(out.includes(assertion),out);assert.equal(ev.at(-1).reply,bot);log[name]={out,ev}}
const input=()=>p.locator('textarea')
try{
await start('start');await shot('01');await click('idea2');assert.equal(await p.locator('dialog .row').count(),24);await click('openP4');await shot('02');await click('idea0','send');await shot('03');assert.equal((await trace()).length,0);await click('confirm');await saved('revise','빵집','글 다듬기');await p.locator('summary').click();await p.locator('main').evaluate(e=>e.scrollTop=e.scrollHeight);await shot('04');await click('edit');assert((await input().inputValue()).includes('빵집'))
await start('event');await shot('05');await click('idea0','send','confirm');await saved('organize','마이크','일정 도우미');await p.locator('label').first().click();await shot('06');await click('home','past0');assert(await p.locator('input[type=checkbox]').first().isChecked())
await start('scoped');await shot('07');await click('idea0','send','confirm');await saved('review','알림','PR 리뷰');await shot('08')
for(const [i,s,w] of [[9,'writing','빵집'],[10,'event','좌석'],[11,'scoped','검사']]){
 await start(s);await click('idea2');assert.equal(await input().inputValue(),'다음에 할 일을 정리해 줘.');await click('send');await saved(s,w,'프로젝트 담당자');await shot(('0'+i).slice(-2))
}
await start('mixed');await click('source');await shot('12');await click('src1');assert((await id('idea0').innerText()).includes('준비'));await shot('13');await click('idea1','send','confirm');await saved('invite','책방','일정 도우미')
await start('empty');await shot('14');assert(!/검토|PR|코드/.test(await p.locator('main').innerText()))
await start('writing');await click('idea1');const msg=await input().inputValue();await click('projects','openP5');assert.equal(await input().inputValue(),'');await click('projects','openP4');assert.equal(await input().inputValue(),msg);await click('send','confirm');await saved('title','골목','글 다듬기')
await start('writing');await click('idea0','send','other','pick5','openP5');assert.equal((await trace()).length,0);assert.equal(await input().inputValue(),'');await click('projects','openP4');assert((await input().inputValue()).includes('원고'))
await start('writing');await input().fill('PR #918 검토');await click('send');assert(await p.locator('dialog').isVisible());assert.equal((await trace()).length,0);await shot('15')
await start('event&t=light&zoom');await shot('16')
await start('writing&t=light&wire');await shot('17')
await start('writing');await click('idea0','send','device','loss');assert(await id('confirm').isDisabled());await click('device');assert.equal((await trace()).length,0);await p.keyboard.press('Escape');assert((await input().inputValue()).includes('원고'));await click('send','confirm');await saved('recover','빵집','글 다듬기')
await p.close()
p=await b.newPage({offline:true,viewport:{width:1440,height:980}});p.on('pageerror',e=>errors.push(e.message));p.setDefaultTimeout(3000);await p.goto('file://'+__dirname+'/index.html');await p.getByRole('button',{name:d,exact:true}).click()
for(const v of ['확정안과 비교','직전안과 비교','최종 D안']){
await p.getByRole('button',{name:v,exact:true}).click();await p.waitForTimeout(200)
for(const f of p.mainFrame().childFrames().slice(0,-1))assert((await f.locator('body').innerText()).length>30)
const live=p.frameLocator('main iframe').last().frameLocator('#stage iframe');await live.locator('[data-k=idea0]').click();assert((await live.locator('textarea').first().inputValue()).includes('원고'))
}
await p.goto('file://'+__dirname+'/report.html')
await p.getByRole('button',{name:d,exact:true}).click()
assert.equal(await p.evaluate(async()=>{await Promise.all([...document.images].map(i=>i.decode()));return document.images.length}),20)
await p.close();console.log(d,Object.keys(log).length)
}catch(e){errors.push([d,key,e.message]);console.log(d,key,e.message);await shot('err')}
}))}finally{write('flows.json',JSON.stringify({version:b.version(),devices,results,errors},null,1));await b.close();if(errors.length)process.exitCode=1}})()
