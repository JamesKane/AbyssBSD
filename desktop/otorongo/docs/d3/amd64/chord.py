import socket,json,time,sys
s=socket.socket(socket.AF_UNIX);s.connect("/run/user/1000/d3-amd64.qmp");f=s.makefile("rw");f.readline()
def c(n,**a):
    f.write(json.dumps({"execute":n,"arguments":a})+"\n");f.flush()
    while True:
        r=json.loads(f.readline())
        if "return" in r or "error" in r:return r
c("qmp_capabilities")
keys=sys.argv[1:]
for k in keys:
    c("input-send-event",device="video0",events=[{"type":"key","data":{"down":True,"key":{"type":"qcode","data":k}}}]);time.sleep(0.3)
time.sleep(0.3)
for k in reversed(keys):
    c("input-send-event",device="video0",events=[{"type":"key","data":{"down":False,"key":{"type":"qcode","data":k}}}]);time.sleep(0.2)
