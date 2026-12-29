# steps for the shell image: the fixture shown in its terminal, then what it costs
import base64,json,sys
fx,name=sys.argv[1:3]
events=[json.loads(l) for l in open(f'{fx}/nano.cast')][1:]
marks=[e for e in events]
out=''.join(e[2] for e in events if e[1]=='o' and e[0]<=int(sys.argv[3]))
data=base64.b64encode(out.encode()).decode()
steps=[]
t=lambda x: steps.append('type:'+x); w=lambda x: steps.append('wait:'+x); k=lambda x: steps.append('key:'+x)
KEY={' ':'spc','/':'slash','.':'dot','-':'minus',';':'semicolon'}
def line(x):
    for c in x: k(KEY.get(c,c))
    k('ret')
for x in ('alt-o','tab','ret'): k(x)
t('''shellp() { for p in $(pidof bash); do grep -q "^Uid:.$(id -u beet)" /proc/$p/status && echo $p; done | sort -n | tail -1; }''')
t('until [ -n "$(shellp)" ]; do sleep 1; done; sleep 3; tmp=/proc/$(shellp)/root/tmp; ls -ld $tmp; echo opened-$((40+2))'); w('^opened-42')
line('touch /tmp/a /tmp/b /tmp/nano /tmp/big'); t('sleep 1'); t(': >/run/f')
for i in range(0,len(data),900): t(f'printf %s {data[i:i+900]} >>/run/f')
t('base64 -d /run/f >$tmp/nano; wc -c $tmp/nano; echo laid-$((40+2))'); w('^laid-42')
t('''echo 'cat /tmp/nano; sleep 1000' >$tmp/a; echo 's=$EPOCHREALTIME; cat /tmp/big; e=$EPOCHREALTIME; echo $(( ${e/./} - ${s/./} )) >/tmp/took' >$tmp/b; echo wrote-$((40+2))'''); w('^wrote-42')
line('bash /tmp/a'); t('sleep 4; echo drawn-$((40+2))'); w('^drawn-42'); steps.append('screenshot:fixture')
k('ctrl-c')
# idle: thirty seconds of a shell at its prompt
use='for u in beet-runtime beet-holder; do echo cost-$1-$u $(grep usage_usec /sys/fs/cgroup/system.slice/$u.service/cpu.stat | cut -d" " -f2) $(cat /sys/fs/cgroup/system.slice/$u.service/memory.current /sys/fs/cgroup/system.slice/$u.service/memory.peak); done'
t('cost() { '+use+'; free -k | grep Mem; }'); t('sleep 5; cost idle0; sleep 30; cost idle1; echo idled-$((40+2))'); w('^idled-42')
# scrolling: 4 MB of lines, as fast as they are taken
t('''awk "BEGIN { for (i = 0; i < 60000; i++) print i, \\"the quick brown beet jumps over the lazy borscht, bowl after bowl\\" }" >$tmp/big; ls -l $tmp/big; echo big-$((40+2))'''); w('^big-42')
line('bash /tmp/b'); t('cost scroll0; until [ -s $tmp/took ]; do sleep 1; done; echo took $(cat $tmp/took); cost scroll1; echo scrolled-$((40+2))'); w('^scrolled-42'); steps.append('screenshot:scrolled')
json.dump(steps,open(sys.argv[4],'w')); print(len(steps),len(data))
