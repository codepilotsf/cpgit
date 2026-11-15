#!/usr/bin/env python3
"""Disposable browser/SMTP/daemon integration; no external mail, TLS or target host."""
import argparse
import base64
import hashlib
import http.client
from http.cookies import SimpleCookie
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import re
import signal
import socket
import socketserver
import subprocess
import tempfile
import threading
import time
import urllib.parse
import uuid
from integration import Service, BIN, run


class Forms(HTMLParser):
    def __init__(self, html):
        super().__init__(); self.forms=[]; self.current=None; self.feed(html)
    def handle_starttag(self, tag, attrs):
        attrs=dict(attrs)
        if tag=='form': self.current={'url':attrs.get('action',''), 'fields':{}}; self.forms.append(self.current)
        if self.current is not None and tag=='input' and attrs.get('name'):
            if attrs.get('type')!='checkbox' or 'checked' in attrs:
                self.current['fields'][attrs['name']]=attrs.get('value','on' if attrs.get('type')=='checkbox' else '')
    def handle_endtag(self, tag):
        if tag=='form': self.current=None
    def find(self, action):
        return next(f for f in self.forms if f['fields'].get('action')==action or f['url']==action)


class SMTP(socketserver.ThreadingTCPServer):
    allow_reuse_address=True; daemon_threads=True
    def __init__(self, root):
        class Handler(socketserver.StreamRequestHandler):
            def handle(self):
                self.connection.settimeout(10)
                def reply(s): self.wfile.write(s.encode()+b'\r\n'); self.wfile.flush()
                reply('220 localhost disposable SMTP')
                recipient=''
                while line:=self.rfile.readline():
                    text=line.decode(errors='replace').strip()
                    if text.upper().startswith(('EHLO','HELO')): reply('250 localhost')
                    elif text.upper().startswith('RCPT TO:'): recipient=text.split(':',1)[1].strip().strip('<>'); reply('250 OK')
                    elif text.upper()=='DATA':
                        reply('354 Send data')
                        data=[]
                        while line:=self.rfile.readline():
                            if line in (b'.\r\n',b'.\n'): break
                            data.append(line)
                        code=re.search(r'code is (\d{8})',b''.join(data).decode(errors='replace'))
                        if code:
                            with self.server.lock:
                                self.server.codes[recipient]=code.group(1)
                                (root/'mailbox.json').write_text(json.dumps(self.server.codes))
                                (root/'mailbox.json').chmod(0o600)
                        reply('250 queued')
                    elif text.upper()=='QUIT': reply('221 Bye'); break
                    else: reply('250 OK')
        super().__init__(('127.0.0.1',0),Handler); self.codes={}; self.lock=threading.Lock()
        threading.Thread(target=self.serve_forever,daemon=True).start()
    def code(self,email):
        for _ in range(100):
            with self.lock: code=self.codes.get(email)
            if code:return code
            time.sleep(.03)
        raise AssertionError('disposable SMTP did not receive a code')
    def clear(self,email):
        with self.lock:self.codes.pop(email,None)


