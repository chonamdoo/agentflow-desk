import os, shutil, subprocess, sys, json
N1 = sys.argv[1]; R = sys.argv[2]
if os.path.exists(R): shutil.rmtree(R)
for d in ["leader/.git","checkout","home","scratch","controller/common","controller/runtime","controller/kit","int","journal"]:
    os.makedirs(os.path.join(R,d))
open(os.path.join(R,"checkout/f.txt"),"w").write("w\n")
open(os.path.join(R,"leader/README.md"),"w").write("base\n")
script = ("set -e; cd \"$1/checkout\"; git init -q .; git add f.txt; "
          "git -c user.name=w -c user.email=w@x commit -qm private; echo GITCTL head=$(git rev-parse HEAD); "
          "echo s > \"$1/scratch/s.txt\"; echo GITCTL scratch=ok; ls /proc/self/fd | tr '\\n' ' '; echo")
env = {"PATH":"/usr/bin:/bin","HOME":os.path.join(R,"home"),"LC_ALL":"C","AF_PROBE_ROOT":R,
       "AF_PROBE_ARGV":"\x1f".join(["sh","-c",script,"sh",R])}
p = subprocess.run([N1,"--ignored","--exact","managed_worker_research_probe","--nocapture","--test-threads=1"],env=env,capture_output=True,text=True,timeout=120)
print("rc",p.returncode); print("\n".join(l for l in (p.stdout+p.stderr).splitlines() if "GITCTL" in l or "test result" in l or "error" in l.lower())[:2000])
o = subprocess.run(["git","-C",os.path.join(R,"checkout"),"log","--format=%H %s"],capture_output=True,text=True)
print("outside log:", o.stdout.strip(), o.stderr.strip()[:200])
print("leader unchanged:", open(os.path.join(R,"leader/README.md")).read()=="base\n")
