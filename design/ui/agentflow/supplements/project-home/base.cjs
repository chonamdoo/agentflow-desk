const path=require('node:path')
process.env.R=path.resolve(__dirname,'../../../../..')
process.env.F=path.resolve(__dirname,'../..')
const fs=require('fs'),{chromium}=require(process.env.R+'/app/apps/web/node_modules/@playwright/test')
const devices={Android:[360,740],iOS:[390,844],Web:[1280,800],Mac:[1440,900]}
const read=n=>fs.readFileSync(n,'utf8'), write=(n,t)=>fs.writeFileSync(n,t)
const req='PR #918에서 병합을 막는 문제를 찾아줘.'
function old(d,t='dark'){
const m=devices[d][0]<500
const q='?clean&logo=A&n=24&to=2&s=home&flow=home&theme='+t+'&p='+(d==='Web'?'웹':d)
return read(process.env.F+'/'+(m?'Mobile':'AgentFlow')+'.html').replaceAll('../../../docs/design/','../../../../../docs/design/').replace('<link rel="stylesheet" href="updates.css">',()=>'<style>'+read(process.env.F+'/updates.css')+'</style>').replace('<script src="updates.js"></script>',()=>'<script>'+read(process.env.F+'/updates.js')+'</script>').replaceAll("location.search",JSON.stringify(q))
}
function homeURL(d,s,t='dark',zoom=false){
const url=require('node:url').pathToFileURL(path.join(__dirname,'home.html'))
url.search=new URLSearchParams({d,s,t,...(zoom?{zoom:'1'}:{})})
return url
}
async function page(b,[width,height],html){
let p=await b.newPage({offline:true,viewport:{width,height}});p.on('pageerror',e=>{console.error('pageError',e.message);process.exitCode=1});p.setDefaultTimeout(2500);if(html instanceof URL)await p.goto(html.href);else await p.setContent(html);await p.evaluate(()=>document.fonts.ready);return p}
async function snap(p,n){await p.waitForTimeout(130);await p.screenshot({path:n+'.png',animations:'disabled'})}
const list=async p=>console.log(await p.evaluate(()=>[document.body.innerText.slice(0,610),Array.from(document.querySelectorAll('button,textarea')).filter(b=>b.clientWidth).map(b=>[b.dataset.id||b.dataset.path||b.dataset.act||b.dataset.k||b.id,b.getAttribute('aria-label')||b.innerText.slice(0,13)].join('/')).join(' ')]))
module.exports={homeURL,devices,read,write,req,old,page,snap,list,chromium}