class Browser:
    def __init__(self,port):self.port=port;self.cookies={};self.origin=f'http://127.0.0.1:{port}'
    def request(self,method,path,form=None,headers=None,expected=200,raw=None):
        head={'Cookie':'; '.join(k+'='+v for k,v in self.cookies.items())}
        if method=='POST':head['Origin']=self.origin
        if form is not None:head['Content-Type']='application/x-www-form-urlencoded';raw=urllib.parse.urlencode(form)
        head.update(headers or {})
        conn=http.client.HTTPConnection('127.0.0.1',self.port,timeout=15);conn.request(method,path,raw,head);res=conn.getresponse();data=res.read();out=dict(res.getheaders())
        for key,value in res.getheaders():
            if key.lower()=='set-cookie':
                cookie=SimpleCookie();cookie.load(value)
                for k,v in cookie.items():
                    if v['max-age']=='0':self.cookies.pop(k,None)
                    else:self.cookies[k]=v.value
        status=res.status;conn.close()
        assert status==expected,(method,path,status,expected,data[:600].decode(errors='replace'))
        return out,data
    def page(self,path):return self.request('GET',path)[1].decode()
    def submit(self,html,action,**values):
        form=Forms(html).find(action);fields={**form['fields'],**values};return self.request('POST',form['url'],fields,expected=303)
    def login(self,email,smtp):
        smtp.clear(email);page=self.page('/login');self.submit(page,'/login',email=email);page=self.page('/login');code=smtp.code(email);form=Forms(page).find('/login/verify');old_cookie='; '.join(k+'='+v for k,v in self.cookies.items());fields={**form['fields'],'code':code};self.request('POST','/login/verify',fields,expected=303)
        self.request('POST','/login/verify',fields,headers={'Cookie':old_cookie},expected=401)
    def csrf(self):
        return Forms(self.page('/repositories')).find('/logout')['fields']['csrf']
    def upload(self,part,data,expected=200):
        response=self.request('POST','/api/upload/'+part,headers={'Content-Type':'application/json','X-CSRF-Token':self.csrf()},raw=json.dumps(data),expected=expected)[1]
        return json.loads(response) if expected < 400 else None


