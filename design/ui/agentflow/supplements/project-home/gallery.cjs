const {chromium,page,devices,read,snap}=require('./base.cjs'),fs=require('fs')
const img=n=>'<img alt="'+n+'" src="data:image/png;base64,'+fs.readFileSync(n+'.png').toString('base64')+'">'
;(async()=>{const b=await chromium.launch()
try{for(const d of Object.keys(devices)){
let small=devices[d][0]<500
for(let [ls,w,col,name] of [[[2,5,7],small?310:530,3,'projects'],[[9,10,11],small?310:530,3,'next']]){
const html='<html lang="ko"><meta charset="utf-8"><style>body{margin:0;padding:12px;display:grid;grid-template-columns:repeat('+col+',1fr);gap:12px;background:#eeeef4;color:#30283a;font:14px system-ui;align-items:start}article{width:'+w+'px}img{display:block;width:100%;border-radius:14px;margin-top:7px}</style>'+ls.map((i,j)=>'<article><strong>'+(name==='all'?d+' · '+i:['글쓰기','행사 준비','소프트웨어 개발'][j])+'</strong>'+img(d+'-'+String(i).padStart(2,'0'))+'</article>').join('')+'</html>'
const p=await page(b,[w*col+12*(col+1),100],html);await p.screenshot({path:d+'-'+name+'.png',fullPage:true});await p.close()
}
}}finally{await b.close()}})()
