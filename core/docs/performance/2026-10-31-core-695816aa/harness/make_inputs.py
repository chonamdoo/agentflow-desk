import sys, json, hashlib, argparse
from pathlib import Path
sys.dont_write_bytecode = True
parser = argparse.ArgumentParser()
parser.add_argument('--repo', type=Path, required=True, help='checkout at the measured SHA')
args = parser.parse_args()
sys.path.insert(0, str(args.repo.resolve() / 'tests'))
import ledger_fixture as lf
out = Path('inputs')
out.mkdir(exist_ok=True)
run = lf.run_id(1)
pins = [lf.run_created(), lf.policy_pinned(), lf.bundle_pinned()]
states = {
 'advance_spec': (pins + [lf.node_entered('i1','spec','spec'),lf.spec_baselined()], {'decision':'advance','node':'spec','key':'baselined','to':'plan'}),
 'render_plan': (pins + lf.to_work()[:3], {'decision':'render'}),
 'spawn_work': (pins + lf.to_work(), {'decision':'spawn'}),
 'verify': (lf.base_run() + lf.to_verify(lf.SHA_B, ['tests/test_flag.py']), {'decision':'verify','sha':lf.SHA_B,'stacks':['default']}),
 'blocked_provider': (lf.base_run()+[lf.provider_error('call-1','overloaded')], {'decision':'blocked','reason':'provider_unavailable','category':'overloaded','retry_after':30,'exhausted':False}),
 'aborted': (lf.base_run()+[lf.rec('run.aborted',{'authorized_by':lf.AUTHORIZED,'recorded_by':lf.RECORDED})], {'decision':'wait','on':'run_aborted'})
}
manifest=[]
for size in [16,256,2048]:
 for state,(records,expected) in states.items():
  # Observed completed cost calls are audit history, not a pending provider invocation.
  # Place before the final decision trigger, maintaining run.created/pin order.
  history=[lf.cost_call(f'history-{i:06d}',kind='host',task=None,attempt=None) for i in range(size-len(records))]
  expanded=records[:3]+history+records[3:]
  data=lf.ledger_bytes(lf.seal(run, expanded))
  name=f'{state}-{size}'
  (out/f'{name}.jsonl').write_bytes(data)
  manifest.append(dict(name=name,state=state,records=size,bytes=len(data),sha256=hashlib.sha256(data).hexdigest(),run=run,expected=expected,path=str(out/f'{name}.jsonl')))
(out/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
print(f'Created {len(manifest)} valid-ledger candidates with independent expected Decisions.')
