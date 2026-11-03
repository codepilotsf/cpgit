#!/usr/bin/env python3
"""Real bounded-filesystem and cgroup failures on the authorized rehearsal VM."""
import argparse
import errno
import json
import os
from pathlib import Path
import pwd
import subprocess
import time
import tomllib
import uuid


def run(args,expected=0):
    p=subprocess.run([str(a) for a in args],capture_output=True,text=True,timeout=90)
    if expected is not None:assert p.returncode==expected,(args[0],p.returncode,p.stderr[:500])
    return p


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--confirm-disposable-target',action='store_true',required=True)
    args=parser.parse_args()
    assert os.geteuid()==0
    assert 'ListenAddress 127.0.0.1' in Path('/etc/gitsvc/sshd_config').read_text(),'requires a loopback-only rehearsal configuration'
    state=json.loads(Path('/etc/gitsvc/rehearsal-install.json').read_text())
    assert state['purpose']=='cpgit-isolated-rehearsal'
    cfg=tomllib.loads(Path('/etc/gitsvc/config.toml').read_text());data=Path(cfg['data_root'])
    assert os.path.ismount(data) and data.stat().st_dev!=Path('/').stat().st_dev
    assert (data/'.volume-id').read_text().strip()==state['volume_id']
    report={'started_at':int(time.time()),'checks':[]}
    def passed(label,details=None):
        report['checks'].append({'name':label,'details':details})
        args.report.write_text(json.dumps(report,indent=2)+'\n')
        print('PASS: '+label,flush=True)
    # Project quota applies to a private test subtree, not policy or repositories.
    project=500000+uuid.uuid4().int%100000
    quota_dir=data/('.rehearsal-quota-'+str(uuid.uuid4()));quota_dir.mkdir(mode=0o770)
    os.chown(quota_dir,pwd.getpwnam('git').pw_uid,pwd.getpwnam('git').pw_gid)
    try:
        run(['chattr','-p',str(project),'+P',quota_dir])
        run(['setquota','-P',str(project),'0','512','0','0',data])
        code="import os,errno,sys; f=os.open(sys.argv[1],os.O_CREAT|os.O_EXCL|os.O_WRONLY,0o600)\ntry:\n os.posix_fallocate(f,0,2*1024*1024)\nexcept OSError as e:\n print(e.errno);sys.exit(0 if e.errno==errno.EDQUOT else 2)\nelse:sys.exit(3)\nfinally:os.close(f)"
        result=run(['runuser','-u','git','--','python3','-c',code,quota_dir/'probe'])
        assert result.stdout.strip()==str(errno.EDQUOT)
        passed('real EDQUOT under the Git UID on the mounted data filesystem',{'hard_limit_kib':512,'errno':errno.EDQUOT})
    finally:
        if (quota_dir/'probe').exists():(quota_dir/'probe').unlink()
        run(['setquota','-P',str(project),'0','0','0','0',data])
        quota_dir.rmdir()
    # Only allocate within the verified bounded filesystem, never its backing file.
    filler=data/('.rehearsal-space-'+str(uuid.uuid4()))
    token=data/'control/rehearsal-operator-token'
    cli=['runuser','-u','gitctl','--','/usr/local/bin/gitsvc']
    fd=os.open(filler,os.O_CREAT|os.O_EXCL|os.O_RDWR|os.O_NOFOLLOW,0o600)
    try:
        available=os.statvfs(data).f_bavail*os.statvfs(data).f_frsize
        reserve=4*1024*1024
        os.posix_fallocate(fd,0,available-reserve)
        offset=available-reserve
        while True:
            try:os.posix_fallocate(fd,offset,4096);offset+=4096
            except OSError as error:
                assert error.errno==errno.ENOSPC,error
                break
        assert os.statvfs(data).f_bavail==0
        ready=run(cli+['status','--token-file',token],expected=None)
        assert ready.returncode!=0 and '503' in ready.stderr,ready.stderr
        creation=run(cli+['api','POST','/v1/repositories','--token-file',token,'--idempotency-key',str(uuid.uuid4()),'--json','{"name":"must not provision while full"}'],expected=None)
        assert creation.returncode!=0 and '503' in creation.stderr,creation.stderr
        passed('real ENOSPC on the bounded data volume rejects readiness and new provisioning',{'errno':errno.ENOSPC,'os_free_bytes':os.statvfs('/').f_bavail*os.statvfs('/').f_frsize})
    finally:
        os.close(fd);filler.unlink()
    status=json.loads(run(cli+['status','--token-file',token]).stdout)
    assert status['ready']
    passed('service recovers after removing only its proven rehearsal filler')
    # Isolated child unit: no daemon/SSH worker is deliberately OOM-killed.
    unit='cpgit-rehearsal-oom-'+uuid.uuid4().hex[:8]
    code="p=bytearray(128*1024*1024)\nfor i in range(0,len(p),4096):p[i]=1"
    result=run(['systemd-run','--quiet','--wait','--unit='+unit,'--slice=gitsvc.slice','--property=MemoryMax=32M','--property=MemorySwapMax=0','--property=OOMPolicy=stop','/usr/bin/python3','-c',code],expected=None)
    assert result.returncode!=0
    details=dict(line.split('=',1) for line in run(['systemctl','show',unit,'-p','Result','-p','MemoryPeak','-p','ExecMainStatus']).stdout.splitlines())
    assert details['Result']=='oom-kill',details
    run(['systemctl','is-active','--quiet','gitsvc.service','gitsvc-ssh.service'])
    assert json.loads(run(cli+['status','--token-file',token]).stdout)['ready']
    passed('cgroup OOM is contained to the disposable child; daemon and SSH survive',details)
    run(['systemctl','reset-failed',unit])
    report['finished_at']=int(time.time());args.report.write_text(json.dumps(report,indent=2)+'\n')

if __name__=='__main__':main()
