#!/usr/bin/env python3
"""Disposable real Git/OpenSSH tests. Never uses production keys or repositories."""
import base64
import fcntl
import getpass
import http.client
import json
import os
from pathlib import Path
import shlex
import socket
import sqlite3
import subprocess
import tempfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target/debug/gitsvc'


def run(args, *, env=None, cwd=None, ok=True):
    p = subprocess.run([str(a) for a in args], env=env, cwd=cwd, capture_output=True, text=True, timeout=30)
    if ok and p.returncode:
        raise AssertionError(f'{args}: {p.returncode}\n{p.stderr}')
    if not ok:
        assert p.returncode != 0, f'unexpected success: {args}'
    return p


class Service:
    def __init__(self, root):
        self.root = root
        self.cfg = root/'config.toml'
        self.cfg.write_text(f'''data_root = "{root}/data"
runtime_root = "{root}/run"
executable = "{BIN}"
hooks = "{root}/hooks"
git_uid = {os.getuid()}
lookup_uid = {os.getuid()}
development = true
minimum_free_bytes = 0
minimum_free_percent = 0
minimum_free_inodes = 0
max_blob_bytes = 4096
max_receive_pack_bytes = 65536
default_repository_bytes = 10485760
receive_timeout_seconds = 30
git_idle_seconds = 5
''')
        bootstrap = json.loads(self.cli('init').stdout)
        self.operator = bootstrap['user_id']
        self.token = bootstrap['token']
        self.token_file = root/'operator-token'
        self.token_file.write_text(self.token)
        self.token_file.chmod(0o600)
        self.cli('install-hooks')
        self.log = open(root/'service.log','w+')
        self.daemon = None
        self.start()

    def cli(self, *args, **kw):
        return run([BIN, '--config', self.cfg, *args], **kw)

    def start(self):
        self.daemon = subprocess.Popen([str(BIN),'--config',str(self.cfg),'serve'], stdout=self.log, stderr=self.log)
        for _ in range(100):
            try:
                if self.api('GET','/v1/health/ready')[0] == 200:
                    return
            except (OSError, http.client.HTTPException):
                pass
            if self.daemon.poll() is not None:
                self.log.flush()
                raise AssertionError((self.root/'service.log').read_text())
            time.sleep(.05)
        raise AssertionError('daemon startup timed out')

    def stop(self, kill=False):
        if self.daemon and self.daemon.poll() is None:
            self.daemon.kill() if kill else self.daemon.terminate()
            self.daemon.wait(timeout=15)

    def api(self, method, path, body=None, version=None, key=None, token=None, expected=None):
        sock = socket.socket(socket.AF_UNIX)
        sock.settimeout(15)
        sock.connect(str(self.root/'run/management.sock'))
        conn = http.client.HTTPConnection('localhost')
        conn.sock = sock
        headers = {'Authorization':'Bearer '+(token or self.token),'Content-Type':'application/json'}
        if version is not None: headers['If-Match'] = f'"{version}"'
        if key is not None: headers['Idempotency-Key'] = key
        conn.request(method,path,json.dumps(body or {}),headers)
        res = conn.getresponse()
        status, value = res.status, json.loads(res.read())
        conn.close()
        if expected is not None: assert status == expected, (method,path,status,value)
        return status,value

    def request(self, method, path, body=None, **kw):
        status,value = self.api(method,path,body,**kw)
        assert status < 400, (method,path,status,value)
        return value

    def wait(self, op):
        for _ in range(200):
            result = self.request('GET','/v1/operations/'+op)
            if result['status'] in ('completed','failed'):
                assert result['status'] == 'completed', result
                return result
            time.sleep(.05)
        raise AssertionError('operation timed out: '+op)

    def wait_failed(self, op):
        for _ in range(200):
            result = self.request('GET','/v1/operations/'+op)
            if result['status'] in ('completed','failed'):
                assert result['status'] == 'failed', result
                return result
            time.sleep(.05)
        raise AssertionError('operation timed out: '+op)

    def provision(self, name='Disposable', **kw):
        body={'name':name,**kw}
        key=str(uuid.uuid4())
        result=self.request('POST','/v1/repositories',body,key=key)
        assert self.request('POST','/v1/repositories',body,key=key)==result
        self.api('POST','/v1/repositories',{'name':'different'},key=key,expected=409)
        self.wait(result['operation_id'])
        return result['repository_id']

    def identity(self, name):
        uid=self.request('POST','/v1/users',{'display_name':name})['id']
        path=self.root/name
        run(['ssh-keygen','-q','-t','ed25519','-N','','-f',path])
        key=self.request('POST',f'/v1/users/{uid}/keys',{'label':name,'public_key':path.with_suffix('.pub').read_text().strip()})['id']
        return uid,key,path

    def acl(self, repo, entries):
        r=self.request('GET','/v1/repositories/'+repo)
        return self.request('PUT',f'/v1/repositories/{repo}/memberships',{'memberships':[{'user_id':uid,'role':role} for uid,role in entries]},version=r['version'])

    def transition(self, repo, action):
        r=self.request('GET','/v1/repositories/'+repo)
        result=self.request('POST',f'/v1/repositories/{repo}/{action}',version=r['version'],key=str(uuid.uuid4()))
        self.wait(result['operation_id'])


