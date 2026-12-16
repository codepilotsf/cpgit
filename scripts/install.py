#!/usr/bin/env python3
"""Fresh Linux/systemd installation only. Refuses existing installations and accounts."""
import argparse
import grp
import json
import os
from pathlib import Path
import pwd
import re
import shutil
import socket
import stat
import subprocess
import sys
import time
import tomllib
import uuid

HERE=Path(__file__).resolve().parent
ROOT=HERE if (HERE/'bin/gitsvc').exists() else HERE.parent
ACCOUNTS=('gitctl','git','gitlookup','gitweb','gitfetch')
GROUPS=('gitctl','gitdata','gitlookup','gitweb','gitfetch')
TARGETS=('/etc/gitsvc','/usr/local/bin/gitsvc','/usr/local/libexec/gitsvc-login','/usr/local/libexec/gitsvc','/etc/systemd/system/gitsvc.service','/etc/systemd/system/gitsvc-ssh.service','/etc/systemd/system/gitsvc-web.service','/etc/systemd/system/gitsvc.service.d','/var/lib/gitsvc-web','/run/gitsvc','/run/gitsvc-fetch','/var/lib/gitsvc-fetch','/usr/local/libexec/gitsvc-askpass','/etc/systemd/system/gitsvc-fetch.socket','/etc/systemd/system/gitsvc-fetch@.service','/etc/systemd/system/gitsvc.slice')


def require(condition,message):
    if not condition:raise RuntimeError(message)


def run(*args):
    result=subprocess.run([str(a) for a in args],capture_output=True,text=True,timeout=60)
    require(result.returncode==0,'Command failed: '+str(args[0])+'; inspect the host before retrying. Existing files are retained.')
    return result.stdout


def real_ancestors(path):
    require(path.is_absolute() and '..' not in path.parts,'Use an absolute path without traversal.')
    for p in (path,*path.parents):
        if p.exists() or p.is_symlink():require(not p.is_symlink(),'Symlinked installation paths are not supported: '+str(p))


