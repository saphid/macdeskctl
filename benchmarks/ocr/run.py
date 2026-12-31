"""Interleaved A/B of OCR tools against mock.py. Synthetic pixels, throwaway HOME, loopback only.
uv run --with pillow --with numpy benchmarks/ocr/run.py before=BIN after=BIN [--size WxH] [--mbps M --rtt MS] [--n ROUNDS]"""
import argparse,hashlib,json,os,shutil,socket,subprocess,sys,tempfile,time,statistics as st
MOCK=os.path.join(os.path.dirname(os.path.abspath(__file__)),"mock.py")
class Env:
    def __init__(s,binary,w=3456,h=2234,n=1,mbps=300,rtt=5,ctl=0):
        s.bin=binary; s.ctl=ctl or 20000+os.getpid()%20000
        s.srv=subprocess.Popen([sys.executable,MOCK,*map(str,(w,h,n,mbps,rtt,s.ctl))],stdout=subprocess.PIPE,text=True)
        s.ports=json.loads(s.srv.stdout.readline()); s.home=tempfile.mkdtemp(prefix="m",dir="/tmp"); s.env={"HOME":s.home,"PATH":"/usr/bin:/bin"}
        for i in range(n): s.cli(i,"connect","--user","u","--password-stdin",inp="x")
        s.mcp=subprocess.Popen([binary,"mcp"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,env=s.env,bufsize=1); s.id=0
    def host(s,i): return f"127.0.0.1:{s.ports[i]}"
    def cli(s,i,*a,inp=None):
        r=subprocess.run([s.bin,s.host(i),*a],env=s.env,input=inp,text=True,capture_output=True)
        if r.returncode: raise RuntimeError(r.stderr)
        return r.stdout
    def rpc(s,i,name,**a):
        s.id+=1; m=json.dumps(dict(jsonrpc="2.0",id=s.id,method="tools/call",params=dict(name=name,arguments=dict(host=s.host(i),**a))))
        t=time.perf_counter(); s.mcp.stdin.write(m+"\n"); s.mcp.stdin.flush(); l=s.mcp.stdout.readline(); ms=(time.perf_counter()-t)*1e3
        r=json.loads(l)["result"]
        if r.get("isError"): raise RuntimeError(r["content"][0]["text"])
        return ms,r["content"],len(l)
    def ctlq(s,op,i=0,**k):
        c=socket.create_connection(("127.0.0.1",s.ctl)); c.sendall((json.dumps(dict(op=op,i=i,**k))+"\n").encode()); return json.loads(c.makefile().read())
    def close(s):
        s.mcp.stdin.close(); s.mcp.wait()
        for i in range(len(s.ports)):
            try: s.cli(i,"disconnect")
            except RuntimeError: pass
        s.srv.terminate(); shutil.rmtree(s.home,ignore_errors=True)
def fmt(v): return "median %8.1f ms  range %.1f-%.1f  n=%d"%(st.median(v),min(v),max(v),len(v))
p=argparse.ArgumentParser(); p.add_argument("bins",nargs="+"); p.add_argument("--size",default="3456x2234"); p.add_argument("--mbps",type=float,default=300); p.add_argument("--rtt",type=float,default=5); p.add_argument("--n",type=int,default=9); p.add_argument("--wait",type=int,default=6000)
o=p.parse_args(); w,h=map(int,o.size.split("x")); E={}
def cpu(e):
    "CPU seconds of this env's worker"
    out=subprocess.run(["ps","-axo","pid=,time=,command="],capture_output=True,text=True).stdout
    for l in out.splitlines():
        if "__worker "+e.host(0) in l:
            m,s=l.split()[1].rsplit(":",1); return sum(int(x)*60**(i+1) for i,x in enumerate(reversed(m.split(":"))))+float(s)
def rss(e):
    for l in subprocess.run(["ps","-axo","rss=,command="],capture_output=True,text=True).stdout.splitlines():
        if "__worker "+e.host(0) in l: return int(l.split()[0])/1024
for i,b in enumerate(o.bins): k,v=b.split("="); E[k]=Env(v,w,h,1,o.mbps,o.rtt,ctl=21000+(os.getpid()+i*3000)%30000)
R=dict(x=int(1200*w/3456) if w<1568 else 1200,y=int(670*w/3456) if w<1568 else 670,width=300,height=70)
try:
    T={}; out={}
    def go(case,k,fn):
        t0=time.perf_counter(); r=fn(E[k]); T.setdefault(case,{}).setdefault(k,[]).append(r[0]); out.setdefault(case,{}).setdefault(k,[]).append(hashlib.sha1(r[1][0]["text"].encode()).hexdigest()[:8])
    for k in E: E[k].rpc(0,"screenshot"); E[k].rpc(0,"find",text="warmup")
    ks=list(E)
    for r in range(o.n):
        for k in (ks if r%2==0 else ks[::-1]):
            go("find hit, unchanged",k,lambda e:e.rpc(0,"find",text="Save Draft")); go("find miss, unchanged",k,lambda e:e.rpc(0,"find",text="nomatch")); go("text, unchanged",k,lambda e:e.rpc(0,"text"))
            go("find region, unchanged",k,lambda e:e.rpc(0,"find",text="Save",region=R))
            E[k].rpc(0,"move",x=5,y=5); go("find after input, same pixels",k,lambda e:e.rpc(0,"find",text="Save Draft"))
            E[k].ctlq("clock",0,n=r+1); time.sleep(.35); go("find, screen changed",k,lambda e:e.rpc(0,"find",text="Save Draft"))
    print(f"{o.size} {o.mbps:g} Mbps RTT {o.rtt:g} ms load",os.getloadavg()[0])
    for c,d in T.items():
        for k,v in d.items(): print("%-31s %-7s %s distinct outputs=%d %s"%(c,k,fmt(v),len(set(out[c][k])),sorted(set(out[c][k]))[:2]))
        if len(ks)>1: print("%-31s same outputs, round by round: %s"%("",out[c][ks[0]]==out[c][ks[1]])); print("%-31s ratio %.1fx"%("",st.median(d[ks[0]])/st.median(d[ks[1]])))
    if o.wait:
        for k in (ks+ks[::-1]):
            e=E[k]; e.ctlq("blink",on=True); time.sleep(.6); a=cpu(e)
            try: e.rpc(0,"wait_text",text="nomatch",timeout_ms=o.wait); print("unexpected")
            except RuntimeError as x: assert "timed out" in str(x)
            b=cpu(e); e.ctlq("blink",on=False); time.sleep(.6); print("wait_text %gs, blinking caret  %-7s worker CPU %.2f s"%(o.wait/1e3,k,b-a))
    for k in ks: print("worker RSS",k,"%.0f MB"%rss(E[k]))
finally:
    for e in E.values(): e.close()
