#!/usr/bin/env python3
"""Read-only socket isolation checks on the authorized deployment rehearsal."""
import argparse
import json
import os
from pathlib import Path
import subprocess

parser=argparse.ArgumentParser()
parser.add_argument('--confirm-disposable-target',action='store_true',required=True)
parser.parse_args()
assert os.geteuid()==0
assert 'ListenAddress 127.0.0.1' in Path('/etc/gitsvc/sshd_config').read_text(),'requires a loopback-only rehearsal configuration'
assert json.loads(Path('/etc/gitsvc/rehearsal-install.json').read_text())['purpose']=='cpgit-isolated-rehearsal'
code="""import http.client,socket,sys
s=socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
conn=http.client.HTTPConnection('localhost')
conn.sock=s
conn.request('POST','/admit','{}',{'Content-Type':'application/json'})
response=conn.getresponse()
print(response.status)
response.read()
"""
for account,name in [('git','management'),('gitlookup','management'),('gitlookup','sessions'),('git','lookup')]:
    result=subprocess.run(['runuser','-u',account,'--','/usr/bin/python3','-c',code,f'/run/gitsvc/{name}.sock'],capture_output=True,text=True)
    assert result.returncode!=0 and 'PermissionError' in result.stderr,(account,name,result.returncode)
    print(f'PASS: {account} cannot connect to {name} socket')
for name in ['sessions','lookup']:
    result=subprocess.run(['runuser','-u','gitctl','--','/usr/bin/python3','-c',code,f'/run/gitsvc/{name}.sock'],capture_output=True,text=True,check=True)
    assert result.stdout.strip()=='403',result.stdout
    print(f'PASS: {name} checks peer UID even for its filesystem owner')
