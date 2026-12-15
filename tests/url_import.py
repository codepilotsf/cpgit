#!/usr/bin/env python3
"""Disposable verified-TLS native Git URL imports. No live hosts or real tokens."""
import base64
import http.server
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import urllib.parse
import uuid
from integration import Service, BIN, run


class Source:
    def __init__(self, root):
        self.root=root;self.token='disposable-'+str(uuid.uuid4());self.requests=[];self.entered=threading.Event();self.release=threading.Event()
        repo=root/'source.git';run(['git','init','--bare','--initial-branch=trunk',repo])
        empty=root/'empty.git';run(['git','init','--bare','--initial-branch=unborn',empty])
        work=root/'work';run(['git','init','--initial-branch=trunk',work])
        (work/'README.md').write_text('# Imported repository\n')
        run(['git','-C',work,'add','.']);run(['git','-C',work,'-c','user.name=Fixture','-c','user.email=fixture@example.com','commit','-m','initial'])
        run(['git','-C',work,'tag','v1']);run(['git','-C',work,'branch','feature'])
        run(['git','-C',work,'push',repo,'trunk','feature','--tags'])
        self.refs=run(['git','--git-dir',repo,'show-ref']).stdout
        run(['git','--git-dir',repo,'update-ref','refs/pull/1/head','refs/heads/trunk'])
        key=root/'tls.key';cert=root/'tls.crt'
        run(['openssl','req','-x509','-newkey','rsa:2048','-nodes','-days','1','-keyout',key,'-out',cert,'-subj','/CN=localhost','-addext','subjectAltName=DNS:localhost,IP:127.0.0.1'])
        source=self
        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version="HTTP/1.1"
            def log_message(self,*args):pass
            def do_GET(self):self.handle_git()
            def do_POST(self):self.handle_git()
            def handle_git(self):
                source.requests.append(self.path)
                if self.path.startswith('/slow.git'):
                    source.entered.set();source.release.wait(timeout=10)
                if self.path.startswith('/redirect.git'):
                    self.send_response(302);self.send_header('Location',source.url+'/source.git/info/refs?service=git-upload-pack');self.send_header('Content-Length','0');self.end_headers();return
                if self.path.startswith('/private.git'):
                    wanted='Basic '+base64.b64encode(('fixture:'+source.token).encode()).decode()
                    if self.headers.get('Authorization')!=wanted:
                        self.send_response(401);self.send_header('WWW-Authenticate','Basic realm="disposable"');self.send_header('Content-Length','0');self.end_headers();return
                parsed=urllib.parse.urlsplit(self.path)
                path=parsed.path.replace('/private.git/','/source.git/').replace('/slow.git/','/source.git/')
                data=self.rfile.read(int(self.headers.get('Content-Length','0')))
                env={'PATH':'/usr/bin:/bin','HOME':str(root),'GIT_CONFIG_NOSYSTEM':'1','GIT_CONFIG_GLOBAL':'/dev/null','GIT_PROJECT_ROOT':str(root),'GIT_HTTP_EXPORT_ALL':'1','REQUEST_METHOD':self.command,'PATH_INFO':path,'QUERY_STRING':parsed.query,'CONTENT_TYPE':self.headers.get('Content-Type',''),'CONTENT_LENGTH':str(len(data)),'REMOTE_ADDR':'127.0.0.1','HTTP_GIT_PROTOCOL':self.headers.get('Git-Protocol','')}
                out=subprocess.run(['git','http-backend'],input=data,env=env,capture_output=True,timeout=15)
                headers,body=out.stdout.split(b'\r\n\r\n',1)
                fields=[line.decode().split(':',1) for line in headers.split(b'\r\n')]
                self.send_response(next((int(v.strip().split()[0]) for k,v in fields if k.lower()=='status'),200))
                for k,v in fields:
                    if k.lower()!='status':self.send_header(k,v.strip())
                self.send_header('Content-Length',str(len(body)));self.end_headers();self.wfile.write(body)
        self.server=http.server.ThreadingHTTPServer(('127.0.0.1',0),Handler)
        context=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER);context.load_cert_chain(cert,key);self.server.socket=context.wrap_socket(self.server.socket,server_side=True)
        self.url='https://localhost:'+str(self.server.server_port)
        threading.Thread(target=self.server.serve_forever,daemon=True).start()
    def close(self):self.server.shutdown();self.server.server_close()