def integration(root):
    s=Service(root)
    sshd=None
    try:
        repo=s.provision()
        metadata=s.request('GET','/v1/repositories/'+repo)
        assert metadata['clone_name']=='disposable'
        assert metadata['ssh_url']=='ssh://git@git.example.com/disposable.git'
        current=s.request('PATCH','/v1/repositories/'+repo,{'name':'New display name'},version=metadata['version'])
        assert s.request('GET','/v1/repositories/'+repo)['ssh_url']==metadata['ssh_url']
        for name in ['../escape','Uppercase','name.git','-bad','bad-','a/b','a%2fb','', 'x'*81]:
            s.api('POST','/v1/repositories',{'name':'Invalid route','clone_name':name},key=str(uuid.uuid4()),expected=422)
        s.api('POST','/v1/repositories',{'name':'Conflicting route','clone_name':'disposable'},key=str(uuid.uuid4()),expected=409)
        s.api('POST','/v1/repositories',{'name':'Wrong type','clone_name':1},key=str(uuid.uuid4()),expected=422)
        s.api('PATCH','/v1/repositories/'+repo,{'clone_name':'invalid/path'},version=current['version'],expected=422)
        named=s.provision('Different display',clone_name='cpgit')
        assert s.request('GET','/v1/repositories/'+named)['clone_name']=='cpgit'
        writer,wkey,wpath=s.identity('writer')
        reader,rkey,rpath=s.identity('reader')
        outsider,okey,opath=s.identity('outsider')
        s.acl(repo,[(writer,'writer'),(reader,'reader')])
        public=wpath.with_suffix('.pub').read_text().strip()
        s.api('POST',f'/v1/users/{reader}/keys',{'label':'duplicate','public_key':public},expected=409)
        s.api('POST',f'/v1/users/{reader}/keys',{'label':'options','public_key':'command="id" '+public},expected=422)
        s.api('PATCH','/v1/repositories/'+repo,{'name':'stale'},version=0,expected=412)
        s.api('POST','/v1/repositories',{'name':'no-key'},expected=400)
        s.api('POST','/v1/tokens',{'user_id':s.operator,'scopes':['admin'],'repositories':[repo]},expected=422)
        limited=s.request('POST','/v1/tokens',{'user_id':outsider,'scopes':['read']})['token']
        s.api('GET','/v1/repositories/'+repo,token=limited,expected=404)
        s.api('GET','/v1/repositories/'+str(uuid.uuid4()),token=limited,expected=404)
        with sqlite3.connect(root/'data/control/service.sqlite3') as db:
            db.execute("UPDATE admission_usage SET used=? WHERE class='receipt:user' AND subject=?",(32<<20,s.operator))
            assert db.total_changes==1
        patch={'name':'not committed'}
        meta=s.request('GET','/v1/repositories/'+repo)
        s.api('PATCH','/v1/repositories/'+repo,patch,version=meta['version'],key='over-budget',expected=429)
        assert s.request('GET','/v1/repositories/'+repo)['name']==meta['name']
        with db:
            db.execute("UPDATE admission_usage SET day=day-1 WHERE class='receipt:user' AND subject=?",(s.operator,))
        db.close()
        print('PASS: policy, duplicate keys, versions, idempotency, private metadata',flush=True)

        # Rootless sshd uses the host account's existing login shell. The generated
        # per-key command enters the exact Rust restricted parser through this fixed
        # executable; production installs gitsvc-login as the account shell.
        bindir=root/'bin';bindir.mkdir()
        entry=bindir/'gitsvc-session'
        entry.write_text('#!/usr/bin/python3\nimport os,sys\nos.execv('+repr(str(BIN))+',['+repr(str(BIN))+',"--config",'+repr(str(s.cfg))+',"restricted-login","-c","gitsvc-session "+sys.argv[1]])\n')
        entry.chmod(0o700)
        hostkey=root/'hostkey';run(['ssh-keygen','-q','-t','ed25519','-N','','-f',hostkey])
        with socket.socket() as listener:
            listener.bind(('127.0.0.1',0));port=listener.getsockname()[1]
        sshcfg=root/'sshd_config'
        shared=((ROOT/'packaging/sshd_git.conf').read_text()
                .replace('Match User git', 'Match User '+getpass.getuser())
                .replace('/usr/local/bin/gitsvc authorized-key %t %k',f'/usr/bin/env {BIN} --config {s.cfg} authorized-key %t %k')
                .replace('AuthorizedKeysCommandUser gitlookup','AuthorizedKeysCommandUser '+getpass.getuser()))
        sshcfg.write_text(f'''Port {port}
ListenAddress 127.0.0.1
HostKey {hostkey}
PidFile {root}/sshd.pid
AuthorizedKeysFile none
AuthorizedKeysCommand /usr/bin/env {BIN} --config {s.cfg} authorized-key %t %k
AuthorizedKeysCommandUser {getpass.getuser()}
AuthenticationMethods publickey
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PermitRootLogin no
PermitTTY no
AllowTcpForwarding no
AllowStreamLocalForwarding no
AllowAgentForwarding no
X11Forwarding no
PermitTunnel no
PermitUserRC no
PermitUserEnvironment no
SetEnv PATH={bindir}:/usr/bin:/bin
LogLevel VERBOSE
'''+shared)
        s.stop()
        with s.cfg.open('a') as config:config.write(f'public_ssh_port = {port}\n')
        s.start()
        assert s.request('GET','/v1/repositories/'+repo)['ssh_url']==f'ssh://git@git.example.com:{port}/disposable.git'
        run(['/usr/sbin/sshd','-t','-f',sshcfg])
        sshlog=open(root/'ssh.log','w+')
        sshd=subprocess.Popen(['/usr/sbin/sshd','-D','-e','-f',str(sshcfg)],stdout=sshlog,stderr=sshlog)
        for _ in range(100):
            try:
                with socket.create_connection(('127.0.0.1',port),timeout=.1):break
            except OSError:time.sleep(.03)
        options=['ssh','-p',str(port),'-o','BatchMode=yes','-o','StrictHostKeyChecking=no','-o','UserKnownHostsFile=/dev/null','-o','IdentitiesOnly=yes','-o','ConnectTimeout=5']
        target=getpass.getuser()+'@127.0.0.1'
        def ssh(key,command,ok=True):return run([*options,'-i',key,target,command],ok=ok)
        probe=ssh(wpath,'',ok=True)
        # A live wrapper alone must not renew the only global receive slot.
        with subprocess.Popen([*options,'-i',str(wpath),target,"git-receive-pack 'disposable.git'"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE) as idle:
            assert idle.stdout.read(4)
            assert idle.wait(timeout=12) != 0
        print('PASS: idle receive expires before the absolute deadline',flush=True)
        for bad in ['id','git-upload-pack ../../etc/passwd','git-upload-pack \'repos/'+repo+'.git\'; id','git-upload-archive repos/'+repo+'.git','git-receive-pack /etc/passwd']:
            ssh(wpath,bad,ok=False)
        env=os.environ.copy()
        def git_env(key):
            return {**env,'GIT_SSH_COMMAND':shlex.join([*options,'-i',str(key)])}
        url=f'ssh://{target}:{port}/disposable.git'
        legacy_url=f'ssh://{target}:{port}/repos/{repo}.git'
        work=root/'work';run(['git','init','-b','main',work]);run(['git','config','user.name','Test'],cwd=work);run(['git','config','user.email','test@example.invalid'],cwd=work)
        (work/'file').write_text('first\n');run(['git','add','.'],cwd=work);run(['git','commit','-m','first'],cwd=work)
        run(['git','remote','add','origin',url],cwd=work)
        # Simulate a quiet server-side delay after receiving the complete pack
        # but before the real hook contacts the daemon. Keep the real hook.
        pre=root/'hooks/pre-receive'
        assert pre.readlink()==BIN
        pre.unlink()
        try:
            pre.write_text(f"#!/usr/bin/python3\nimport os,time\ntime.sleep(7)\nos.execv({str(BIN)!r},['pre-receive'])\n")
            pre.chmod(0o755)
            run(['git','push','--quiet','origin','main'],cwd=work,env=git_env(wpath))
        finally:
            pre.unlink(missing_ok=True)
            pre.symlink_to(BIN)
        print('PASS: server processing beyond the idle limit preserves the push',flush=True)
        bare=root/'data/repos'/repo[:2]/(repo+'.git')
        assert list((bare/'objects/pack').glob('*.pack'))
        run(['git','tag','-a','v1','-m','annotated'],cwd=work)
        run(['git','push','origin','v1'],cwd=work,env=git_env(wpath))
        run(['git','clone',url,root/'reader-clone'],env=git_env(rpath))
        assert run(['git','ls-remote',url],env=git_env(rpath)).stdout==run(['git','ls-remote',legacy_url],env=git_env(rpath)).stdout
        assert run(['git','ls-remote',f'{target}:disposable.git'],env=git_env(rpath)).stdout==run(['git','ls-remote',url],env=git_env(rpath)).stdout
        run(['git','ls-remote',f'ssh://{target}:{port}/unknown.git'],env=git_env(rpath),ok=False)
        run(['git','push','origin','HEAD:refs/heads/reader-denied'],cwd=work,env=git_env(rpath),ok=False)
        run(['git','ls-remote',url],env=git_env(opath),ok=False)
        # An independent repository keeps the existing rename and quota
        # scenarios intact. Neither actor has a service role.
        example=s.provision('example')
        reviewer,_,reviewer_path=s.identity('reviewer')
        s.acl(example,[(writer,'writer'),(reviewer,'admin'),(reader,'reader')])
        example_url=f'ssh://{target}:{port}/example.git'
        topic='t3/add-skills'
        checkout=root/'contributor'
        run(['git','clone',work,checkout])
        def contributor(*args):
            return run(['git','-c','user.name=Contributor','-c','user.email=test@example.invalid',*args],
                       cwd=checkout,env=git_env(wpath)).stdout.strip()
        contributor('push',example_url,'main')
        contributor('switch','-c',topic)
        def revision(text):
            (checkout/'skills.md').write_text(text+'\n')
            contributor('add','skills.md')
            contributor('commit','-m',text)
            contributor('push',example_url,topic)
            return contributor('rev-parse','HEAD')
        def pull(action,actor,**kw):
            data=kw.pop('body',{})
            return s.request('POST',f'/v1/repositories/{example}/pulls/{action}',
                             dict(acting_user_id=actor,**data),**kw)
        first=revision('Add skills')
        # Pin the disposable host and redirect this test-only alias into
        # the unprivileged SSH fixture, whose login user is the test runner.
        known=root/'known_hosts'
        known.write_text('pr-fixture '+hostkey.with_suffix('.pub').read_text())
        cfg=root/'client_config'
        cfg.write_text(f"""Host git.example.test
  HostKeyAlias pr-fixture
  UserKnownHostsFile {known}
  IdentitiesOnly yes
  IdentityFile {wpath}
  HostName 127.0.0.1
""")
        # Use the real unprivileged ssh login instead of the production git UID.
        # Command-line flags win over OpenSSH config for port and user.
        clientbin=root/'client-bin';clientbin.mkdir()
        wrapper=clientbin/'ssh'
        wrapper.write_text('#!/usr/bin/python3\nimport os,sys\na=sys.argv[1:]\n'
            +f'a[a.index("-p")+1]="{port}"\na[-2]="{getpass.getuser()}@git.example.test"\n'
            +'os.execv("/usr/bin/ssh",["ssh",*a])\n')
        wrapper.chmod(0o700)
        contributor('remote','add','example','git@git.example.test:example.git')
        contributor('remote','add','uuid',f'ssh://git@git.example.test:2222/repos/{example}.git')
        template='https://review.example.test/repos/{repo}/pulls/{number}'
        agent_env={**env,'CPGIT_REVIEW_URL':template,'CPGIT_HOST':'git.example.test',
                   'CPGIT_SSH_CONFIG':str(cfg),'PATH':str(clientbin)+':'+env['PATH']}
        def agent(*args,remote='example'):
            return json.loads(run([ROOT/'scripts/cpgit-pr','--remote',remote,*args],cwd=checkout,env=agent_env).stdout)
        def raw(request,key=wpath):
            proc=subprocess.run([*options,'-i',key,target,'cpgit-pr'],input=json.dumps(request),
                                text=True,capture_output=True,timeout=15)
            assert proc.returncode==1,(proc.returncode,proc.stderr)
            return json.loads(proc.stdout)['status']
        for forbidden in ['approve','request_changes','close','merge','purge','admit']:
            assert raw(dict(route='example',op=forbidden,body={}))==403
        assert raw(dict(route='example',op='view',body=dict(number=1,acting_user_id=reviewer)))==422
        assert raw(dict(route='example',op='list',body=dict(state='open')),opath)==404
        assert raw(dict(route='example',op='comment',body=dict(number=1,body='no'),version=1,idempotency_key='no'),rpath)==404
        ssh(wpath,'cpgit-pr extra',ok=False)
        comparison=agent('compare')
        assert comparison['head']==first and comparison['target']=='main'
        tips=dict(head=first,target_oid=comparison['target_oid'])
        proposal=root/'proposal.json';proposal.write_text(json.dumps(comparison))
        markdown=root/'proposal.md';markdown.write_text('## Tests\nGit fetch')
        create=['create','--comparison',proposal,'--title','Add skills','--body-file',markdown,'--key','skills']
        pr=agent(*create)
        assert pr['number']==1 and pr['head']==first and pr['url']==template.format(repo=example,number=1)
        assert agent('list',remote='uuid')['items'][0]['url']==pr['url']
        assert raw(dict(route='example',op='edit',body=dict(number=1,title='forged',body=''),
                        version=1,idempotency_key='no'),reviewer_path)==403
        pull('request_changes',reviewer,body=dict(number=1,**tips),key='changes',version=1)
        pull('comment',reviewer,body=dict(number=1,body='Please clarify'),key='comment',version=2)
        second=revision('Explain the skills')
        updated=agent('view','1')
        assert updated['events']['items'][0]['body']=='Please clarify'
        assert updated['events']['items'][1]['stale']
        assert updated['comparison']['head']==second
        assert agent('edit','1','--version','3','--title','Skills and notes','--body-file',markdown,'--key','edit')['version']==4
        assert agent('comment','1','--version','4','--body-file',markdown,'--key','response')['version']==5
        tips.update(head=second,number=1)
        pull('approve',reviewer,body=tips,key='approve',version=5)
        merged=pull('merge',reviewer,body=tips,key='merge',version=6)
        assert merged['result']==second
        assert pull('merge',reviewer,body=tips,key='merge',version=6)==merged
        assert agent(*create)==pr
        fresh=root/'fresh'
        run(['git','init',fresh])
        run(['git','fetch',example_url,'main'],cwd=fresh,env=git_env(rpath))
        assert run(['git','rev-parse','FETCH_HEAD'],cwd=fresh).stdout.strip()==second
        # A native target push can integrate a PR outside the review UI. Only
        # the included topic closes, even when the target advances past its tip.
        def propose(branch, head):
            return pull('create',writer,body=dict(source=branch,target='main',head=head,
                        target_oid=second,title=branch,body=''),key='open-'+head)['number']
        included=revision('External integration')
        number=propose(topic,included)
        contributor('switch','-c','separate',second)
        topic='separate'
        independent=propose(topic,revision('Separate change'))
        contributor('switch','t3/add-skills')
        contributor('commit','--allow-empty','-m','Later commit')
        advanced=contributor('rev-parse','HEAD')
        contributor('push',example_url,'HEAD:main')
        def await_close(n):
            for _ in range(80):
                closed=pull('list',reader,body=dict(state='closed'))['items']
                if any(item['number']==n for item in closed):
                    return agent('view',str(n))
                time.sleep(.1)
            raise AssertionError(agent('view',str(n)))
        closed=await_close(number)
        assert closed['state']=='closed' and closed['version']==2 and closed['result'] is None,closed
        event=closed['events']['items'][0]
        assert event['action']=='external_integration' and event['head']==included and event['target_oid']==advanced
        assert [p['number'] for p in agent('list')['items']]==[independent]
        assert [p['number'] for p in agent('list','--state','closed')['items']]==[number]
        assert agent('view','1')['state']=='merged'
        assert contributor('ls-remote',example_url,'refs/heads/main').startswith(advanced)
        print('PASS: external push closes only the integrated request and preserves later work',flush=True)
        # Simulate a failed metadata write after a normal fast-forward. No
        # partial closure may survive, and startup must repair it exactly once.
        contributor('switch',topic)
        contributor('merge','--no-edit','-X','ours',advanced)
        replacement=contributor('rev-parse','HEAD')
        db_path=root/'data/control/service.sqlite3'
        def evidence(db):
            return db.execute("SELECT count(*) FROM audit_events WHERE action='pull.external_integration' AND target=?",
                              (example,)).fetchone()[0]
        with sqlite3.connect(db_path) as db:
            assert evidence(db)==1
            db.execute("""CREATE TRIGGER reject_closure BEFORE INSERT ON audit_events
                WHEN NEW.action='pull.external_integration'
                BEGIN SELECT RAISE(ABORT,'fixture'); END""")
        # One receive updates both branches, with the source recorded last.
        contributor('push',example_url,'HEAD:main','HEAD:'+topic)
        for _ in range(80):
            if 'external pull request reconciliation deferred' in (root/'service.log').read_text():
                break
            time.sleep(.1)
        else:
            raise AssertionError('missing failed reconciliation')
        assert agent('view',str(independent))['state']=='open'
        s.stop()
        with sqlite3.connect(db_path) as db:
            assert evidence(db)==1
            refs=db.execute("""SELECT json_extract(details,'$.ref'),correlation_id FROM audit_events
                WHERE action='git.ref_update' AND target=? ORDER BY id DESC LIMIT 2""",(example,)).fetchall()
            assert [ref for ref,_ in refs]==['refs/heads/'+topic,'refs/heads/main'] and refs[0][1]==refs[1][1],refs
            db.execute('DROP TRIGGER reject_closure')
        s.start()
        repaired=await_close(independent)
        assert repaired['version']==2 and repaired['head']==repaired['target_oid']==replacement
        assert [e['action'] for e in repaired['events']['items']]==['external_integration','create']
        assert not agent('list')['items']
        with sqlite3.connect(db_path) as db:
            assert evidence(db)==2
        print('PASS: audit failure rolls back automatic closure and startup reconciles the fast-forward',flush=True)
        example_meta=s.request('GET','/v1/repositories/'+example)
        s.request('PATCH','/v1/repositories/'+example,dict(clone_name='skills-demo'),version=example_meta['version'])
        assert raw(dict(route='example',op='view',body=dict(number=1)))==404
        assert agent('view','1',remote='uuid')['url']==pr['url']
        contributor('remote','add','renamed','ssh://git@git.example.test/skills-demo.git')
        assert agent('view','1',remote='renamed')['result']==second
        print('PASS: example SSH pushes, refreshed review, explicit merge, lost responses and clean fetch',flush=True)
        # Rename the actual route without changing repository identity or grants.
        current=s.request('GET','/v1/repositories/'+repo)
        # A privileged bridge may delegate only to a current, enabled repo admin.
        s.api('PATCH','/v1/repositories/'+repo,{'clone_name':'writer-must-not-rename','acting_user_id':writer},version=current['version'],expected=404)
        s.acl(repo,[(writer,'admin'),(reader,'reader')])
        current=s.request('GET','/v1/repositories/'+repo)
        repo_admin_token=s.request('POST','/v1/tokens',{'user_id':writer,'scopes':['manage'],'repositories':[repo]})['token']
        s.api('PATCH','/v1/repositories/'+repo,{'clone_name':'must-not-delegate','acting_user_id':writer},version=current['version'],token=repo_admin_token,expected=403)
        s.request('PATCH','/v1/users/'+writer,{'enabled':False},version=1)
        s.api('PATCH','/v1/repositories/'+repo,{'clone_name':'disabled-must-not-rename','acting_user_id':writer},version=current['version'],expected=404)
        s.request('PATCH','/v1/users/'+writer,{'enabled':True},version=2)
        actor_deny=s.request('POST','/v1/emergency-denies',{'target_type':'user','target_id':writer,'reason':'rename actor test'})['id']
        s.api('PATCH','/v1/repositories/'+repo,{'clone_name':'denied-must-not-rename','acting_user_id':writer},version=current['version'],expected=404)
        s.request('POST',f'/v1/emergency-denies/{actor_deny}/clear')
        s.api('PATCH','/v1/repositories/'+repo,{'name':'Must roll back','clone_name':'cpgit'},version=current['version'],expected=409)
        assert s.request('GET','/v1/repositories/'+repo)['name']==current['name']
        s.api('PATCH','/v1/repositories/'+repo,{'clone_name':'stale-route'},version=current['version']-1,expected=412)
        s.request('PATCH','/v1/repositories/'+repo,{'name':'Edited display name','clone_name':'renamed-project','acting_user_id':writer},version=current['version'])
        s.acl(repo,[(writer,'writer'),(reader,'reader')])
        old_url=url
        url=f'ssh://{target}:{port}/renamed-project.git'
        run(['git','ls-remote',old_url],env=git_env(rpath),ok=False)
        assert run(['git','ls-remote',url],env=git_env(rpath)).stdout==run(['git','ls-remote',legacy_url],env=git_env(rpath)).stdout
        run(['git','remote','set-url','origin',url],cwd=work)
        assert s.request('GET','/v1/repositories/'+repo)['name']=='Edited display name'
        print('PASS: versioned rename retires old named route, preserves UUID access and rejects collisions',flush=True)
        print('PASS: real SSH key lookup, forced-command parser, push, clone, reader denial, nonmember denial',flush=True)

        # Push limits reject new content, while force updates and deletion remain allowed.
        (work/'large').write_bytes(b'x'*5000);run(['git','add','.'],cwd=work);run(['git','commit','-m','oversized blob'],cwd=work)
        run(['git','push','origin','main'],cwd=work,env=git_env(wpath),ok=False)
        run(['git','reset','--hard','HEAD~1'],cwd=work)
        run(['git','push','origin','HEAD:refs/heads/disposable'],cwd=work,env=git_env(wpath))
        run(['git','push','origin',':refs/heads/disposable'],cwd=work,env=git_env(wpath))
        # A pack can exceed its stream limit even though each individual blob fits.
        packdir=work/'pack';packdir.mkdir()
        for i in range(40):(packdir/str(i)).write_bytes(os.urandom(3000))
        run(['git','add','.'],cwd=work);run(['git','commit','-m','pack limit'],cwd=work)
        run(['git','push','origin','main'],cwd=work,env=git_env(wpath),ok=False)
        run(['git','reset','--hard','HEAD~1'],cwd=work)
        current=s.request('GET','/v1/repositories/'+repo)
        s.request('PATCH','/v1/repositories/'+repo,{'quota_bytes':1},version=current['version'])
        run(['git','push','origin','HEAD:refs/heads/quota-denied'],cwd=work,env=git_env(wpath),ok=False)
        current=s.request('GET','/v1/repositories/'+repo)
        s.request('PATCH','/v1/repositories/'+repo,{'quota_bytes':10485760},version=current['version'])
        reader_token=s.request('POST','/v1/tokens',{'user_id':reader,'scopes':['manage']})['token']
        s.api('PATCH','/v1/repositories/'+repo,{'name':'reader cannot manage'},version=current['version']+1,token=reader_token,expected=404)
        s.api('POST',f'/v1/keys/{rkey}/revoke',token=reader_token,expected=403)
        s.request('PATCH','/v1/users/'+reader,{'enabled':False},version=1)
        run(['git','ls-remote',url],env=git_env(rpath),ok=False)
        s.request('PATCH','/v1/users/'+reader,{'enabled':True},version=2)
        deny=s.request('POST','/v1/emergency-denies',{'target_type':'user','target_id':reader,'reason':'disposable test'})['id']
        run(['git','ls-remote',url],env=git_env(rpath),ok=False)
        s.request('POST',f'/v1/emergency-denies/{deny}/clear')
        run(['git','ls-remote',url],env=git_env(rpath))
        run(['git','branch','renamed-main'],cwd=work)
        run(['git','push','origin','renamed-main'],cwd=work,env=git_env(wpath))
        current=s.request('GET','/v1/repositories/'+repo)
        head=s.request('PATCH','/v1/repositories/'+repo,{'default_branch':'renamed-main'},version=current['version'])
        s.wait(head['operation_id'])
        assert s.request('GET','/v1/repositories/'+repo)['default_branch']=='renamed-main'
        for mode in ['check','repack']:
            s.wait(s.request('POST',f'/v1/repositories/{repo}/maintenance',{'mode':mode})['operation_id'])
        s.transition(repo,'archive')
        run(['git','ls-remote',url],env=git_env(rpath))
        run(['git','push','origin','HEAD:refs/heads/archived-denied'],cwd=work,env=git_env(wpath),ok=False)
        s.transition(repo,'delete')
        run(['git','ls-remote',url],env=git_env(rpath),ok=False)
        run(['git','ls-remote',legacy_url],env=git_env(rpath),ok=False)
        s.api('POST','/v1/repositories',{'name':'Reuse deleted','clone_name':'disposable'},key=str(uuid.uuid4()),expected=409)
        s.transition(repo,'restore')
        assert s.request('GET','/v1/repositories/'+repo)['state']=='archived'
        s.transition(repo,'unarchive')
        assert s.request('GET','/v1/repositories/'+repo)['clone_name']=='renamed-project'
        print('PASS: blob rejection, ref deletion, archive/delete/restore, current permissions',flush=True)

        export=s.request('POST',f'/v1/repositories/{repo}/exports',key=str(uuid.uuid4()))['operation_id'];s.wait(export)
        dest=root/'export';s.cli('download',export,dest,'--token-file',s.token_file)
        staged=json.loads(s.cli('stage',dest/'bundle',dest/'manifest.json','--token-file',s.token_file).stdout)
        s.api('POST','/v1/imports',{'upload_id':staged['upload_id'],'clone_name':'disposable'},key=str(uuid.uuid4()),expected=409)
        imported=s.request('POST','/v1/imports',{'upload_id':staged['upload_id'],'clone_name':'imported-project'},key=str(uuid.uuid4()));s.wait(imported['operation_id'])
        repo2=imported['repository_id'];s.acl(repo2,[(reader,'reader')])
        assert s.request('GET','/v1/repositories/'+repo2)['clone_name']=='imported-project'
        url2=f'ssh://{target}:{port}/imported-project.git'
        refs1=run(['git','ls-remote',url],env=git_env(rpath)).stdout
        refs2=run(['git','ls-remote',url2],env=git_env(rpath)).stdout
        assert refs1==refs2,(refs1,refs2)
        # Kill the daemon with an admitted receive session. Its uncertain boot
        # must remain blocked until listener/workers stop and offline reconciliation.
        crash_session=subprocess.Popen([*options,'-i',str(wpath),target,f"git-receive-pack '/repos/{repo}.git'"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        try:
            for _ in range(100):
                if s.request('GET','/v1/sessions')['outstanding_sessions']:break
                time.sleep(.05)
            else:raise AssertionError('crash fixture never admitted')
            s.stop(kill=True)
            crash_session.communicate(timeout=10)
            assert crash_session.returncode!=0
            run(['git','ls-remote',url],env=git_env(rpath),ok=False)
            s.start()
            assert s.request('GET','/v1/repositories/'+repo)['barrier']=='all'
            run(['git','ls-remote',url],env=git_env(rpath),ok=False)
            s.stop();sshd.terminate();sshd.wait(timeout=10)
            s.cli('recover','--workers-stopped','reconcile')
            s.start()
            sshd=subprocess.Popen(['/usr/sbin/sshd','-D','-e','-f',str(sshcfg)],stdout=sshlog,stderr=sshlog)
            for _ in range(100):
                try:
                    with socket.create_connection(('127.0.0.1',port),timeout=.1):break
                except OSError:time.sleep(.03)
            assert s.request('GET','/v1/repositories/'+repo)['barrier'] is None
            run(['git','ls-remote',url],env=git_env(rpath))
        finally:
            if crash_session.poll() is None:crash_session.kill();crash_session.wait(timeout=5)
        print('PASS: actual daemon SIGKILL during receive, fail-closed restart, offline reconciliation',flush=True)
        # Both active transfers and new commands on an already-authenticated
        # multiplexed SSH connection must observe a committed key revocation.
        master=root/'control-master'
        run([*options,'-i',wpath,'-M','-S',master,'-f','-N',target])
        blocked=subprocess.Popen([*options,'-i',str(wpath),'-S',str(master),target,f"git-receive-pack '/repos/{repo}.git'"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        try:
            for _ in range(100):
                if s.request('GET','/v1/sessions')['outstanding_sessions']:
                    break
                time.sleep(.05)
            else:raise AssertionError('held receive session never admitted')
            revoked=s.request('POST',f'/v1/keys/{wkey}/revoke')
            assert revoked['enforcement']['new_access_blocked']
            assert revoked['enforcement']['outstanding_sessions']>=1
            denied=subprocess.run([*options,'-i',wpath,'-S',master,target,'cpgit-pr'],
                input=json.dumps(dict(route='skills-demo',op='view',body=dict(number=1))),
                text=True,capture_output=True,timeout=10)
            assert denied.returncode==1 and json.loads(denied.stdout)['status']==404
            blocked.communicate(timeout=10)
            assert blocked.returncode!=0
            run([*options,'-i',wpath,'-S',master,target,f"git-upload-pack '/repos/{repo}.git'"],ok=False)
            for _ in range(100):
                enforced=s.request('GET','/v1/keys/'+wkey)['enforcement']
                if enforced['all_affected_sessions_ended']:break
                time.sleep(.05)
            else:raise AssertionError('revocation never finished enforcement')
        finally:
            if blocked.poll() is None:blocked.kill();blocked.wait(timeout=5)
            run([*options,'-S',master,'-O','exit',target])
        print('PASS: active-session termination and multiplexed-connection revocation',flush=True)
        # The empty-repository manifest handles unborn HEAD without a failing bundle.
        empty=s.provision('Empty SHA256',object_format='sha256')
        empty_export=s.request('POST',f'/v1/repositories/{empty}/exports',key=str(uuid.uuid4()))['operation_id'];s.wait(empty_export)
        empty_dest=root/'empty-export';s.cli('download',empty_export,empty_dest,'--token-file',s.token_file)
        empty_manifest=json.loads((empty_dest/'manifest.json').read_text())
        assert empty_manifest['refs']=={} and empty_manifest['bundle_bytes']==0
        empty_stage=json.loads(s.cli('stage',empty_dest/'bundle',empty_dest/'manifest.json','--token-file',s.token_file).stdout)
        empty_import=s.request('POST','/v1/imports',{'upload_id':empty_stage['upload_id']},key=str(uuid.uuid4()));s.wait(empty_import['operation_id'])
        assert s.request('GET','/v1/repositories/'+empty_import['repository_id'])['object_format']=='sha256'
        malicious={**empty_manifest,'refs':{'refs/merge-requests/1/head':'a'*64}}
        (root/'malicious.json').write_text(json.dumps(malicious))
        s.cli('stage',empty_dest/'bundle',root/'malicious.json','--token-file',s.token_file,ok=False)
        print('PASS: pack/quota limits, token scopes, disabled users, emergency deny, default branch, maintenance, empty SHA256 round trip',flush=True)

        # Permanent purge: service-admin only, exact current display name, strict
        # fields, expected version, durable idempotent operation and no residual bytes.
        create_body={'name':'Purge target'}
        purge_create=s.request('POST','/v1/repositories',create_body,key='create-then-purge')
        s.wait(purge_create['operation_id'])
        purge_target=purge_create['repository_id']
        s.acl(purge_target,[(reader,'admin')])
        purge_meta=s.request('GET','/v1/repositories/'+purge_target)
        purge_url=f'ssh://{target}:{port}/{purge_meta["clone_name"]}.git'
        run(['git','ls-remote',purge_url],env=git_env(rpath))
        purge_path=root/'data/repos'/purge_target[:2]/(purge_target+'.git')
        assert purge_path.exists()
        reader_manage=s.request('POST','/v1/tokens',{'user_id':reader,'scopes':['manage'],'repositories':[purge_target]})['token']
        purge_route=f'/v1/repositories/{purge_target}/purge'
        purge_body={'confirm_name':purge_meta['name']}
        s.api('POST',purge_route,purge_body,version=purge_meta['version'],key=str(uuid.uuid4()),token=reader_manage,expected=403)
        s.api('POST',purge_route,purge_body,version=purge_meta['version'],expected=400)
        s.api('POST',purge_route,purge_body,key=str(uuid.uuid4()),expected=428)
        s.api('POST',purge_route,purge_body,version=purge_meta['version']-1,key=str(uuid.uuid4()),expected=412)
        s.api('POST',purge_route,{**purge_body,'force':True},version=purge_meta['version'],key=str(uuid.uuid4()),expected=422)
        s.api('POST',purge_route,{'confirm_name':'purge target'},version=purge_meta['version'],key=str(uuid.uuid4()),expected=409)
        assert s.request('GET','/v1/repositories/'+purge_target)['state']=='active'
        assert purge_path.exists()
        export_op=s.request('POST',f'/v1/repositories/{purge_target}/exports',key=str(uuid.uuid4()))['operation_id'];s.wait(export_op)
        export_path=root/'data/exports'/export_op
        assert export_path.exists()
        purge_key=str(uuid.uuid4())
        purge=s.request('POST',purge_route,purge_body,version=purge_meta['version'],key=purge_key)
        assert purge['status']=='waiting_for_sessions' and purge['new_writes_blocked']
        assert s.request('POST',purge_route,purge_body,version=purge_meta['version'],key=purge_key)==purge
        s.api('POST',purge_route,{'confirm_name':'Different'},version=purge_meta['version'],key=purge_key,expected=409)
        s.wait(purge['operation_id'])
        s.api('GET','/v1/repositories/'+purge_target,token=reader_manage,expected=404)
        s.api('GET','/v1/operations/'+purge['operation_id'],token=reader_manage,expected=404)
        s.api('GET','/v1/operations/'+export_op,expected=404)
        with sqlite3.connect(root/'data/control/service.sqlite3') as db:
            assert db.execute('SELECT COUNT(*) FROM memberships WHERE repository_id=?',(purge_target,)).fetchone()==(0,)
        s.api('POST','/v1/repositories',create_body,key='create-then-purge',expected=404)
        purged=s.request('GET','/v1/repositories/'+purge_target)
        assert purged['state']=='purged' and purged['measured_bytes']==0 and purged['purged_at']
        assert not purge_path.exists() and not export_path.exists()
        for query in ['/v1/repositories','/v1/repositories?include_deleted=true']:
            assert purge_target not in [item['id'] for item in s.request('GET',query)['items']]
        run(['git','ls-remote',purge_url],env=git_env(rpath),ok=False)
        run(['git','ls-remote',f'ssh://{target}:{port}/repos/{purge_target}.git'],env=git_env(rpath),ok=False)
        for action in ['archive','unarchive','delete','restore']:
            s.api('POST',f'/v1/repositories/{purge_target}/{action}',version=purged['version'],key=str(uuid.uuid4()),expected=409)
        s.api('POST',f'/v1/repositories/{purge_target}/exports',version=purged['version'],key=str(uuid.uuid4()),expected=409)
        s.api('POST',f'/v1/repositories/{purge_target}/maintenance',{'mode':'check'},version=purged['version'],expected=409)
        s.api('PUT',f'/v1/repositories/{purge_target}/memberships',{'memberships':[]},version=purged['version'],expected=409)
        s.api('PATCH','/v1/repositories/'+purge_target,{'name':'must not change'},version=purged['version'],expected=409)
        status,value=s.api('POST',purge_route,purge_body,version=purged['version'],key=str(uuid.uuid4()),expected=409)
        assert value['error']['code']=='already_purged',value
        s.api('POST','/v1/repositories',{'name':'Reuse purged','clone_name':purged['clone_name']},key=str(uuid.uuid4()),expected=409)
        print('PASS: permanent purge permissions, exact-name/stale/field rejection, replay, byte removal and tombstones',flush=True)

        # A failed or partial purge is still irreversible intent: residual export
        # bytes must not be downloadable, including after a restart. Fixing the
        # fault and retrying completes the already-authorized purge.
        leak=s.provision('Leak fixture')
        leak_meta=s.request('GET','/v1/repositories/'+leak)
        leak_export=s.request('POST',f'/v1/repositories/{leak}/exports',key=str(uuid.uuid4()))['operation_id'];s.wait(leak_export)
        leak_export_path=root/'data/exports'/leak_export
        s.api('GET',f'/v1/exports/{leak_export}/content?offset=0',expected=200)
        outside=root/'purge-outside';outside.mkdir()
        (outside/'keep').write_text('outside bytes')
        # Stop the daemon to read the provision operation ID from the durable store,
        # then leave an unsafe symlink in that operation's staging directory. It is
        # processed before the export directory, so the purge fails closed with the
        # export artifact still present.
        s.stop()
        db=sqlite3.connect(root/'data/control/service.sqlite3')
        try:
            provision_op=db.execute("SELECT id FROM operations WHERE repository_id=? AND kind='provision'",(leak,)).fetchone()[0]
        finally:
            db.close()
        leak_staging=root/'data/staging'/provision_op
        leak_staging.mkdir()
        os.symlink(outside,leak_staging/'unsafe-link')
        s.start()
        leak_path=root/'data/repos'/leak[:2]/(leak+'.git')
        leak_purge=s.request('POST',f'/v1/repositories/{leak}/purge',{'confirm_name':leak_meta['name']},version=leak_meta['version'],key=str(uuid.uuid4()))
        s.wait_failed(leak_purge['operation_id'])
        failed=s.request('GET','/v1/repositories/'+leak)
        assert failed['state']=='active' and failed['barrier']=='all',failed
        assert leak_path.exists() and (leak_export_path/'bundle').exists()
        status,value=s.api('GET',f'/v1/exports/{leak_export}/content?offset=0',expected=404)
        assert value['error']['code']=='not_found',value
        s.stop();s.start()
        assert s.request('GET','/v1/repositories/'+leak)['barrier']=='all'
        s.api('GET',f'/v1/exports/{leak_export}/content?offset=0',expected=404)
        os.unlink(leak_staging/'unsafe-link')
        s.stop()
        s.cli('recover','--workers-stopped','retry',leak_purge['operation_id'])
        s.start()
        s.wait(leak_purge['operation_id'])
        assert not leak_path.exists() and not leak_export_path.exists()
        assert (outside/'keep').exists()
        print('PASS: failed purge keeps the irreversible fence, denies residual export downloads across restart, and retries',flush=True)

        # A queued export parked by the storage floor is superseded by the
        # irreversible intent, rather than permanently blocking destruction.
        parked=s.provision('Parked export fixture')
        parked_meta=s.request('GET','/v1/repositories/'+parked)
        with (root/'data/locks'/(parked+'.lock')).open('rb') as held_lock:
            fcntl.flock(held_lock,fcntl.LOCK_EX)
            export_key=str(uuid.uuid4())
            parked_export=s.request('POST',f'/v1/repositories/{parked}/exports',key=export_key)['operation_id']
            assert s.request('POST',f'/v1/repositories/{parked}/exports',key=export_key)['operation_id']==parked_export
            s.api('POST',f'/v1/repositories/{parked}/exports',key=str(uuid.uuid4()),expected=429)
            s.stop()
            with sqlite3.connect(root/'data/control/service.sqlite3') as db:
                db.execute("UPDATE operations SET phase='waiting_for_storage' WHERE id=? AND status='pending'",(parked_export,))
            s.start()
            parked_purge=s.request('POST',f'/v1/repositories/{parked}/purge',{'confirm_name':parked_meta['name']},version=parked_meta['version'],key=str(uuid.uuid4()))
            superseded=s.request('GET','/v1/operations/'+parked_export)
            assert superseded['status']=='failed' and superseded['error']=='superseded_by_purge',superseded
            pending_meta=s.request('GET','/v1/repositories/'+parked)
            s.api('PUT',f'/v1/repositories/{parked}/memberships',{'memberships':[]},version=pending_meta['version'],expected=409)
            s.stop()
            s.cli('recover','--workers-stopped','retry',parked_export,ok=False)
            s.start()
            assert s.request('GET','/v1/operations/'+parked_purge['operation_id'])['status']=='pending'
            fcntl.flock(held_lock,fcntl.LOCK_UN)
        s.wait(parked_purge['operation_id'])
        assert not (root/'data/repos'/parked[:2]/(parked+'.git')).exists()
        print('PASS: purge supersedes queued storage-parked exports, fences retries and completes',flush=True)

        s.request('POST',f'/v1/keys/{rkey}/revoke')
        run(['git','ls-remote',url],env=git_env(rpath),ok=False)
        s.api('POST',f'/v1/users/{reader}/keys',{'label':'reassigned revoked','public_key':rpath.with_suffix('.pub').read_text().strip()},expected=409)
        events=s.request('GET','/v1/audit-events')['items']
        assert any(e['action']=='git.ref_update' and e['result']=='confirmed' for e in events)
        assert self_secret_absent(json.dumps(events),s.token)
        s.stop();s.start();assert s.request('GET','/v1/repositories/'+repo)['state']=='active'
        s.cli('recover','--workers-stopped','bootstrap-token',ok=False)
        print('PASS: bundle round trip, exact refs, key revocation/tombstones, confirmed audit, restart, offline ownership lock',flush=True)
    except Exception:
        s.log.flush()
        print('SERVICE LOG:',(root/'service.log').read_text())
        if (root/'ssh.log').exists():print('SSH LOG tail:', '\n'.join((root/'ssh.log').read_text().splitlines()[-30:]))
        raise
    finally:
        if sshd and sshd.poll() is None:sshd.terminate();sshd.wait(timeout=10)
        s.stop()


def self_secret_absent(text,secret):return secret not in text

if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='cpgit-') as tmp:
        integration(Path(tmp))
