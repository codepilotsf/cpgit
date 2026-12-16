#!/usr/bin/env python3
"""Disposable browser/SMTP/daemon integration; no external mail, TLS or target host."""
import argparse
import base64
import fcntl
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
from url_import import Source, Worker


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
    smtp=SMTP(root);s=Service(root);web=None;fetch=None;remote_source=None
    try:
        s.stop()
        source_root=root/'url-source';source_root.mkdir();remote_source=Source(source_root)
        fetch_root=root/'url-worker';fetch_root.mkdir();fetch=Worker(fetch_root,remote_source)
        with s.cfg.open('a') as f:f.write(f'fetch_socket="{fetch.socket}"\n')
        s.cfg.write_text(s.cfg.read_text().replace('max_blob_bytes = 4096','max_blob_bytes = 262144').replace('max_receive_pack_bytes = 65536','max_receive_pack_bytes = 1048576'))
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
        old_session='; '.join(k+'='+v for k,v in owner.cookies.items())
        owner.login('owner@example.com',smtp)
        owner.request('GET','/repositories',headers={'Cookie':old_session},expected=303)
        anonymous=Browser(port)
        for path in ['/repositories','/status','/browse?id='+str(uuid.uuid4())]:anonymous.request('GET',path,expected=303)
        html=owner.page('/repositories');assert 'New repository' in html
        assert '<option value="active" selected>Active</option>' in html and 'All states' not in html
        assert '<option value="error"' not in html and '<option value="provisioning"' not in html
        assert 'z-action="@change repositoryFilters.apply"' in html
        assert '/assets/zjax-3.1.2.js' in html
        assert '/assets/zjax-3.1.2.js' not in anonymous.page('/login')
        asset_head,asset=owner.request('GET','/assets/zjax-3.1.2.js');assert 'javascript' in asset_head['content-type'] and b'zjax' in asset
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
        listing=owner.page('/repositories');assert f'href="/browse?id={repo}"' in listing and 'class="repo-details"' in listing and 'href="/repositories?selected=' in listing
        assert 'Manage repository' in owner.page('/repositories?selected='+repo)
        regular.request('GET','/users',expected=403);regular.request('GET','/users?access=other',expected=403);regular.request('GET','/users?access=disabled',expected=403);regular.request('GET','/status',expected=403);regular.request('GET',f'/repository?id={private}',expected=404)
        member_token=s.request('POST','/v1/tokens',{'user_id':member,'scopes':['read']})['token']
        s.api('GET','/v1/users?access=other',token=member_token,expected=403);s.api('GET','/v1/users',token=member_token,expected=403)
        csrf=regular.csrf();regular.request('POST','/actions',{'csrf':csrf,'action':'create_user','display_name':'Escalation','email':'escalation@example.com'},expected=403)
        regular.request('POST','/actions',{'csrf':'bad','action':'create_user'},expected=403)
        s.acl(repo,[(member,'admin')]);html=regular.page('/repository?id='+repo);assert 'Save repository' in html
        regular.request('GET',f'/confirm?action=purge&repository={repo}',expected=403)
        regular.request('POST','/actions',{'csrf':regular.csrf(),'action':'update_user','user':member,'version':'1','service_admin':'on'},expected=403)
        assert 'No commits yet' in regular.page('/browse?id='+repo)
        stale=Forms(html).find('update_repository');metadata=s.request('GET','/v1/repositories/'+repo);s.request('PATCH','/v1/repositories/'+repo,{'name':'Studio website updated'},version=metadata['version'])
        regular.request('POST','/actions',{**stale['fields'],'name':'Stale edit','clone_name':'studio-website','default_branch':'main'},expected=412)
        # Personal keys still pass native parsing and retain revoked fingerprints.
        key_path=root/'browser-key';run(['ssh-keygen','-q','-t','ed25519','-N','','-f',key_path]);regular.submit(regular.page('/keys'),'add_key',label='Browser test',public_key=key_path.with_suffix('.pub').read_text().strip())
        key=s.request('GET',f'/v1/users/{member}/keys')['items'][0]['id'];regular.submit(regular.page(f'/confirm?action=revoke_key&key={key}&user={member}'),'revoke_key');assert 'revoked' in regular.page('/keys')
        # Real native Git input goes through bounded upload chunks and the existing import job.
        source=root/'source';run(['git','init','-b','main',source])
        (source/'README.md').write_text('# Browser fixture\n\n**Read only**\n\n<script>window.pwned=1</script><img src=x onerror="window.pwned=2"><iframe srcdoc=x></iframe>\n\n[bad](javascript:alert(1))\n[external](https://example.com/docs)\n[plain](http://example.com/plain)\n[protocol](//example.com/track)\n![pixel](https://example.com/pixel.png)\n\n[nested target](d%C3%ADr/%E6%97%A5%E6%9C%AC%E8%AA%9E%20%26%20%25%3F%23%2B.txt)\n[escape](../outside.txt)\n')
        (source/'docs').mkdir();(source/'docs'/'README.md').write_text('# Docs readme\n\n[Parent readme](../README.md)\n[Guide](guide%20notes.md)\n[Escape](../../outside.txt)\n')
        (source/'docs'/'guide notes.md').write_text('# Guide notes\n\n-- Old line\n\n**Markdown bold**\n\n<script>window.raw=1</script>\n')
        (source/'src').mkdir();(source/'src'/'main.rs').write_text('fn main() {\n    // fixture comment\n    let value = "source";\n    let count = 42;\n    println!("{value} {count}");\n}\n')
        (source/'leading.txt').write_text('\nFirst line\n')
        (source/'binary.bin').write_bytes(b'\x00\x01\xff')
        (source/'large.txt').write_text('x'*(129*1024))
        (source/'dír').mkdir();(source/'dír'/'日本語 & %?#+.txt').write_text('<script>plain text stays escaped</script>\n')
        (source/'link').symlink_to('/etc/passwd')
        for n in range(105):(source/f'file-{n:03}.txt').write_text(f'File {n}\n')
        run(['git','-C',source,'add','.']);run(['git','-C',source,'-c','user.name=Fixture','-c','user.email=fixture@example.com','commit','-m','Fixture'])
        (source/'docs'/'guide notes.md').write_text('# Guide notes\n\n++ New line\n\n**Markdown bold**\n\nUpdated\n\n<script>window.raw=1</script>\n')
        (source/'dír'/'日本語 & %?#+.txt').write_text('<script>plain text stays escaped</script>\nupdated\n')
        (source/'binary.bin').write_bytes(b'\x00\x01\xff\x02')
        run(['git','-C',source,'add','.']);run(['git','-C',source,'-c','user.name=Fixture','-c','user.email=fixture@example.com','commit','-m','Update docs and binary'])
        change=run(['git','-C',source,'rev-parse','HEAD']).stdout.strip()
        (source/'large.txt').write_text('y'*(129*1024))
        (source/'large2.txt').write_text('z'*(129*1024))
        run(['git','-C',source,'add','.']);run(['git','-C',source,'-c','user.name=Fixture','-c','user.email=fixture@example.com','commit','-m','Oversized diff'])
        oversized=run(['git','-C',source,'rev-parse','HEAD']).stdout.strip()
        for n in range(21):run(['git','-C',source,'-c','user.name=Fixture','-c','user.email=fixture@example.com','commit','--allow-empty','-m',f'Recent commit {n}'])
        oid=run(['git','-C',source,'rev-parse','HEAD']).stdout.strip()
        run(['git','-C',source,'branch','topic/日本語'])
        subprocess.run(['git','-C',str(source),'update-ref','--stdin'],input=''.join(f'create refs/heads/branch-{n:03} {oid}\n' for n in range(101)),text=True,check=True,capture_output=True)
        bundle=root/'source.bundle';run(['git','-C',source,'bundle','create',bundle,'--branches','--tags']);payload=bundle.read_bytes()
        refs={line.split(' ',1)[1]:line.split(' ',1)[0] for line in run(['git','-C',source,'show-ref']).stdout.splitlines()}
        manifest={'version':1,'repository_id':str(uuid.uuid4()),'name':'Browser import','object_format':'sha1','default_branch':'main','refs':refs,'state':'active','created_at':int(time.time()),'bundle_sha256':hashlib.sha256(payload).hexdigest(),'bundle_bytes':len(payload)}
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
        # URL import is the primary browser flow, nested under New repository.
        assert 'href="/repositories/import"' not in owner.page('/repositories')
        assert 'Import from URL' in owner.page('/repositories/new')
        url_form=owner.page('/repositories/import');assert 'type="password"' in url_form and 'maxlength="2048"' in url_form
        denied=Forms(url_form).find('import_url')['fields']
        owner.request('POST','/actions',{**denied,'source_url':remote_source.url+'/private.git','name':'CSRF blocked','csrf':'incorrect'},expected=403)
        invalid={**denied,'source_url':'http://example.com/repo.git','name':'Invalid URL','token':'never-echo-this-test-token'}
        error=owner.request('POST','/actions',invalid,expected=422)[1]
        assert b'Use an HTTPS clone URL' in error and b'never-echo-this-test-token' not in error
        url_form=owner.page('/repositories/import')
        fields={**Forms(url_form).find('import_url')['fields'],'source_url':remote_source.url+'/private.git','name':'URL browser import','username':'fixture','token':remote_source.token}
        head,_=owner.request('POST','/actions',fields,expected=303)
        duplicate,_=owner.request('POST','/actions',fields,expected=303);assert duplicate['location']==head['location']
        url_op=urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0];s.wait(url_op)
        assert 'completed' in owner.page('/operation?id='+url_op)
        head,_=owner.submit(owner.page('/repositories/import'),'import_url',source_url=remote_source.url+'/private.git',name='URL retry browser',username='fixture',token='invalid')
        retry_op=urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0];s.wait_failed(retry_op)
        assert 'Retry import' in owner.page('/operation?id='+retry_op)
        retry_form=owner.page('/repositories/import?retry='+retry_op);assert remote_source.token not in retry_form
        owner.submit(retry_form,'retry_url',username='fixture',token=remote_source.token);s.wait(retry_op)
        html=owner.page('/repositories/import/bundle');head,_=owner.submit(html,'import_repository',upload_id=upload,clone_name='browser-import');import_op=urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0];result=s.wait(import_op);imported=result['repository_id'];assert run(['git','--git-dir',root/'data/repos'/imported[:2]/(imported+'.git'),'rev-parse','refs/heads/main']).stdout.strip()==oid
        # Read-only browsing: real Git, exact Unicode paths, bounded pages and safe rendering.
        s.acl(imported,[(member,'reader')])
        page=regular.page('/browse?id='+imported)
        assert '<h1>Browser fixture</h1>' in page and '<strong>Read only</strong>' in page
        assert '<script>window.pwned' not in page and '<img ' not in page and '<iframe' not in page and 'href="javascript:' not in page
        assert 'href="https://example.com/docs"' in page and 'href="http://example.com/plain"' in page
        assert 'href="//example.com' not in page and 'src="https://example.com/pixel.png' not in page
        assert 'aria-label="Repository sections"' in page and '>Code</a>' in page and '>Commits</a>' in page and '>Settings</a>' in page
        assert 'class="heading repo-heading"' in page and 'class="repo-meta"' in page and 'Your access: <strong>reader</strong>' in page
        assert 'Read-only files, commits and repository settings.' not in page and 'Snapshot ' not in page and '<h2>Files</h2>' not in page
        assert 'aria-label="Breadcrumb"' not in page and 'Latest commit' in page and f'revision={oid}' in page
        assert '<div class="file-browser"><div class="commit-bar">' in page and 'class="file-list"' in page
        assert 'id="branch-select"' in page and 'Open branch' not in page
        assert 'id="clone-url"' in page and 'SSH clone URL' not in page
        assert 'aria-label="Copy clone URL"' in page and '>Copy clone URL<' not in page
        assert '<svg class="file-icon"' in page and 'aria-label="Folder"' in page and 'aria-label="File"' in page
        assert page.index('>docs<') < page.index('>file-000.txt<')
        nested_href=f'/browse?id={imported}&amp;branch=main&amp;path='+urllib.parse.quote('dír/日本語 & %?#+.txt',safe='')
        assert nested_href in page and 'path=outside.txt' not in page
        assert 'Older commits' not in page and 'Next page' in page and 'Up to 100 entries per page.' in page and 'More branches' in page
        assert 'branch-099' in page and 'file-104.txt' not in page
        assert 'file-104.txt' in regular.page('/browse?id='+imported+'&after=file-098.txt')
        history=regular.page('/browse?id='+imported+'&history=true')
        assert 'Recent commit 20' in history and f'href="/browse?id={imported}&amp;branch=main&amp;revision={oid}"' in history
        assert 'aria-current="page">Commits</a>' in history and 'Older commits' in history
        assert 'id="clone-url"' not in history and 'Copy clone URL' not in history and '<h2>Commits</h2>' not in history
        assert 'Up to 20 commits per page.' not in history and 'Snapshot ' not in history
        older=regular.page('/browse?id='+imported+'&history=true&commit_page=1')
        assert 'Fixture' in older and 'Update docs and binary' in older and 'Oversized diff' in older
        legacy=regular.page('/browse?id='+imported+'&commit_page=1')
        assert 'Fixture' in legacy and 'Commits' in legacy and 'Newer commits' in legacy
        assert 'topic/日本語' in regular.page('/browse?id='+imported+'&branches_after=branch-099')
        branch_name='topic/日本語';branch_q=urllib.parse.quote(branch_name,safe='')
        branch_tab=regular.page('/browse?id='+imported+'&branch='+branch_q)
        assert f'<option value="{branch_name}" selected>' in branch_tab
        assert f'href="/browse?id={imported}&amp;branch={branch_q}"' in branch_tab
        assert f'href="/browse?id={imported}&amp;history=true&amp;branch={branch_q}"' in branch_tab
        assert f'href="/repository?id={imported}&amp;branch={branch_q}"' in branch_tab
        commits_branch=regular.page('/browse?id='+imported+'&history=true&branch='+branch_q)
        assert f'href="/browse?id={imported}&amp;branch={branch_q}"' in commits_branch
        assert f'href="/repository?id={imported}&amp;branch={branch_q}"' in commits_branch
        assert f'href="/browse?id={imported}&amp;branch={branch_q}&amp;revision={oid}"' in commits_branch
        settings_branch=regular.page('/repository?id='+imported+'&branch='+branch_q)
        assert f'href="/browse?id={imported}&amp;branch={branch_q}"' in settings_branch
        assert f'href="/browse?id={imported}&amp;history=true&amp;branch={branch_q}"' in settings_branch
        docs=regular.page('/browse?id='+imported+'&path=docs')
        assert '<h1>Docs readme</h1>' in docs
        assert 'aria-label="Breadcrumb"' in docs and 'Repository root' in docs and 'class="commit-bar"' in docs
        assert 'id="clone-url"' not in docs and 'Copy clone URL' not in docs
        assert '<h2>Files</h2>' not in docs and 'Up to 100 entries per page.' not in docs
        assert '<div class="file-header"><h2>README.md</h2><div class="file-actions">' in docs
        assert f'href="/browse?id={imported}&amp;branch=main&amp;path=docs%2FREADME.md&amp;raw=1"' in docs
        assert f'href="/browse?id={imported}&amp;branch=main&amp;path=README.md"' in docs
        assert f'href="/browse?id={imported}&amp;branch=main&amp;path=docs%2Fguide%20notes.md"' in docs
        assert 'path=outside.txt' not in docs
        guide=regular.page('/browse?id='+imported+'&path=docs/guide%20notes.md')
        assert '<h1>Guide notes</h1>' in guide and '<strong>Markdown bold</strong>' in guide
        assert 'aria-label="Breadcrumb"' in guide and 'class="commit-bar"' not in guide and 'Latest commit' not in guide
        assert 'id="clone-url"' not in guide and 'Copy clone URL' not in guide
        assert '<div class="file-header"><div class="file-actions">' in guide
        guide_q=urllib.parse.quote_plus('docs/guide notes.md',safe='')
        assert f'href="/browse?id={imported}&amp;branch=main&amp;path={guide_q}&amp;raw=1"' in guide
        assert '<script>window.raw=1</script>' not in guide and 'Copy contents' in guide and 'data-copy-target="#file-contents"' in guide
        assert '<pre class="copy-source" hidden><code id="file-contents">' in guide and '<textarea id="file-contents"' not in guide
        raw_guide=regular.page('/browse?id='+imported+'&path=docs/guide%20notes.md&raw=1')
        assert 'raw-source' in raw_guide and '&lt;script&gt;window.raw=1&lt;/script&gt;' in raw_guide and '<h1>Guide notes</h1>' not in raw_guide
        assert '>Rendered</a>' in raw_guide
        source_page=regular.page('/browse?id='+imported+'&path=src/main.rs')
        assert 'class="source"' in source_page and 'class="line"' in source_page
        assert 'tok-kw' in source_page and 'tok-str' in source_page and 'tok-com' in source_page and 'Copy contents' in source_page
        assert 'class="commit-bar"' not in source_page and '&amp;raw=1' in source_page
        raw_source=regular.page('/browse?id='+imported+'&path=src/main.rs&raw=1')
        assert 'raw-source' in raw_source and 'fn main() {' in raw_source
        leading=regular.page('/browse?id='+imported+'&path=leading.txt')
        assert '<code id="file-contents">\nFirst line\n</code>' in leading
        unicode_path=urllib.parse.urlencode({'id':imported,'branch':'topic/日本語','path':'dír/日本語 & %?#+.txt'})
        assert '&lt;script&gt;plain text stays escaped&lt;/script&gt;' in regular.page('/browse?'+unicode_path)
        assert 'binary or non-UTF-8' in regular.page('/browse?id='+imported+'&path=binary.bin')
        assert 'limited to 128 KiB' in regular.page('/browse?id='+imported+'&path=large.txt')
        assert '/etc/passwd' in regular.page('/browse?id='+imported+'&path=link')
        change_page=regular.page(f'/browse?id={imported}&branch=main&revision={change}')
        assert 'Update docs and binary' in change_page and '3 files changed' in change_page
        assert '+4' in change_page and '-1' in change_page
        assert 'class="diff-file"' in change_page and 'class="diff-line add"' in change_page and 'class="diff-line del"' in change_page
        assert 'class="diff-line del">--- Old line</span>' in change_page
        assert 'class="diff-line add">+++ New line</span>' in change_page
        assert 'class="diff-line meta">+++ b/docs/guide notes.md' in change_page
        assert 'Binary' in change_page and 'Binary file' in change_page and 'dír/日本語' in change_page
        assert '<script>plain text stays escaped</script>' not in change_page
        assert 'id="clone-url"' not in change_page and 'Copy clone URL' not in change_page and 'Snapshot ' not in change_page
        empty_page=regular.page(f'/browse?id={imported}&branch=main&revision={oid}')
        assert 'No file changes' in empty_page and 'Recent commit 20' in empty_page
        unavailable=regular.page(f'/browse?id={imported}&branch=main&revision={oversized}')
        assert 'Diff unavailable' in unavailable and '256 KiB' in unavailable
        regular.request('GET','/browse?id='+imported+'&path=../control',expected=422)
        regular.request('GET','/browse?id='+imported+'&revision=HEAD',expected=422)
        regular.request('GET','/browse?id='+private,expected=404)
        settings_page=regular.page('/repository?id='+imported)
        assert 'aria-label="Repository sections"' in settings_page and 'aria-current="page">Settings</a>' in settings_page
        assert 'class="heading repo-heading"' in settings_page and 'Repository settings, access and lifecycle.' not in settings_page
        assert 'id="clone-url"' not in settings_page and 'Copy clone URL' not in settings_page
        assert 'Default branch' in settings_page
        # Exercise the backend directly too; HTML navigation is not its authorization boundary.
        def bridge(path,body,expected):
            sock=socket.socket(socket.AF_UNIX);sock.connect(str(root/'run/web.sock'))
            conn=http.client.HTTPConnection('localhost');conn.sock=sock
            conn.request('POST',path,json.dumps(body),{'Content-Type':'application/json'})
            response=conn.getresponse();value=json.loads(response.read());assert response.status==expected,(path,response.status,value);conn.close();return value
        session=next(v for k,v in regular.cookies.items() if k.endswith('-session'))
        bridge('/browse',{'session':session,'repository':imported,'path':'dír/日本語 & %?#+.txt'},200)
        bridge('/browse',{'session':session,'repository':private},404)
        bridge('/browse',{'session':session,'repository':imported,'branch':'--evil'},404)
        history_bridge=bridge('/browse',{'session':session,'repository':imported,'history':True},200)
        assert len(history_bridge['commits'])==20 and history_bridge['commits_next_page']==1
        detail_bridge=bridge('/browse',{'session':session,'repository':imported,'revision':change},200)['detail']
        assert detail_bridge['id']==change and detail_bridge['unavailable'] is False and len(detail_bridge['files'])==3
        bridge('/request',{'session':session,'method':'GET','path':f'/v1/users/{s.operator}/keys'},404)
        s.acl(imported,[])
        regular.request('GET','/browse?id='+imported,expected=404)
        regular.request('GET',f'/browse?id={imported}&history=true',expected=404)
        regular.request('GET',f'/browse?id={imported}&revision={change}',expected=404)
        bridge('/browse',{'session':session,'repository':imported},404)
        bridge('/browse',{'session':session,'repository':imported,'revision':change},404)
        s.acl(imported,[(member,'reader')])
        # GUI purge submits retain exact-name, original-version and service-admin checks.
        purge=Forms(owner.page('/confirm?action=purge&repository='+imported)).find('purge')['fields']
        owner.request('POST','/actions',{**purge,'confirm_name':'wrong'},expected=409)
        owner.request('POST','/actions',{**purge,'confirm_name':'Browser import','version':'0'},expected=412)
        assert (root/'data/repos'/imported[:2]/(imported+'.git')).exists()
        assert 'Service status' in owner.page('/status') and 'Failed operations' in owner.page('/status')
        # A real failed native job and a storage-parked accepted job stay distinct.
        repo_path=root/'data/repos'/imported[:2]/(imported+'.git')
        marker=repo_path/'gitsvc-id';held=repo_path/'fixture-held-id';marker.rename(held)
        try:
            metadata=s.request('GET','/v1/repositories/'+imported)
            failed=s.request('POST',f'/v1/repositories/{imported}/exports',version=metadata['version'],key=str(uuid.uuid4()))['operation_id'];s.wait_failed(failed)
        finally:held.rename(marker)
        assert 'failed' in owner.page('/operation?id='+failed)
        assert 'retry OPERATION_UUID' in owner.page('/operation?id='+failed)
        assert 'operation.export' in owner.page('/audit?repository='+imported)
        assert failed in owner.page('/status')
        with (root/'data/locks'/(imported+'.lock')).open('r+') as gate:
            fcntl.flock(gate,fcntl.LOCK_EX)
            metadata=s.request('GET','/v1/repositories/'+imported)
            parked=s.request('POST',f'/v1/repositories/{imported}/exports',version=metadata['version'],key=str(uuid.uuid4()))['operation_id']
            s.stop();s.cfg.write_text(s.cfg.read_text().replace('minimum_free_bytes = 0','minimum_free_bytes = 4611686018427387904'));s.start()
            assert s.request('GET','/v1/health/ready')['ready'] is False
        status=owner.page('/status');assert 'Storage admission is paused' in status and parked in status
        assert 'still in progress' in owner.page('/operation?id='+parked)
        s.stop();s.cfg.write_text(s.cfg.read_text().replace('minimum_free_bytes = 4611686018427387904','minimum_free_bytes = 0'));s.start();s.wait(parked)
        # Export is streamed, with the daemon checking current access per chunk.
        head,_=owner.submit(owner.page('/repository?id='+imported),'export');export_op=urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0];s.wait(export_op)
        downloaded=owner.request('GET',f'/downloads/{export_op}/bundle')[1];export_manifest=json.loads(owner.request('GET',f'/downloads/{export_op}/manifest')[1]);assert hashlib.sha256(downloaded).hexdigest()==export_manifest['bundle_sha256'];assert export_manifest['refs']==manifest['refs']
        # Lifecycle controls preserve the established retained-data semantics.
        head,_=owner.submit(owner.page(f'/confirm?action=archive&repository={imported}'),'archive');s.wait(urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0]);assert s.request('GET','/v1/repositories/'+imported)['state']=='archived'
        # Repository defaults cannot reveal archived rows through an absent/invalid state.
        for state in ['', '?state=', '?state=all', '?state=unknown']:
            assert 'Browser import' not in owner.page('/repositories'+state)
        archived=owner.page('/repositories?state=archived&search=bRoWsEr')
        assert 'Browser import' in archived and 'Studio website updated' not in archived
        assert 'value="bRoWsEr"' in archived
        assert 'No matching repositories' in owner.page('/repositories?state=archived&search=missing')
        head,_=owner.submit(owner.page(f'/confirm?action=delete&repository={imported}'),'delete');s.wait(urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0]);assert (root/'data/repos'/imported[:2]/(imported+'.git')).exists()
        deleted_listing=owner.page('/repositories?state=deleted')
        assert 'Browser import' in deleted_listing and f'href="/repository?id={imported}"' in deleted_listing and f'href="/browse?id={imported}"' not in deleted_listing
        assert 'Browser import' not in owner.page('/repositories?state=archived')
        head,_=owner.submit(owner.page(f'/confirm?action=restore&repository={imported}'),'restore');s.wait(urllib.parse.parse_qs(urllib.parse.urlsplit(head['location']).query)['id'][0]);assert s.request('GET','/v1/repositories/'+imported)['state']=='archived'
        # Email reenrollment and disable invalidate live browser sessions without
        # moving repository identity, SSH keys, memberships, or API credentials.
        user=next(u for u in s.request('GET','/v1/users')['items'] if u['id']==member);s.request('PATCH','/v1/users/'+member,{'email':'changed@example.com'},version=user['version']);regular.request('GET','/keys',expected=303)
        regular.login('changed@example.com',smtp);user=next(u for u in s.request('GET','/v1/users')['items'] if u['id']==member);s.request('PATCH','/v1/users/'+member,{'enabled':False},version=user['version']);regular.request('GET','/repositories',expected=303)
        # Users directory: default browser sign-ins, other access and disabled categories.
        def user_row(html,name):
            rows=[part.split('</tr>',1)[0] for part in html.split('<tr>')[1:]]
            return next(part for part in rows if f'>{name}</a>' in part)
        owner_id=s.request('GET','/v1/me')['id'];owner_name=s.request('GET','/v1/me')['display_name']
        other_key,_,other_key_path=s.identity('Other SSH key')
        other_public_key=other_key_path.with_suffix('.pub').read_text().strip()
        other_token=s.request('POST','/v1/users',{'display_name':'Other API token'})['id']
        other_token_secret=s.request('POST','/v1/tokens',{'user_id':other_token,'scopes':['read']})['token']
        other_revoked=s.request('POST','/v1/users',{'display_name':'Other revoked token'})['id']
        revoked_token_id=s.request('POST','/v1/tokens',{'user_id':other_revoked,'scopes':['read']})['id']
        s.request('POST',f'/v1/tokens/{revoked_token_id}/revoke',{})
        other_none=s.request('POST','/v1/users',{'display_name':'Other unconfigured'})['id']
        disabled_plain=s.request('POST','/v1/users',{'display_name':'Disabled unconfigured'})['id']
        s.request('PATCH','/v1/users/'+disabled_plain,{'enabled':False},version=1)
        default_html=owner.page('/users')
        assert '<a class="button" href="/users?access=browser" aria-current="page">Browser sign-ins (1)</a>' in default_html
        assert 'Other access (4)' in default_html and 'Disabled (2)' in default_html
        assert '<span class="badge">You</span>' in user_row(default_html,owner_name)
        assert 'Regular member' not in default_html and 'Other SSH key' not in default_html and 'Disabled unconfigured' not in default_html
        other_html=owner.page('/users?access=other')
        assert '<a class="button" href="/users?access=other" aria-current="page">Other access (4)</a>' in other_html and 'Available access' in other_html
        assert '<td>SSH key</td>' in user_row(other_html,'Other SSH key') and '<td>API token</td>' not in user_row(other_html,'Other SSH key')
        assert '<td>API token</td>' in user_row(other_html,'Other API token') and '<td>SSH key</td>' not in user_row(other_html,'Other API token')
        assert '<td>No credentials</td>' in user_row(other_html,'Other unconfigured')
        assert '<td>No credentials</td>' in user_row(other_html,'Other revoked token')
        assert other_token_secret not in other_html and other_public_key not in other_html
        disabled_html=owner.page('/users?access=disabled')
        assert '<a class="button" href="/users?access=disabled" aria-current="page">Disabled (2)</a>' in disabled_html
        assert 'Regular member' in disabled_html and 'changed@example.com' in disabled_html and 'Disabled unconfigured' in disabled_html and 'Not enrolled' in disabled_html
        assert '<span class="badge">You</span>' not in disabled_html and f'href="/users?access=disabled&amp;id={member}#edit-user"' in disabled_html
        unknown_html=owner.page('/users?access=unknown')
        assert 'Browser sign-ins (1)' in unknown_html and '<span class="badge">You</span>' in user_row(unknown_html,owner_name)
        empty_html=owner.page('/users?access=disabled&after=zzzz')
        assert 'No disabled accounts' in empty_html and '<a class="button" href="/users?access=disabled" aria-current="page">Disabled (2)</a>' in empty_html
        edit_html=owner.page(f'/users?access=disabled&id={member}')
        assert 'name="access" value="disabled"' in edit_html
        head,_=owner.submit(edit_html,'update_user',display_name='Regular member edited')
        assert head['location']=='/users?access=disabled'
        assert 'Regular member edited' in owner.page('/users?access=disabled')
        bulk_ids=[s.request('POST','/v1/users',{'display_name':f'Directory extra {n:03}'})['id'] for n in range(102)]
        expected_other={other_key,other_token,other_revoked,other_none,*bulk_ids}
        expected_all={owner_id,member,disabled_plain,*expected_other}
        first_other=s.request('GET','/v1/users?access=other')
        assert len(first_other['items'])==100 and first_other['next_after']
        assert first_other['counts']=={'browser':1,'other':106,'disabled':2}
        second_other=s.request('GET','/v1/users?access=other&after='+first_other['next_after'])
        assert len(second_other['items'])==6 and second_other['next_after'] is None
        other_rows=first_other['items']+second_other['items']
        assert {u['id'] for u in other_rows}==expected_other and len(other_rows)==len(expected_other)
        assert all(u['enabled'] and u['email'] is None and isinstance(u['has_ssh_key'],bool) and isinstance(u['has_api_token'],bool) for u in other_rows)
        browser_api=s.request('GET','/v1/users?access=browser')
        assert [u['id'] for u in browser_api['items']]==[owner_id] and browser_api['items'][0]['email']=='owner@example.com'
        disabled_api=s.request('GET','/v1/users?access=disabled')['items']
        assert {u['id']:u for u in disabled_api}[member]['email']=='changed@example.com'
        assert {u['id']:u for u in disabled_api}[disabled_plain]['email'] is None
        assert {u['id'] for u in disabled_api}=={member,disabled_plain}
        all_users=[];after=''
        while True:
            page_data=s.request('GET','/v1/users'+(f'?after={after}' if after else ''))
            all_users+=page_data['items']
            if not page_data['next_after']:break
            after=page_data['next_after']
        assert {u['id'] for u in all_users}==expected_all and len(all_users)==len(expected_all)
        assert all({'id','display_name','enabled','service_admin','version','email'} <= set(u) for u in all_users)
        assert other_token_secret not in json.dumps(all_users) and other_public_key not in json.dumps(all_users)
        s.api('GET','/v1/users?access=unknown',expected=422)
        s.api('GET','/v1/users?access=',expected=422)
        browser_ui=owner.page('/users')
        assert 'Other access (106)' in browser_ui and '<span class="badge">You</span>' in user_row(browser_ui,owner_name)
        other_ui=owner.page('/users?access=other')
        assert f'href="/users?access=other&amp;after={first_other["next_after"]}"' in other_ui and 'Other access (106)' in other_ui
        other_page2=owner.page('/users?access=other&after='+first_other['next_after'])
        assert second_other['items'][0]['display_name'] in other_page2 and '<a class="button" href="/users?access=other" aria-current="page">Other access (106)</a>' in other_page2
        # Policy database and SMTP secrets never appear in rendered screens.
        for path in ['/repositories','/users','/keys','/operations','/audit','/storage','/settings']:
            html=owner.page(path);assert s.token not in html and str(root/'data/control') not in html
        logout_cookie='; '.join(k+'='+v for k,v in owner.cookies.items())
        owner.request('POST','/logout',{'csrf':owner.csrf()},expected=303);owner.request('GET','/repositories',expected=303)
        owner.request('GET','/repositories',headers={'Cookie':logout_cookie},expected=303)
        print('PASS: OTP/session rotation and revocation, CSRF, scoped roles, destructive safeguards, public/private URL import and retry, native bundle import/export, branch-preserving browsing tabs, compact headings/toolbar, folder-first files joined to the latest bar, safe HTTP(S)/relative Markdown links, history/diffs, source/raw/exact copy, Unicode, binary/large files, README sanitization and revoked content access',flush=True)
        if preview:
            # Keep only this task's disposable local fixture alive for visual review.
            (root/'preview.json').write_text(json.dumps({'url':f'http://127.0.0.1:{port}','email':'owner@example.com','root':str(root)}))
            print(f'PREVIEW URL: http://127.0.0.1:{port}',flush=True)
            stop=threading.Event();signal.signal(signal.SIGTERM,lambda *_:stop.set());signal.signal(signal.SIGINT,lambda *_:stop.set())
            while not stop.wait(1):pass
    finally:
        if web and web.poll() is None:web.terminate();web.wait(timeout=15)
        s.stop();s.log.close();smtp.shutdown();smtp.server_close()
        if fetch:fetch.close()
        if remote_source:remote_source.close()


if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('--preview-dir',type=Path);args=parser.parse_args()
    if args.preview_dir:
        root=args.preview_dir.resolve();root.mkdir(parents=True,exist_ok=False);fixture(root,True)
    else:
        with tempfile.TemporaryDirectory(prefix='cpgit-web-') as directory:fixture(Path(directory))
