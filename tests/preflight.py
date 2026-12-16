#!/usr/bin/env python3
"""Source-size rejection must happen before an import artifact is created."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

root=Path(__file__).resolve().parents[1]
with tempfile.TemporaryDirectory(prefix='cpgit-preflight-') as tmp:
    tmp=Path(tmp);repo=tmp/'source'
    def run(args):return subprocess.run([str(a) for a in args],check=True,capture_output=True,text=True)
    run(['git','init','-b','main',repo])
    run(['git','-C',repo,'config','user.name','Preflight'])
    run(['git','-C',repo,'config','user.email','preflight@example.invalid'])
    (repo/'sample').write_bytes(b'x'*2048)
    run(['git','-C',repo,'add','.'])
    run(['git','-C',repo,'-c','commit.gpgsign=false','commit','-m','disposable fixture'])
    helper=[sys.executable,root/'scripts/prepare-rehearsal-bundle.py',repo/'.git']
    rejected=tmp/'rejected'
    p=subprocess.run([str(a) for a in helper+[rejected,'--name','Fixture','--max-blob-bytes','1024']],capture_output=True,text=True)
    assert p.returncode!=0 and '2048 bytes exceeds' in p.stderr
    assert not rejected.exists(),'oversized input produced an artifact'
    accepted=tmp/'accepted'
    run(helper+[accepted,'--name','Fixture','--max-blob-bytes','4096'])
    inventory=json.loads((accepted/'inventory.json').read_text())
    assert inventory['largest_blob_bytes']==2048 and inventory['supported_refs']==1
    run(['git','--git-dir='+str(repo/'.git'),'bundle','verify',accepted/'bundle'])
    run(['git','-C',repo,'config','remote.origin.promisor','true'])
    refused=tmp/'partial'
    result=subprocess.run([*helper,refused,'--name','Fixture'],capture_output=True,text=True)
    assert result.returncode and 'unsupported source repository configuration' in result.stderr
    assert not refused.exists()
    print('PASS: source preflight rejects oversized objects before writing an artifact and verifies allowed bundles')
