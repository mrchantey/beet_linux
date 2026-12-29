import json,sys
s=[]
def st(*a): s.extend(a)
none,one='shows:404040','shows:2060c0'
st('key:alt-o','key:ret',none,'key:1',one)
st("type:export SYSTEMD_PAGER=cat; state() { echo state-$1-$(systemctl is-active beet-holder)-$(systemctl show -P NRestarts beet-holder)-$(systemctl show -P NRestarts beet-runtime)-$(pidof counter | wc -w); }")
st('type:systemctl kill -s KILL beet-holder; sleep 8; state killed','wait:^state-killed','screenshot:holder-killed')
st('key:alt-o','key:ret','type:sleep 6; state reopened','wait:^state-reopened','screenshot:reopened','key:2','type:sleep 2; echo typed-$((40+2))','wait:^typed-42','screenshot:reopened-typed')
st('type:journalctl -b --no-pager -u beet-holder -u beet-runtime | grep -v "shown in" | tail -25; echo done-$((40+2))','wait:^done-42')
json.dump(s,open(sys.argv[1],'w'))
