"""Synthetic Apple-style RFB server: ARD-type greeting (accepts any login), ZRLE, damage tracking, paced link.
Usage: mock.py WIDTH HEIGHT NSERVERS MBPS RTT_MS CONTROL_PORT. Prints ports as JSON. Never touches a real desktop."""
import sys,json,socket,struct,threading,time,zlib,random
import numpy as np
from PIL import Image,ImageDraw,ImageFont
W,H,N,MBPS,RTT,CTL=int(sys.argv[1]),int(sys.argv[2]),int(sys.argv[3]),float(sys.argv[4]),float(sys.argv[5])/1e3,int(sys.argv[6])
P=int("FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD129024E088A67CC74020BBEA63B139B22514A08798E3404DDEF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7EDEE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381FFFFFFFFFFFFFFFF",16)
def desktop():
    r=random.Random(7); g=np.zeros((H,W,3),np.uint8)
    yy,xx=np.mgrid[0:H,0:W]
    g[...,0]=(40+60*yy/H+20*np.sin(xx/300)); g[...,1]=(60+50*xx/W); g[...,2]=(110+80*yy/H)
    g+=np.random.default_rng(7).integers(0,3,g.shape,dtype=np.uint8) # photo-like wallpaper grain
    im=Image.fromarray(g); d=ImageDraw.Draw(im); k=max(1,W/3456)
    f=lambda s:ImageFont.truetype("/System/Library/Fonts/Supplemental/Arial.ttf",int(s*k))
    words="project window render session network budget review status update connect screen system measure results value folder archive network change report summary details export library".split()
    d.rectangle([0,0,W,int(48*k)],fill=(235,235,240)); 
    for i,t in enumerate(["Finder","File","Edit","View","Go","Window","Help"]): d.text((int((60+150*i)*k),int(8*k)),t,fill=(10,10,10),font=f(27))
    def win(x,y,w,h,title,size,dark):
        x,y,w,h=[int(v*k) for v in (x,y,w,h)]; bg=(30,30,34) if dark else (252,252,252); fg=(220,220,220) if dark else (30,30,30)
        d.rectangle([x,y,x+w,y+h],fill=bg); d.rectangle([x,y,x+w,y+int(56*k)],fill=(210,210,214)); d.text((x+int(120*k),y+int(12*k)),title,fill=(20,20,20),font=f(28))
        ty=y+int(76*k)
        while ty<y+h-int(size*1.6*k):
            d.text((x+int(24*k),ty),(" ".join(r.choice(words) for _ in range(int(w/k/size/3.2)))).capitalize(),fill=fg,font=f(size)); ty+=int(size*1.6*k)
    win(120,120,1500,1300,"Orbit Notes",26,False); win(1700,160,1600,1100,"Terminal",24,True); win(900,1340,1700,760,"Inspector Panel",28,False)
    d.rectangle([int(2700*k),int(1500*k),int(3200*k),int(1600*k)],fill=(0,110,255)); d.text((int(2790*k),int(1525*k)),"Save Draft",fill=(255,255,255),font=f(44))
    return np.asarray(im).copy()