def preflight(args):
    require(sys.platform.startswith('linux') and Path('/run/systemd/system').is_dir(),'This installer requires Linux with systemd.')
    for command in ('git','sshd','ssh-keygen','useradd','usermod','groupadd','runuser','systemctl','systemd-analyze','findmnt'):
        require(shutil.which(command) is not None,'Missing prerequisite: '+command)
    binary=args.binary or (ROOT/'bin/gitsvc' if (ROOT/'bin/gitsvc').exists() else ROOT/'target/release/gitsvc')
    require(binary.is_file() and not binary.is_symlink(),'Build or unpack the release binary first.')
    real_ancestors(args.data_root);real_ancestors(args.mail_config)
    require(re.fullmatch(r'/[A-Za-z0-9_./-]+',str(args.data_root)) is not None,'Use a data-root without spaces, control characters or systemd specifiers.')
    require(args.data_root.is_dir() and args.data_root!=Path('/') and os.path.ismount(args.data_root),'data-root must be an existing dedicated filesystem mountpoint; a directory or bind mount is insufficient.')
    require(args.data_root.stat().st_dev!=Path('/').stat().st_dev,'Git data must be on a separate filesystem, not the root filesystem or a bind mount of it.')
    mount=json.loads(run('findmnt','--json','--target',args.data_root,'--output','TARGET,SOURCE,FSTYPE'))['filesystems'][0]
    require(Path(mount['target'])==args.data_root and mount['fstype'] in ('ext4','xfs'),'The fresh installer supports a dedicated local ext4 or XFS filesystem only; configure project quotas through the operator runbook instead.')
    source=Path(mount['source'])
    require(source.exists() and stat.S_ISBLK(source.stat().st_mode),'The data filesystem must have a real bounded block-device source.')
    require(not any(p.name!='lost+found' for p in args.data_root.iterdir()),'The data volume is not empty. This installer will not adopt, overwrite or migrate existing data.')
    capacity=os.statvfs(args.data_root);total=capacity.f_blocks*capacity.f_frsize;free=capacity.f_bavail*capacity.f_frsize
    require(total>=1<<30 and free>max(256<<20,total//100*15),'The volume needs at least 1 GiB and usable admission headroom.')
    for path in TARGETS:
        p=Path(path);require(not p.exists() and not p.is_symlink(),'Existing installation or unrelated file found: '+path+'; use the upgrade runbook.')
        real_ancestors(p)
    for name in ACCOUNTS:
        try:pwd.getpwnam(name)
        except KeyError:pass
        else:raise RuntimeError('Existing OS identity '+name+'; refusing to repurpose it.')
    for name in GROUPS:
        try:grp.getgrnam(name)
        except KeyError:pass
        else:raise RuntimeError('Existing OS group '+name+'; refusing to repurpose it.')
    m=args.mail_config.lstat();require(stat.S_ISREG(m.st_mode) and m.st_nlink==1 and m.st_mode&0o077==0 and m.st_uid in (0,os.geteuid()),'SMTP source must be a private regular mode-0600 file owned by the installer operator.')
    mail=tomllib.loads(args.mail_config.read_text());require(mail.get('tls') in ('implicit','starttls'),'Production SMTP requires verified implicit TLS or required STARTTLS.')
    require(mail.get('server') and mail.get('from') and mail.get('port') and not set(mail)-{'server','port','from','username','password','tls'},'Invalid SMTP configuration fields.')
    require(bool(mail.get('username'))==bool(mail.get('password')),'Supply both SMTP username and password, or neither.')
    for email in (args.admin_email,mail['from']):require(re.fullmatch(r'[^\s<>@]+@[^\s<>@]+\.[^\s<>@]+',email) is not None,'Use plain email addresses.')
    require(len(args.domain)<=253 and '.' in args.domain and all(re.fullmatch(r'[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?',label) for label in args.domain.split('.')),'Use a canonical DNS hostname.')
    require(1<=args.ssh_port<=65535 and args.ssh_port not in (80,443,args.http_port),'Git SSH port conflicts with the web configuration.')
    require(1024<=args.http_port<=65535,'Proxy-mode HTTP port must be between 1024 and 65535.')
    ports=[args.ssh_port]+([80,443] if args.mode=='automatic' else [args.http_port])
    listeners=[]
    try:
        for port in ports:
            listener=socket.socket();listener.bind(('127.0.0.1' if args.mode=='proxy' and port==args.http_port else '0.0.0.0',port));listeners.append(listener)
    finally:
        for listener in listeners:listener.close()
    return binary,free,total


def open_real_dir(path,create=False,mode=0o755):
    path=Path(path)
    real_ancestors(path)
    fd=os.open('/',os.O_RDONLY|os.O_DIRECTORY)
    try:
        for part in path.parts[1:]:
            try:
                nxt=os.open(part,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=fd)
            except FileNotFoundError:
                if not create:raise
                os.mkdir(part,mode,dir_fd=fd)
                nxt=os.open(part,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=fd)
            os.close(fd);fd=nxt
        return fd
    except Exception:
        os.close(fd);raise


def ensure_real_dir(parent_path,name,mode,uid=0,gid=0):
    pfd=open_real_dir(parent_path)
    try:
        os.mkdir(name,mode,dir_fd=pfd)
        dfd=os.open(name,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=pfd)
        try:
            if os.fstat(dfd).st_uid!=os.geteuid():
                raise RuntimeError('Unexpected installation directory owner')
            os.fchown(dfd,uid,gid);os.fchmod(dfd,mode)
        finally:os.close(dfd)
    finally:os.close(pfd)


def ensure_host_key(directory):
    # ssh-keygen writes both the private key and its .pub companion. Keep
    # both relative to a pinned, root-only directory throughout generation.
    dfd=open_real_dir(directory)
    try:
        meta=os.fstat(dfd)
        if meta.st_uid!=0 or meta.st_mode&0o077:
            raise RuntimeError('Unsafe host key directory')
        key='ssh_host_ed25519_key'
        try:
            existing=os.lstat(key,dir_fd=dfd)
        except FileNotFoundError:
            try:os.lstat(key+'.pub',dir_fd=dfd)
            except FileNotFoundError:pass
            else:raise RuntimeError('Unexpected public host key')
            subprocess.run(['ssh-keygen','-q','-t','ed25519','-N','','-f',key],
                           cwd=f'/proc/self/fd/{dfd}',pass_fds=(dfd,),check=True,timeout=60)
        else:
            if not stat.S_ISREG(existing.st_mode) or existing.st_nlink!=1 or existing.st_uid!=0 or existing.st_mode&0o077:
                raise RuntimeError('Unsafe existing host key')
    finally:os.close(dfd)


def write(path,text,mode=0o644,uid=0,gid=0):
    path=Path(path)
    real_ancestors(path)
    dfd=open_real_dir(path.parent,create=True)
    try:
        fd=os.open(path.name,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,mode,dir_fd=dfd)
        with os.fdopen(fd,'w') as f:
            os.fchown(f.fileno(),uid,gid);os.fchmod(f.fileno(),mode)
            f.write(text);f.flush();os.fsync(f.fileno())
    finally:os.close(dfd)


def install(args,binary,total):
    require(os.geteuid()==0,'--apply must run as root. --plan is read-only.')
    os.umask(0o077)
    for name in GROUPS:run('groupadd','--system',name)
    for name,group,shell in [('gitctl','gitctl','/usr/sbin/nologin'),('git','gitdata','/usr/local/libexec/gitsvc-login'),('gitlookup','gitlookup','/usr/sbin/nologin'),('gitweb','gitweb','/usr/sbin/nologin'),('gitfetch','gitfetch','/usr/sbin/nologin')]:
        run('useradd','--system','--no-create-home','--home-dir','/nonexistent','--gid',group,'--shell',shell,name)
    run('usermod','--append','--groups','gitdata,gitlookup,gitweb','gitctl')
    # No usable password hash; public-key authentication remains the only method.
    run('usermod','--password','*','git')
    daemon,worker,lookup,web,fetch=[pwd.getpwnam(n) for n in ACCOUNTS]
    require(len({p.pw_uid for p in (daemon,worker,lookup,web,fetch)})==5,'Service UIDs are not distinct.')
    git_gid=grp.getgrnam('gitdata').gr_gid;lookup_gid=grp.getgrnam('gitlookup').gr_gid;web_gid=grp.getgrnam('gitweb').gr_gid
    executable=Path('/usr/local/bin/gitsvc')
    bin_fd=open_real_dir(executable.parent,create=True)
    try:
        fd=os.open(executable.name,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o755,dir_fd=bin_fd)
        with os.fdopen(fd,'wb') as out,binary.open('rb') as source:
            os.fchown(out.fileno(),0,0);os.fchmod(out.fileno(),0o755)
            shutil.copyfileobj(source,out);out.flush();os.fsync(out.fileno())
    finally:os.close(bin_fd)
    Path('/usr/local/libexec').mkdir(exist_ok=True);Path('/usr/local/libexec/gitsvc-login').symlink_to(executable);Path('/usr/local/libexec/gitsvc-askpass').symlink_to(executable)
    os.chown(args.data_root,daemon.pw_uid,git_gid);os.chmod(args.data_root,0o750)
    volume_id=str(uuid.uuid4());write(args.data_root/'.volume-id',volume_id+'\n',0o640,daemon.pw_uid,git_gid)
    config=(ROOT/'config/gitsvc.example.toml').read_text()
    changes={'data_root = "/var/lib/gitsvc"':'data_root = '+json.dumps(str(args.data_root)),'daemon_uid = 2000':f'daemon_uid = {daemon.pw_uid}','git_uid = 2001':f'git_uid = {worker.pw_uid}','lookup_uid = 2002':f'lookup_uid = {lookup.pw_uid}','git_gid = 2001':f'git_gid = {git_gid}','lookup_gid = 2002':f'lookup_gid = {lookup_gid}','public_ssh_host = "git.example.com"':'public_ssh_host = '+json.dumps(args.domain),'public_ssh_port = 22':f'public_ssh_port = {args.ssh_port}','storage_boundary_confirmed = false':'storage_boundary_confirmed = true','minimum_free_bytes = 5368709120':f'minimum_free_bytes = {min(5<<30,total//100*15)}'}
    for old,new in changes.items():require(old in config,'Configuration template changed: '+old);config=config.replace(old,new)
    config+=f'\nvolume_id = "{volume_id}"\nweb_uid = {web.pw_uid}\nweb_gid = {web_gid}\nweb_mail_file = "/etc/gitsvc/mail.toml"\nfetch_socket = "/run/gitsvc-fetch/fetch.sock"\n'
    Path('/etc/gitsvc').mkdir(mode=0o755);os.chmod('/etc/gitsvc',0o755)
    write('/etc/gitsvc/config.toml',config)
    write('/etc/gitsvc/mail.toml',args.mail_config.read_text(),0o600,daemon.pw_uid,daemon.pw_gid)
    origin='https://'+args.domain
    web_config=f'listen = "{("0.0.0.0:443" if args.mode=="automatic" else "127.0.0.1:"+str(args.http_port))}"\npublic_origin = "{origin}"\nsocket = "/run/gitsvc/web.sock"\ndaemon_uid = {daemon.pw_uid}\nautomatic_https = {str(args.mode=="automatic").lower()}\n'
    if args.mode=='automatic':web_config+=f'acme_email = "{args.admin_email}"\nacme_cache = "/var/lib/gitsvc-web/acme"\nacme_production = {str(args.acme_production).lower()}\n'
    write('/etc/gitsvc/web.toml',web_config)
    runtime=Path('/run/gitsvc');runtime.mkdir(mode=0o711);os.chown(runtime,daemon.pw_uid,git_gid);os.chmod(runtime,0o711)
    ensure_real_dir(args.data_root,'git-home',0o755,0,0);home=args.data_root/'git-home';run('usermod','--home',home,'git')
    run(executable,'install-hooks')
    ensure_real_dir(args.data_root,'ssh-host-keys',0o700)
    ensure_host_key(args.data_root/'ssh-host-keys')
    ssh_config=(ROOT/'packaging/sshd_config').read_text().replace('Port 2222',f'Port {args.ssh_port}').replace('/var/lib/gitsvc',str(args.data_root))
    write('/etc/gitsvc/sshd_config',ssh_config)
    Path('/run/sshd').mkdir(mode=0o755,exist_ok=True)
    run('/usr/sbin/sshd','-t','-f','/etc/gitsvc/sshd_config')
    for name in ('gitsvc.service','gitsvc-ssh.service','gitsvc-web.service','gitsvc-fetch.socket','gitsvc-fetch@.service','gitsvc.slice'):
        text=(ROOT/'packaging/systemd'/name).read_text()
        # Only Git data paths change; the web certificate state directory remains separate.
        text=text.replace('/var/lib/gitsvc/source-fetch',str(args.data_root)+'/source-fetch').replace('/var/lib/gitsvc\n',str(args.data_root)+'\n').replace('/var/lib/gitsvc ',str(args.data_root)+' ').replace('/var/lib/gitsvc/repos',str(args.data_root)+'/repos').replace('/var/lib/gitsvc/locks',str(args.data_root)+'/locks')
        write('/etc/systemd/system/'+name,text)
    write('/etc/systemd/system/gitsvc.service.d/30-web-mail.conf',(ROOT/'packaging/systemd/gitsvc-web-mail.conf').read_text())
    bootstrap=json.loads(run('runuser','-u','gitctl','--',executable,'init','--admin-email',args.admin_email))
    ensure_real_dir(args.data_root,'source-fetch',0o700,fetch.pw_uid,fetch.pw_gid)
    Path('/var/lib/gitsvc-fetch').mkdir(mode=0o755)
    fetch_config=(ROOT/'config/fetch.example.toml').read_text().replace('daemon_uid = 2000',f'daemon_uid = {daemon.pw_uid}').replace('worker_uid = 2004',f'worker_uid = {fetch.pw_uid}').replace('minimum_free_bytes = 5368709120',f'minimum_free_bytes = {min(5<<30,total//100*15)}')
    write('/etc/gitsvc/fetch.toml',fetch_config,0o640,0,fetch.pw_gid)
    # Keep the recovery credential daemon-private. Never print it or put it in argv.
    write(args.data_root/'control/operator-token',bootstrap['token']+'\n',0o600,daemon.pw_uid,daemon.pw_gid)
    run('systemd-analyze','verify','/etc/systemd/system/gitsvc.service','/etc/systemd/system/gitsvc-ssh.service','/etc/systemd/system/gitsvc-web.service','/etc/systemd/system/gitsvc-fetch.socket','/etc/systemd/system/gitsvc-fetch@.service','/etc/systemd/system/gitsvc.slice')
    run('systemctl','daemon-reload');run('systemctl','enable','--now','gitsvc.service','gitsvc-ssh.service','gitsvc-web.service','gitsvc-fetch.socket')
    for _ in range(50):
        result=subprocess.run(['runuser','-u','gitctl','--',str(executable),'status','--token-file',str(args.data_root/'control/operator-token')],capture_output=True,text=True,timeout=15)
        if result.returncode==0:break
        time.sleep(.2)
    else:raise RuntimeError('Units were installed, but daemon readiness failed. Inspect systemd status; retained state was not removed.')
    print('Installed cpgit. Web origin: '+origin)
    print('Git SSH port: '+str(args.ssh_port)+'. Administrative SSH configuration was not changed.')
    print('Sign in with the enrolled administrator email. Verify actual email delivery and external Git access before using the installation.')
    if args.mode=='proxy':print('Configure your existing HTTPS reverse proxy to 127.0.0.1:'+str(args.http_port)+' and preserve Host.')
    elif not args.acme_production:print('ACME staging is selected. Its certificate is not browser-trusted; enable production deliberately after checking DNS and reachability.')


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--data-root',type=Path,required=True);parser.add_argument('--domain',required=True);parser.add_argument('--admin-email',required=True);parser.add_argument('--mail-config',type=Path,required=True);parser.add_argument('--mode',choices=('automatic','proxy'),default='automatic');parser.add_argument('--http-port',type=int,default=8080);parser.add_argument('--ssh-port',type=int,default=2222);parser.add_argument('--binary',type=Path);parser.add_argument('--acme-production',action='store_true',help='Request trusted certificates from the production CA, accepting its terms for this installation.')
    group=parser.add_mutually_exclusive_group();group.add_argument('--plan',action='store_true',help='Read-only preflight (the default).');group.add_argument('--apply',action='store_true',help='Install on this fresh host and start the services.')
    args=parser.parse_args()
    try:
        binary,free,total=preflight(args)
        print(f'Preflight passed: dedicated {total} byte volume, {free} bytes free; five new OS identities; '+args.mode+' web mode.')
        if args.apply:install(args,binary,total)
        else:print('Read-only plan complete. --apply installs files, OS identities and units on this host. No changes made.')
    except (RuntimeError,OSError,ValueError,subprocess.TimeoutExpired) as error:
        print('cpgit installer: '+str(error),file=sys.stderr);return 1
    return 0

if __name__=='__main__':raise SystemExit(main())
