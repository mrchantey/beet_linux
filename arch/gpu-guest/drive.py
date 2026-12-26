# drive.py <mode of the run> : boots with the arguments after, sending each `MON ..` line to the monitor
import os,socket,subprocess,sys,time
S=os.environ['GUEST']
log=S+'/serial.log'
if os.path.exists(log): os.remove(log)
limit=int(os.environ.get('T','400'))
p=subprocess.Popen(['bash',S+'/boot.sh',str(limit),*sys.argv[1:]],stdout=open(S+'/qemu.log','w'),stderr=subprocess.STDOUT,start_new_session=True)
seen=0; end=time.time()+limit; sock=None
while p.poll() is None and time.time()<end:
    time.sleep(0.1)
    try: text=open(log,errors='replace').read()
    except FileNotFoundError: continue
    lines=text.split('\n')[:-1]
    for line in lines[seen:]:
        if line.startswith('MON '):
            if sock is None:
                sock=socket.socket(socket.AF_UNIX); sock.connect(S+'/mon')
            sock.sendall((line[4:].strip()+'\n').encode())
    seen=len(lines)
p.wait()
print(open(log,errors='replace').read())