import os
FB=os.environ.get('MD_BASE')
BASE=np.frombuffer(open(FB,'rb').read(),np.uint8).reshape(H,W,3).copy() if FB else desktop(); CLOCK=(int(W*.93),4,int(W*.06),int(40*W/3456))
def clock_img(n):
    if FB: a=np.full((CLOCK[3],CLOCK[2],3),235,np.uint8); a[:, :1+n%CLOCK[2]]=30; return a
    x,y,w,h=CLOCK; im=Image.new("RGB",(w,h),(235,235,240)); ImageDraw.Draw(im).text((4,2),"%02d:%02d"%(n//60%60,n%60),fill=(0,0,0),font=ImageFont.truetype("/System/Library/Fonts/Supplemental/Arial.ttf",max(8,int(27*W/3456)))); return np.asarray(im)
cache={}
def chunk(a):
    "Independent deflate block (full flush) of ZRLE tiles: solid tiles as solid, others raw."
    key=(a.shape,hash(a.tobytes()))
    if key in cache: return cache[key]
    out=[]; h,w=a.shape[:2]
    for y in range(0,h,64):
        for x in range(0,w,64):
            t=a[y:y+64,x:x+64]
            if (t==t[0,0]).all(): out.append(b"\1"+t[0,0].tobytes())
            else: out.append(b"\0"+t.tobytes())
    c=zlib.compressobj(6,zlib.DEFLATED,-15); z=c.compress(b"".join(out))+c.flush(zlib.Z_FULL_FLUSH); cache[key]=z; return z
chunk(BASE)
class Srv:
    def __init__(s):
        s.fb=BASE.copy(); s.l=threading.Condition(); s.dirty=[]; s.reqs=[]; s.bytes=0; s.inputs=0; s.input_at=[]; s.tick=0; s.conn=0; s.sock=socket.create_server(("127.0.0.1",0)); s.port=s.sock.getsockname()[1]
        threading.Thread(target=s.accept,daemon=True).start()
    def accept(s):
        while True:
            c,_=s.sock.accept(); s.conn+=1; s.live=c; threading.Thread(target=s.safe,args=(c,),daemon=True).start()
    def safe(s,c):
        try: s.serve(c)
        except (ConnectionError,OSError,struct.error): pass
        finally: c.close()
    def paint(s,rect,a):
        x,y,w,h=rect
        with s.l: s.fb[y:y+h,x:x+w]=a; s.dirty.append(rect); s.l.notify_all()
    def serve(s,c):
        c.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1); f=c.makefile("rb"); rd=f.read
        c.sendall(b"RFB 003.889\n"); rd(12); c.sendall(b"\1\x1e"); rd(1)
        c.sendall(struct.pack(">HH",2,128)+P.to_bytes(128,"big")+pow(2,0xbadcafe,P).to_bytes(128,"big")); rd(256); c.sendall(bytes(4)); rd(1)
        c.sendall(struct.pack(">HH",W,H)+bytes([32,24,0,1,0,255,0,255,0,255,0,8,16,0,0,0])+struct.pack(">I",4)+b"mock")
        first=[True]; pend=[]; alive=[True]
        def sender():
            while alive[0]:
                with s.l:
                    while alive[0] and not any((not i) or s.dirty for i,_ in pend): s.l.wait(1)
                    if not alive[0]: return
                    full=[a for i,a in pend if not i]; rects=[]
                    if full: rects.append(full[0]); pend.remove((False,full[0]))
                    else:
                        pend.clear()
                    if not full: rects=[r for r in dict.fromkeys(s.dirty)]; s.dirty.clear()
                    data=[(r,s.fb[r[1]:r[1]+r[3],r[0]:r[0]+r[2]].copy()) for r in rects]
                m=struct.pack(">BBH",0,0,len(data))
                for r,a in data:
                    z=chunk(a)
                    if first[0]: z=b"\x78\x9c"+z; first[0]=False
                    m+=struct.pack(">HHHHiI",*r,16,len(z))+z
                time.sleep(RTT); t=time.perf_counter()
                for i in range(0,len(m),65536):
                    c.sendall(m[i:i+65536]); d=t+(min(i+65536,len(m)))*8/(MBPS*1e6)-time.perf_counter()
                    if d>0.001: time.sleep(d)
                s.bytes+=len(m)
        threading.Thread(target=sender,daemon=True).start()
        try:
            while True:
                k=rd(1)
                if not k: return
                k=k[0]
                if k==0: rd(19)
                elif k==2: rd(1); rd(4*struct.unpack(">H",rd(2))[0])
                elif k==3:
                    i,x,y,w,h=struct.unpack(">BHHHH",rd(9)); s.reqs.append((time.time(),i,x,y,w,h))
                    with s.l: pend.append((bool(i),(x,y,w,h))); s.l.notify_all()
                elif k==4: rd(7); s.inputs+=1; s.input_at.append(time.time())
                elif k==5: rd(5); s.inputs+=1; s.input_at.append(time.time())
        finally:
            with s.l: alive[0]=False; s.l.notify_all()
if len(sys.argv)>7: open(sys.argv[7],'wb').write(BASE.tobytes()); sys.exit()
S=[Srv() for _ in range(N)]
CARET=(int(W*.2),int(H*.3),4,30)
blinking=set()
def blinker():
    n=0
    while True:
        time.sleep(.5); n+=1
        for i in list(blinking):
            a=BASE[CARET[1]:CARET[1]+CARET[3],CARET[0]:CARET[0]+CARET[2]].copy()
            if n%2: a[:]=0
            S[i].paint(CARET,a)
threading.Thread(target=blinker,daemon=True).start()
ticking=set()
def ticker():
    n=0
    while True:
        time.sleep(1); n+=1
        for i in list(ticking): S[i].paint(CLOCK,clock_img(n))
threading.Thread(target=ticker,daemon=True).start()
ctl=socket.create_server(("127.0.0.1",CTL)); print(json.dumps([s.port for s in S]),flush=True)
while True:
    c,_=ctl.accept(); q=json.loads(c.makefile().readline()); s=S[q.get("i",0)]; r={}
    if q["op"]=="stats": r=dict(bytes=s.bytes,reqs=len(s.reqs),full=sum(1 for a in s.reqs if a[1]==0),inputs=s.inputs,last_input=s.input_at[-1] if s.input_at else 0,first_inputs=s.input_at[-3:],conn=s.conn,last=s.reqs[-6:])
    elif q["op"]=="tick": (ticking.add if q["on"] else ticking.discard)(q["i"])
    elif q["op"]=="blink": (blinking.add if q["on"] else blinking.discard)(q["i"])
    elif q["op"]=="drop": s.live.shutdown(socket.SHUT_RDWR)
    elif q["op"]=="clock": s.paint(CLOCK,clock_img(q["n"]))
    c.sendall(json.dumps(r).encode()); c.close()
