# vmrun.py <image> <steps.json>: a guest driven by steps, with the pins its board declares, run from beet_linux
import json,re,subprocess,sys,os
image,steps=sys.argv[1:3]
env=dict(os.environ)
for l in open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'pins.env')):
    k,v=l.rstrip('\n').split('=',1); env[k]=v
a=['images/vm.sh','virt',image,'--append','systemd.debug_shell=ttyAMA0']
for s in json.load(open(steps)): a+=['--step',s]
sys.exit(subprocess.call(a,env=env,cwd=subprocess.check_output(['git','rev-parse','--show-toplevel'],text=True).strip()))