class Worker:
    def __init__(self,root,source):
        self.root=root/'fetch-data';self.root.mkdir(mode=0o700)
        self.socket=root/'fetch.sock';self.cfg=root/'fetch.toml'
        helper=root/'gitsvc-askpass';helper.symlink_to(BIN)
        self.cfg.write_text(f'root="{self.root}"\ngit="/usr/bin/git"\naskpass="{helper}"\ndaemon_uid={os.getuid()}\nworker_uid={os.getuid()}\nmax_bytes=1048576\ntimeout_seconds=20\nminimum_free_bytes=0\nminimum_free_percent=0\nminimum_free_inodes=0\ndevelopment=true\ndevelopment_ca="{source.root}/tls.crt"\n')
        self.log=root/'fetch.log';self.output=self.log.open('w+')
        self.process=subprocess.Popen([str(BIN),'fetch-worker','--fetch-config',str(self.cfg),'--listen',str(self.socket)],stdout=self.output,stderr=self.output)
        for _ in range(100):
            if self.socket.exists():break
            if self.process.poll() is not None:raise AssertionError(self.log.read_text())
            time.sleep(.02)
        else:raise AssertionError('fetch worker startup timed out')
    def close(self):self.process.terminate();self.process.wait(timeout=10);self.output.close()


def integration(root):
    source=Source(root);worker=Worker(root,source);s=Service(root)
    try:
        s.stop()
        with s.cfg.open('a') as f:f.write(f'fetch_socket="{worker.socket}"\n')
        s.start()
        def create(path,name,**extra):return s.request('POST','/v1/url-imports',{'source_url':source.url+path,'name':name,**extra},key=str(uuid.uuid4()))
        def repo_path(reply):
            repo=reply['repository_id'];return root/'data/repos'/repo[:2]/(repo+'.git')
        # Public import uses native HTTPS and preserves branch/tag refs/default.
        public=create('/source.git','Public source');s.wait(public['operation_id'])
        assert run(['git','--git-dir',repo_path(public),'show-ref']).stdout==source.refs
        assert run(['git','--git-dir',repo_path(public),'symbolic-ref','HEAD']).stdout.strip()=='refs/heads/trunk'
        # Private Basic authentication exercises the inherited anonymous askpass FD.
        private=create('/private.git','Private source',username='fixture',token=source.token);s.wait(private['operation_id'])
        assert run(['git','--git-dir',repo_path(private),'show-ref']).stdout==source.refs
        assert source.token not in run(['git','--git-dir',repo_path(private),'config','--list']).stdout
        # Bad token fails with a bounded code; retry targets the same immutable ID.
        failed=create('/private.git','Retry source',username='fixture',token='incorrect');s.wait_failed(failed['operation_id'])
        repo=s.request('GET','/v1/repositories/'+failed['repository_id'])
        s.api('POST','/v1/url-imports/'+failed['operation_id']+'/retry',{'username':'fixture','token':source.token},version=repo['version']-1,key=str(uuid.uuid4()),expected=412)
        retry=s.request('POST','/v1/url-imports/'+failed['operation_id']+'/retry',{'username':'fixture','token':source.token},version=repo['version'],key=str(uuid.uuid4()))
        assert retry['repository_id']==failed['repository_id'];s.wait(retry['operation_id'])
        # Empty repositories preserve an unborn default branch.
        empty=create('/empty.git','Empty source');s.wait(empty['operation_id'])
        assert run(['git','--git-dir',repo_path(empty),'symbolic-ref','HEAD']).stdout.strip()=='refs/heads/unborn'
        # Current authority is checked after transfer, before publication.
        actor=s.request('POST','/v1/users',{'display_name':'Import admin'})['id']
        s.request('PATCH','/v1/users/'+actor,{'service_admin':True},version=1)
        token=s.request('POST','/v1/tokens',{'user_id':actor,'scopes':['admin']})['token']
        delayed=s.request('POST','/v1/url-imports',{'source_url':source.url+'/slow.git','name':'Revoked during transfer'},key=str(uuid.uuid4()),token=token)
        assert source.entered.wait(timeout=5)
        current=s.request('GET','/v1/users/'+actor)
        s.request('PATCH','/v1/users/'+actor,{'enabled':False},version=current['version'])
        source.release.set()
        assert s.wait_failed(delayed['operation_id'])['error']=='source_authorization_changed'
        assert not repo_path(delayed).exists()
        # A regular user's management token cannot create service-wide imports.
        member=s.request('POST','/v1/users',{'display_name':'Import member'})['id']
        member_token=s.request('POST','/v1/tokens',{'user_id':member,'scopes':['manage']})['token']
        s.api('POST','/v1/url-imports',{'source_url':source.url+'/source.git','name':'Forbidden'},key=str(uuid.uuid4()),token=member_token,expected=403)
        # A daemon crash loses credentials but replays a finished worker result.
        # The other queued private job explicitly asks for fresh credentials.
        source.entered.clear();source.release.clear()
        inflight=create('/slow.git','Restart source');assert source.entered.wait(timeout=5)
        queued=create('/private.git','Queued before restart',username='fixture',token=source.token)
        s.stop(kill=True);source.release.set();s.start()
        s.wait(inflight['operation_id'])
        assert s.wait_failed(queued['operation_id'])['error']=='source_credentials_required'
        r=s.request('GET','/v1/repositories/'+queued['repository_id'])
        s.request('POST','/v1/url-imports/'+queued['operation_id']+'/retry',{'username':'fixture','token':source.token},version=r['version'],key=str(uuid.uuid4()))
        s.wait(queued['operation_id'])
        # URL credentials/query strings/other protocols never become durable intent.
        for url in ['http://example.com/r.git','ssh://git@example.com/r.git','https://secret@example.com/r.git','https://example.com/r.git?token=secret']:
            s.api('POST','/v1/url-imports',{'source_url':url,'name':'Rejected'},key=str(uuid.uuid4()),expected=422)
        # Even in the fixture, only literal loopback gets the development exception.
        blocked=s.request('POST','/v1/url-imports',{'source_url':'https://169.254.169.254/repo.git','name':'Blocked'},key=str(uuid.uuid4()))
        assert s.wait_failed(blocked['operation_id'])['error']=='source_address_blocked'
        before=len(source.requests);redirect=create('/redirect.git','Redirect source');s.wait_failed(redirect['operation_id'])
        assert all(path.startswith('/redirect.git') for path in source.requests[before:]),source.requests[before:]
        # No raw credential in durable data, worker output, native config or logs.
        needle=source.token.encode()
        for base in (root/'data',worker.root):
            for path in base.rglob('*'):
                if path.is_file():assert needle not in path.read_bytes(),str(path)
        for log in (worker.log,root/'service.log'):assert needle not in log.read_bytes()
        # Explicit purge drains/removes worker artifacts and leaves a permanent fence.
        s.transition(private['repository_id'],'delete')
        r=s.request('GET','/v1/repositories/'+private['repository_id'])
        purge=s.request('POST','/v1/repositories/'+private['repository_id']+'/purge',{'confirm_name':r['name']},version=r['version'],key=str(uuid.uuid4()));s.wait(purge['operation_id'])
        assert not (worker.root/private['repository_id']).exists()
        assert (worker.root/'.tombstones'/private['repository_id']).exists()
        print('URL import: verified HTTPS/public/private/retry/empty/redirect/SSRF/secrets/purge passed')
    finally:s.stop();worker.close();source.close()


if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='cpgit-url-import-') as directory:integration(Path(directory))
