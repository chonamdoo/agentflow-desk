import json,math,csv,statistics,collections
from pathlib import Path
p=Path('results')
rows=[json.loads(x) for x in (p/'raw.jsonl').read_text().splitlines()]
assert len(rows)==540, f'incomplete: {len(rows)}/540'
groups=collections.defaultdict(list)
for r in rows:groups[(r['name'],r['target'],r['threads'],r['mode'])].append(r)
def pct(x,q):
 x=sorted(x)
 return x[max(0,math.ceil(q*len(x))-1)]
summary=[]
for key,batches in groups.items():
 assert len(batches)==3 and {b['round'] for b in batches}=={0,1,2}
 r=batches[0]
 samples=[n for b in batches for n in b['latency_ns']]
 assert len(samples)==sum(b['calls'] for b in batches)
 rates=[b['calls']/(b['wall_ns']/1e9) for b in batches]
 wall=sum(b['wall_ns'] for b in batches)/1e9
 summary.append(dict(name=r['name'],state=r['state'],records=r['records'],input_bytes=r['input_bytes'],target=r['target'],threads=r['threads'],mode=r['mode'],batches=3,calls=len(samples),p50_us=pct(samples,.5)/1e3,p95_us=pct(samples,.95)/1e3,throughput_per_s=len(samples)/wall,wall_s=wall,cpu_s=sum(b['cpu_seconds'] for b in batches),cpu_cores_avg=sum(b['cpu_seconds'] for b in batches)/wall,batch_throughput_min=min(rates),batch_throughput_max=max(rates),batch_throughput_cv=statistics.stdev(rates)/statistics.mean(rates),process_peak_rss_mib=max(b['process_peak_rss_kib'] for b in batches)/1024))
with (p/'summary.csv').open('w') as f:
 w=csv.DictWriter(f,fieldnames=list(summary[0]),lineterminator="\n");w.writeheader();w.writerows(summary)
(p/'summary.json').write_text(json.dumps(summary,indent=2)+'\n')
by={(r['name'],r['target'],r['threads'],r['mode']):r for r in summary}
print(f'Aggregated {len(rows)} batches into {len(summary)} conditions.')
