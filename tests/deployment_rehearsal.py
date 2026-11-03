#!/usr/bin/env python3
"""Run only as root on the explicitly authorized disposable rehearsal server."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import pwd
import socket
import subprocess
import tempfile
import time
import tomllib
import uuid

BIN='/usr/local/bin/gitsvc'
TOKEN='/var/lib/gitsvc/control/rehearsal-operator-token'


def command(args, *, cwd=None, env=None, expected=True, timeout=120):
    p=subprocess.run([str(a) for a in args],cwd=cwd,env=env,capture_output=True,text=True,timeout=timeout)
    if (p.returncode==0)!=expected:
        # Command input can contain public keys; never echo argument vectors/bodies.
        raise AssertionError(f'{args[0]} returned {p.returncode}: {p.stderr[:1500]}')
    return p


def api(method,path,body=None,version=None,key=None):
    args=['runuser','-u','gitctl','--',BIN,'api',method,path,'--token-file',TOKEN,'--json',json.dumps(body or {})]
    if version is not None:args+=['--if-match',str(version)]
    if key is not None:args+=['--idempotency-key',key]
    return json.loads(command(args).stdout)


def wait(operation, timeout=1200):
    started=time.monotonic()
    while time.monotonic()-started<timeout:
        result=api('GET','/v1/operations/'+operation)
        if result['status'] in ('completed','failed'):
            assert result['status']=='completed',result
            return result
        time.sleep(.5)
    raise AssertionError('operation deadline exceeded')


def statistics():
    result={}
    for unit in ['gitsvc.service','gitsvc-ssh.service','gitsvc.slice']:
        out=command(['systemctl','show',unit,'-p','MemoryCurrent','-p','MemoryPeak','-p','CPUUsageNSec','-p','ControlGroup']).stdout
        fields=dict(row.split('=',1) for row in out.splitlines())
        for key in ['MemoryCurrent','MemoryPeak','CPUUsageNSec']:
            fields[key]=int(fields[key]) if fields.get(key,'').isdigit() else fields.get(key)
        cgroup=Path('/sys/fs/cgroup'+fields['ControlGroup'])
        if (cgroup/'memory.events').exists():fields['memory_events']=dict((k,int(v)) for k,v in (line.split() for line in (cgroup/'memory.events').read_text().splitlines()))
        result[unit]=fields
    result['meminfo']={line.split(':')[0]:line.split(':')[1].strip() for line in Path('/proc/meminfo').read_text().splitlines() if line.startswith(('MemTotal:','MemAvailable:','SwapTotal:'))}
    return result


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--artifact',type=Path)
    parser.add_argument('--source-name')
    parser.add_argument('--report',type=Path,required=True)
    parser.add_argument('--confirm-disposable-target',action='store_true',required=True)
    args=parser.parse_args()
    assert os.geteuid()==0
    assert 'ListenAddress 127.0.0.1' in Path('/etc/gitsvc/sshd_config').read_text(),'requires a loopback-only rehearsal configuration'
    config=tomllib.loads(Path('/etc/gitsvc/config.toml').read_text())
    assert config['development'] is False
    data=Path(config['data_root'])
    assert os.path.ismount(data) and data.stat().st_dev!=Path('/').stat().st_dev
    assert (data/'.volume-id').read_text().strip()==config['volume_id']
    report={'started_at':int(time.time()),'checks':[],'before':statistics(),'source':None}
    def passed(name):
        report['checks'].append(name)
        args.report.write_text(json.dumps(report,indent=2)+'\n')
        print('PASS: '+name,flush=True)
    status=json.loads(command(['runuser','-u','gitctl','--',BIN,'status','--token-file',TOKEN]).stdout)
    assert status['ready'];passed('production daemon readiness with real policy UID')
    for account in ['git','gitlookup']:
        command(['runuser','-u',account,'--','test','-r',str(data/'control/service.sqlite3')],expected=False)
        command(['runuser','-u',account,'--','test','-w','/etc/gitsvc/config.toml'],expected=False)
        command(['runuser','-u',account,'--','test','-w',BIN],expected=False)
        command(['runuser','-u',account,'--','test','-w','/usr/local/libexec/gitsvc/hooks'],expected=False)
    command(['runuser','-u','gitlookup','--','test','-r',str(data/'repos')],expected=False)
    command(['runuser','-u','git','--','test','-w',str(data/'repos')],expected=False)
    command(['runuser','-u','git','--','test','-r',str(data/'ssh-host-keys/ssh_host_ed25519_key')],expected=False)
    passed('separate daemon/Git/lookup OS permissions')
    users=[];repos=[];keys=[]
    try:
        with tempfile.TemporaryDirectory(prefix='cpgit-production-',dir='/var/tmp') as tmp:
            tmp=Path(tmp)
            identities={}
            for name in ['writer','reader','outsider']:
                uid=api('POST','/v1/users',{'display_name':'Rehearsal '+name+' '+str(uuid.uuid4())})['id'];users.append(uid)
                key=tmp/name;command(['ssh-keygen','-q','-t','ed25519','-N','','-f',key])
                kid=api('POST',f'/v1/users/{uid}/keys',{'label':'disposable rehearsal','public_key':key.with_suffix('.pub').read_text().strip()})['id'];keys.append(kid)
                identities[name]=(uid,key,kid)
            hostpub=(data/'ssh-host-keys/ssh_host_ed25519_key.pub').read_text().split()
            known=tmp/'known_hosts';known.write_text('[127.0.0.1]:2222 '+' '.join(hostpub[:2])+'\n')
            ssh=['ssh','-p','2222','-o','BatchMode=yes','-o','StrictHostKeyChecking=yes','-o','UserKnownHostsFile='+str(known),'-o','IdentitiesOnly=yes','-o','ConnectTimeout=10']
            def env(name):
                import shlex
                return {**os.environ,'GIT_SSH_COMMAND':shlex.join(ssh+['-i',str(identities[name][1])])}
            def raw(name, original, expected=True):return command(ssh+['-i',identities[name][1],'git@127.0.0.1',original],expected=expected)
            raw('writer','')
            for invalid in ['id','git-upload-pack /etc/passwd','git-receive-pack ../../etc/passwd','git-upload-pack $(id)','git-upload-archive repos/test.git']:
                raw('writer',invalid,expected=False)
            passed('real per-key forced command through installed restricted login shell')
            created=api('POST','/v1/repositories',{'name':'Disposable production-boundary rehearsal'},key=str(uuid.uuid4()));wait(created['operation_id']);repo=created['repository_id'];repos.append(repo)
            current=api('GET','/v1/repositories/'+repo)
            api('PUT',f'/v1/repositories/{repo}/memberships',{'memberships':[{'user_id':identities['writer'][0],'role':'writer'},{'user_id':identities['reader'][0],'role':'reader'}]},version=current['version'])
            url=f'ssh://git@127.0.0.1:2222/repos/{repo}.git'
            work=tmp/'work';command(['git','init','-b','main',work]);command(['git','config','user.name','Rehearsal'],cwd=work);command(['git','config','user.email','rehearsal@example.invalid'],cwd=work)
            (work/'hello').write_text('disposable rehearsal\n');command(['git','add','.'],cwd=work);command(['git','commit','-m','disposable'],cwd=work)
            command(['git','push',url,'main'],cwd=work,env=env('writer'))
            command(['git','clone',url,tmp/'reader-clone'],env=env('reader'))
            command(['git','push',url,'HEAD:refs/heads/denied'],cwd=work,env=env('reader'),expected=False)
            command(['git','ls-remote',url],env=env('outsider'),expected=False)
            passed('native Git push/clone and reader/nonmember denial across OS accounts')
            for action in ['archive','delete','restore','unarchive']:
                current=api('GET','/v1/repositories/'+repo)
                wait(api('POST',f'/v1/repositories/{repo}/{action}',version=current['version'],key=str(uuid.uuid4()))['operation_id'])
            before=hashlib.sha256((data/'ssh-host-keys/ssh_host_ed25519_key').read_bytes()).hexdigest()
            command(['systemctl','stop','gitsvc-ssh.service']);command(['systemctl','restart','gitsvc.service']);command(['systemctl','start','gitsvc-ssh.service'])
            for _ in range(100):
                try:
                    with socket.create_connection(('127.0.0.1',2222),timeout=.1):break
                except OSError:time.sleep(.05)
            else:raise AssertionError('restarted SSH listener never became ready')
            assert hashlib.sha256((data/'ssh-host-keys/ssh_host_ed25519_key').read_bytes()).hexdigest()==before
            command(['git','ls-remote',url],env=env('reader'))
            passed('lifecycle and service restart preserve data and SSH host identity')
            if args.artifact:
                assert args.source_name,'name the approved source explicitly'
                manifest=json.loads((args.artifact/'manifest.json').read_text())
                report['source']={'name':args.source_name,'bundle_bytes':manifest['bundle_bytes'],'sha256':manifest['bundle_sha256'],'ref_count':len(manifest['refs'])}
                started=time.monotonic()
                staged=json.loads(command(['runuser','-u','gitctl','--',BIN,'stage',args.artifact/'bundle',args.artifact/'manifest.json','--token-file',TOKEN],timeout=1200).stdout)
                created=api('POST','/v1/imports',{'upload_id':staged['upload_id']},key=str(uuid.uuid4()));repo=created['repository_id'];repos.append(repo);wait(created['operation_id'])
                report['source']['import_seconds']=round(time.monotonic()-started,2)
                current=api('GET','/v1/repositories/'+repo)
                api('PUT',f'/v1/repositories/{repo}/memberships',{'memberships':[{'user_id':identities['reader'][0],'role':'reader'}]},version=current['version'])
                url=f'ssh://git@127.0.0.1:2222/repos/{repo}.git'
                started=time.monotonic();clone=tmp/'source-mirror'
                command(['git','clone','--mirror',url,clone],env=env('reader'),timeout=1200)
                report['source']['clone_seconds']=round(time.monotonic()-started,2)
                command(['git','--git-dir='+str(clone),'fsck','--full','--strict'],timeout=1200)
                refs={name:oid for name,oid in (line.split(' ') for line in command(['git','--git-dir='+str(clone),'for-each-ref','--format=%(refname) %(objectname)']).stdout.splitlines())}
                assert refs==manifest['refs'],'exact supported refs differ'
                export=api('POST',f'/v1/repositories/{repo}/exports',key=str(uuid.uuid4()))['operation_id'];started=time.monotonic();wait(export)
                report['source']['export_seconds']=round(time.monotonic()-started,2)
                exported=json.loads((data/'exports'/export/'manifest.json').read_text())
                assert exported['refs']==manifest['refs']
                command(['runuser','-u','gitctl','--','git','--git-dir='+str(data/'repos'/repo[:2]/(repo+'.git')),'bundle','verify',str(data/'exports'/export/'bundle')],timeout=1200)
                report['source']['repository_id']=repo
                report['source']['export_id']=export
                passed('approved source import, fresh SSH mirror clone, integrity and export ref parity')
            report['after']=statistics()
    finally:
        # Keep audit/retained repository bytes; revoke only these disposable credentials.
        cleanup_failures=[]
        for key in keys:
            try:api('POST',f'/v1/keys/{key}/revoke')
            except Exception:cleanup_failures.append('key revocation: '+key)
        for uid in users:
            try:api('PATCH','/v1/users/'+uid,{'enabled':False},version=1)
            except Exception:cleanup_failures.append('user disable: '+uid)
        for repo in repos:
            try:
                current=api('GET','/v1/repositories/'+repo)
                if current['state'] in ('active','archived'):
                    wait(api('POST',f'/v1/repositories/{repo}/delete',version=current['version'],key=str(uuid.uuid4()))['operation_id'])
            except Exception:cleanup_failures.append('repository soft delete: '+repo)
        report['cleanup_failures']=cleanup_failures
        report['finished_at']=int(time.time());report['final']=statistics()
        args.report.write_text(json.dumps(report,indent=2)+'\n')
        if cleanup_failures:raise AssertionError('Rehearsal cleanup needs operator recovery: '+', '.join(cleanup_failures))

if __name__=='__main__':main()