def fixture(root,preview=False):
    smtp=SMTP(root);s=Service(root);web=None
    try:
        s.stop()
        mail=root/'mail.toml';mail.write_text(f'server="127.0.0.1"\nport={smtp.server_address[1]}\nfrom="cpgit@example.com"\ntls="development"\n');mail.chmod(0o600)
        with s.cfg.open('a') as f:f.write(f'web_uid={os.getuid()}\nweb_gid={os.getgid()}\nweb_mail_file="{mail}"\n')
        s.start();s.request('PATCH',f'/v1/users/{s.operator}',{'email':'owner@example.com'},version=1)
        with socket.socket() as listener:listener.bind(('127.0.0.1',0));port=listener.getsockname()[1]
        config=root/'web.toml';config.write_text(f'listen="127.0.0.1:{port}"\npublic_origin="http://127.0.0.1:{port}"\nsocket="{root}/run/web.sock"\ndaemon_uid={os.getuid()}\ndevelopment=true\n');config.chmod(0o600)
        web_log=open(root/'web.log','w+');web=subprocess.Popen([str(BIN),'web','--web-config',str(config)],stdout=web_log,stderr=web_log)
        owner=Browser(port)
        for _ in range(100):
            try:owner.page('/login');break
            except OSError:time.sleep(.03)
        else:raise AssertionError('web startup failed: '+(root/'web.log').read_text())
        # Browser-side guards, including the previously empty-cookie case.
        owner.request('POST','/login',{'email':'owner@example.com'},expected=403)
        owner.request('GET','/login',headers={'Host':'attacker.example'},expected=403)
        login=owner.page('/login');form=Forms(login).find('/login')
        owner.request('POST','/login',{**form['fields'],'email':'owner@example.com'},headers={'Origin':'https://attacker.example'},expected=403)
        owner.login('owner@example.com',smtp)
        html=owner.page('/repositories');assert 'New repository' in html
        head,_=owner.request('GET','/repositories');assert "frame-ancestors 'none'" in head['content-security-policy'];assert head['cache-control']=='no-store'
        # Stable idempotency is carried by the form, including a browser retry.
        create=owner.page('/repositories/new');head,_=owner.submit(create,'create_repository',name='Studio website',default_branch='main',clone_name='studio-website');op=urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0];s.wait(op)
        head2,_=owner.submit(create,'create_repository',name='Studio website',default_branch='main',clone_name='studio-website');assert head2['location']==head['location']
        repo=s.request('GET','/v1/operations/'+op)['repository_id'];private=s.provision('Private ungranted')
        malicious=s.provision('<script>alert(1)</script>',clone_name='escaped-name')
        html=owner.page('/repositories');assert '&lt;script&gt;alert(1)&lt;/script&gt;' in html and '<script>alert(1)</script>' not in html
        # Accounts are enrolled on service identities; users have no implicit grants.
        owner.submit(owner.page('/users'),'create_user',display_name='Regular member',email='member@example.com')
        member=next(u['id'] for u in s.request('GET','/v1/users')['items'] if u['display_name']=='Regular member')
        regular=Browser(port);regular.login('member@example.com',smtp);html=regular.page('/repositories');assert 'Studio website' not in html
        s.acl(repo,[(member,'reader')]);html=regular.page('/repositories');assert 'Studio website' in html and 'Private ungranted' not in html
        regular.request('GET','/users',expected=403);regular.request('GET',f'/repository?id={private}',expected=404)
        csrf=regular.csrf();regular.request('POST','/actions',{'csrf':csrf,'action':'create_user','display_name':'Escalation','email':'escalation@example.com'},expected=403)
        regular.request('POST','/actions',{'csrf':'bad','action':'create_user'},expected=403)
        s.acl(repo,[(member,'admin')]);html=regular.page('/repository?id='+repo);assert 'Save repository' in html
        stale=Forms(html).find('update_repository');metadata=s.request('GET','/v1/repositories/'+repo);s.request('PATCH','/v1/repositories/'+repo,{'name':'Studio website updated'},version=metadata['version'])
        regular.request('POST','/actions',{**stale['fields'],'name':'Stale edit','clone_name':'studio-website','default_branch':'main'},expected=412)
        # Personal keys still pass native parsing and retain revoked fingerprints.
        key_path=root/'browser-key';run(['ssh-keygen','-q','-t','ed25519','-N','','-f',key_path]);regular.submit(regular.page('/keys'),'add_key',label='Browser test',public_key=key_path.with_suffix('.pub').read_text().strip())
        key=s.request('GET',f'/v1/users/{member}/keys')['items'][0]['id'];regular.submit(regular.page(f'/confirm?action=revoke_key&key={key}&user={member}'),'revoke_key');assert 'revoked' in regular.page('/keys')
        # Real native Git input goes through bounded upload chunks and the existing import job.
        source=root/'source';run(['git','init','-b','main',source]);(source/'README.md').write_text('Disposable browser import\n');run(['git','-C',source,'add','.']);run(['git','-C',source,'-c','user.name=Fixture','-c','user.email=fixture@example.com','commit','-m','Fixture']);bundle=root/'source.bundle';run(['git','-C',source,'bundle','create',bundle,'--branches','--tags']);payload=bundle.read_bytes();oid=run(['git','-C',source,'rev-parse','HEAD']).stdout.strip()
        manifest={'version':1,'repository_id':str(uuid.uuid4()),'name':'Browser import','object_format':'sha1','default_branch':'main','refs':{'refs/heads/main':oid},'state':'active','created_at':int(time.time()),'bundle_sha256':hashlib.sha256(payload).hexdigest(),'bundle_bytes':len(payload)}
        (root/'source.manifest.json').write_text(json.dumps(manifest))
        upload=owner.upload('start',{'manifest':manifest},201)['upload_id']
        owner.upload('finish',{'upload_id':upload},422)
        offset=0
        while offset<len(payload):
            part=payload[offset:offset+128];body={'upload_id':upload,'offset':offset,'data':base64.b64encode(part).decode()};result=owner.upload('chunk',body);assert result['next_offset']==offset+len(part);assert owner.upload('chunk',body)==result;offset+=len(part)
            if offset == 128:
                # A stopped browser/server must not lose committed chunks. An
                # inactive lease releases admission only, never retained bytes.
                import sqlite3
                s.stop()
                with sqlite3.connect(root/'data/control/service.sqlite3') as db:db.execute('UPDATE web_uploads SET last_activity=? WHERE id=?',(int(time.time())-301,upload))
                s.start()
                assert s.request('GET','/v1/storage')['reserved_bytes']==0
                saved=owner.upload('status',{'upload_id':upload});assert saved['next_offset']==128
                assert s.request('GET','/v1/storage')['reserved_bytes']==len(payload)-128
        owner.upload('chunk',{'upload_id':upload,'offset':0,'data':base64.b64encode(b'wrong').decode()},409)
        owner.upload('finish',{'upload_id':upload});owner.upload('finish',{'upload_id':upload})
        html=owner.page('/repositories/import');head,_=owner.submit(html,'import_repository',upload_id=upload,clone_name='browser-import');import_op=urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0];result=s.wait(import_op);imported=result['repository_id'];assert run(['git','--git-dir',root/'data/repos'/imported[:2]/(imported+'.git'),'rev-parse','refs/heads/main']).stdout.strip()==oid
        # Export is streamed, with the daemon checking current access per chunk.
        head,_=owner.submit(owner.page('/repository?id='+imported),'export');export_op=urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0];s.wait(export_op)
        downloaded=owner.request('GET',f'/downloads/{export_op}/bundle')[1];export_manifest=json.loads(owner.request('GET',f'/downloads/{export_op}/manifest')[1]);assert hashlib.sha256(downloaded).hexdigest()==export_manifest['bundle_sha256'];assert export_manifest['refs']==manifest['refs']
        # Lifecycle controls preserve the established retained-data semantics.
        head,_=owner.submit(owner.page(f'/confirm?action=archive&repository={imported}'),'archive');s.wait(urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0]);assert s.request('GET','/v1/repositories/'+imported)['state']=='archived'
        head,_=owner.submit(owner.page(f'/confirm?action=delete&repository={imported}'),'delete');s.wait(urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0]);assert (root/'data/repos'/imported[:2]/(imported+'.git')).exists()
        head,_=owner.submit(owner.page(f'/confirm?action=restore&repository={imported}'),'restore');s.wait(urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0]);assert s.request('GET','/v1/repositories/'+imported)['state']=='archived'
        # Email reenrollment and disable invalidate live browser sessions without
        # moving repository identity, SSH keys, memberships, or API credentials.
        user=next(u for u in s.request('GET','/v1/users')['items'] if u['id']==member);s.request('PATCH','/v1/users/'+member,{'email':'changed@example.com'},version=user['version']);regular.request('GET','/keys',expected=303)
        regular.login('changed@example.com',smtp);user=next(u for u in s.request('GET','/v1/users')['items'] if u['id']==member);s.request('PATCH','/v1/users/'+member,{'enabled':False},version=user['version']);regular.request('GET','/repositories',expected=303)
        # Policy database and SMTP secrets never appear in rendered screens.
        for path in ['/repositories','/users','/keys','/operations','/audit','/storage','/settings']:
            html=owner.page(path);assert s.token not in html and str(root/'data/control') not in html
        owner.request('POST','/logout',{'csrf':owner.csrf()},expected=303);owner.request('GET','/repositories',expected=303)
        print('PASS: email OTP, cookies/Origin/CSRF, scoped roles, stale edits, key revocation, idempotent forms, native bundle import/export, lifecycle, and session invalidation',flush=True)
        if preview:
            # Keep only this task's disposable local fixture alive for visual review.
            (root/'preview.json').write_text(json.dumps({'url':f'http://127.0.0.1:{port}','email':'owner@example.com','root':str(root)}))
            print(f'PREVIEW URL: http://127.0.0.1:{port}',flush=True)
            stop=threading.Event();signal.signal(signal.SIGTERM,lambda *_:stop.set());signal.signal(signal.SIGINT,lambda *_:stop.set())
            while not stop.wait(1):pass
    finally:
        if web and web.poll() is None:web.terminate();web.wait(timeout=15)
        s.stop();s.log.close();smtp.shutdown();smtp.server_close()


if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('--preview-dir',type=Path);args=parser.parse_args()
    if args.preview_dir:
        root=args.preview_dir.resolve();root.mkdir(parents=True,exist_ok=False);fixture(root,True)
    else:
        with tempfile.TemporaryDirectory(prefix='cpgit-web-') as directory:fixture(Path(directory))
