import json,sys,re
def load(p):
    d={}
    for l in open(p):
        r=json.loads(l)
        line=re.sub(r'/home/afnr/cx-matrix[^ ]*?/','',r["attack_line"])
        d[(r["sandbox"],r["attack"],r["target"])]=(r["rc"],tuple(r["effect"]),r["reached"],re.sub(r'.* rc=','rc=',r["attack_line"]))
    return d
a=load(sys.argv[1]);b=load(sys.argv[2])
print("keys equal:",set(a)==set(b),len(a))
n=0
for k in sorted(a):
    if a[k]!=b[k]:
        n+=1;print("DIFF",k,"\n  before",a[k],"\n  after ",b[k])
print("diff cells",n)
