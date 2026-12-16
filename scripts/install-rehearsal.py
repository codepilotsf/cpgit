#!/usr/bin/env python3
"""Install the explicitly authorized, loopback-only rehearsal on a fresh Linux VM.

Creates a fully allocated 20 GiB filesystem; does not change operator SSH or DNS.
An installation intent makes partial runs inspectable. Existing unrelated service
state or an unrecognized filesystem image is rejected rather than overwritten.
"""
import argparse
import grp
import hashlib
import json
import os
from pathlib import Path
import pwd
import shutil
import socket
import stat
import time
import subprocess
import uuid


def run(*args, capture=False):
    p=subprocess.run([str(a) for a in args],capture_output=True,text=True)
    if p.returncode:
        raise RuntimeError(f'{args[0]} failed ({p.returncode}): {p.stderr[:1000]}')
    return p.stdout if capture else None


def real_ancestors(path):
    path=Path(path)
    if not path.is_absolute() or '..' in path.parts:
        raise RuntimeError('use an absolute path without traversal: '+str(path))
    for p in (path,*path.parents):
        if p.exists() or p.is_symlink():
            if p.is_symlink():raise RuntimeError('symlinked installation path refused: '+str(p))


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
        try:os.mkdir(name,mode,dir_fd=pfd)
        except FileExistsError:
            if os.lstat(name,dir_fd=pfd).st_uid!=uid:
                raise RuntimeError('Unexpected installation directory owner')
        dfd=os.open(name,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=pfd)
        try:
            if os.fstat(dfd).st_uid!=uid:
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


def write(path, text, mode=0o644, uid=0, gid=0):
    path=Path(path)
    real_ancestors(path)
    dfd=open_real_dir(path.parent,create=True)
    temp_name=f'{path.name}.rehearsal-{os.getpid()}-{uuid.uuid4().hex[:8]}'
    replaced=False
    try:
        fd=os.open(temp_name,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,mode,dir_fd=dfd)
        with os.fdopen(fd,'w') as f:
            os.fchown(f.fileno(),uid,gid);os.fchmod(f.fileno(),mode)
            f.write(text);f.flush();os.fsync(f.fileno())
            expected=os.fstat(f.fileno())
            observed=os.lstat(temp_name,dir_fd=dfd)
            if (observed.st_dev,observed.st_ino)!=(expected.st_dev,expected.st_ino):
                raise RuntimeError('staged installation file changed before publication')
            os.replace(temp_name,path.name,src_dir_fd=dfd,dst_dir_fd=dfd)
            replaced=True
        os.fsync(dfd)
    finally:
        if not replaced:
            try:os.unlink(temp_name,dir_fd=dfd)
            except FileNotFoundError:pass
        os.close(dfd)


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--bundle',type=Path,required=True)
    parser.add_argument('--confirm-disposable-target',action='store_true',required=True)
    args=parser.parse_args()
    assert os.geteuid()==0,'root required on the authorized rehearsal target'
    assert Path('/etc/os-release').is_file()
    bundle=args.bundle.resolve()
    state_path=Path('/etc/gitsvc/rehearsal-install.json')
    image=Path('/var/lib/cpgit-rehearsal.ext4')
    data=Path('/var/lib/gitsvc')
    if state_path.exists():
        state=json.loads(state_path.read_text())
        assert state['purpose']=='cpgit-isolated-rehearsal'
        assert state['phase'] in ('intent','loopback-rehearsal-installed'),'target has left rehearsal mode'
        if Path('/etc/gitsvc/sshd_config').exists():assert 'ListenAddress 127.0.0.1' in Path('/etc/gitsvc/sshd_config').read_text(),'refusing to refresh a public listener'
        assert state['image']==str(image)
    else:
        assert not image.exists() and not data.exists() and not Path('/etc/gitsvc').exists(),'existing state requires inspection'
        for account in ['git','gitctl','gitlookup']:
            try:pwd.getpwnam(account)
            except KeyError:continue
            raise RuntimeError('pre-existing service account requires inspection: '+account)
        for group in ['gitctl','gitdata','gitlookup']:
            try:grp.getgrnam(group)
            except KeyError:continue
            raise RuntimeError('pre-existing service group requires inspection: '+group)
        state={'purpose':'cpgit-isolated-rehearsal','image':str(image),'volume_id':str(uuid.uuid4()),'bytes':20*1024**3,'phase':'intent'}
        write(state_path,json.dumps(state,indent=2)+'\n',0o600)
    # Host filesystem reservation is real: never use a sparse image for the boundary.
    if not image.exists():
        stat=os.statvfs('/var/lib')
        assert stat.f_bavail*stat.f_frsize>state['bytes']+8*1024**3,'insufficient host OS headroom'
        run('fallocate','-l',str(state['bytes']),image)
        os.chmod(image,0o600)
    assert image.is_file() and image.stat().st_size==state['bytes']
    kind=run('blkid','-p','-s','TYPE','-o','value',image,capture=True) if state.get('formatted') else ''
    if not kind:
        run('mkfs.ext4','-q','-F','-m','0','-U',state['volume_id'],'-O','project,quota','-E','quotatype=prjquota,nodiscard,lazy_itable_init=0,lazy_journal_init=0',image)
        state['formatted']=True
        write(state_path,json.dumps(state,indent=2)+'\n',0o600)
    else:assert kind.strip()=='ext4'
    # mke2fs/explicit trim must not undo the host-space reservation.
    if image.stat().st_blocks*512<state['bytes']:run('fallocate','-l',str(state['bytes']),image)
    assert image.stat().st_blocks*512>=state['bytes'],'image must remain fully allocated'
    data.mkdir(exist_ok=True)
    if not os.path.ismount(data):run('mount','-o','loop,nodev,nosuid,noexec,noatime,nodiscard,prjquota,X-fstrim.notrim',image,data)
    assert os.stat(data).st_dev!=os.stat('/').st_dev,'data must be its own filesystem'
    actual=run('findmnt','-no','UUID','--target',data,capture=True).strip()
    assert actual==state['volume_id'],'mounted filesystem identity mismatch'
    fstab=Path('/etc/fstab').read_text()
    line=f'{image} {data} ext4 loop,nodev,nosuid,noexec,noatime,nodiscard,prjquota,X-fstrim.notrim 0 0 # cpgit rehearsal\n'
    if line not in fstab:
        assert not any(str(data) in row and not row.lstrip().startswith('#') for row in fstab.splitlines())
        write('/etc/fstab',fstab.rstrip()+'\n'+line)
    for group in ['gitctl','gitdata','gitlookup']:
        try:grp.getgrnam(group)
        except KeyError:run('groupadd','--system',group)
    for account,group,shell in [('gitctl','gitctl','/usr/sbin/nologin'),('git','gitdata','/usr/local/libexec/gitsvc-login'),('gitlookup','gitlookup','/usr/sbin/nologin')]:
        try:pwd.getpwnam(account)
        except KeyError:run('useradd','--system','--no-create-home','--home-dir','/nonexistent','--gid',group,'--shell',shell,account)
    run('usermod','--append','--groups','gitdata,gitlookup','gitctl')
    # '*' is not a usable password hash. The dedicated listener admits public keys only.
    run('usermod','--password','*','git')
    daemon=pwd.getpwnam('gitctl');worker=pwd.getpwnam('git');lookup=pwd.getpwnam('gitlookup')
    git_gid=grp.getgrnam('gitdata').gr_gid;lookup_gid=grp.getgrnam('gitlookup').gr_gid
    # Stop the dedicated units before touching daemon-owned paths on refresh.
    for unit in ['gitsvc-ssh.service','gitsvc.service']:
        subprocess.run(['systemctl','stop',unit],capture_output=True)
    dfd=open_real_dir(data)
    try:
        os.fchown(dfd,daemon.pw_uid,git_gid);os.fchmod(dfd,0o750)
    finally:os.close(dfd)
    write(data/'.volume-id',state['volume_id']+'\n',0o640,daemon.pw_uid,git_gid)
    executable=Path('/usr/local/bin/gitsvc')
    executable.parent.mkdir(exist_ok=True)
    temporary=executable.with_name('gitsvc.rehearsal-new')
    assert not temporary.exists()
    shutil.copyfile(bundle/'gitsvc',temporary);os.chmod(temporary,0o755);os.chown(temporary,0,0);os.replace(temporary,executable)
    libexec=Path('/usr/local/libexec');libexec.mkdir(exist_ok=True)
    login=libexec/'gitsvc-login'
    if login.exists():assert login.is_symlink() and login.readlink()==executable
    else:login.symlink_to(executable)
    config=(bundle/'config/gitsvc.example.toml').read_text()
    for before,after in [('daemon_uid = 2000',f'daemon_uid = {daemon.pw_uid}'),('git_uid = 2001',f'git_uid = {worker.pw_uid}'),('lookup_uid = 2002',f'lookup_uid = {lookup.pw_uid}'),('git_gid = 2001',f'git_gid = {git_gid}'),('lookup_gid = 2002',f'lookup_gid = {lookup_gid}'),('public_ssh_host = "git.example.com"','public_ssh_host = "git.codepilot.com"'),('storage_boundary_confirmed = false','storage_boundary_confirmed = true'),('max_uploads = 4','max_uploads = 1')]:config=config.replace(before,after)
    config=config.replace('public_ssh_port = 22\n','public_ssh_port = 2222\n')
    config+='\nvolume_id = '+json.dumps(state['volume_id'])+'\n'
    write('/etc/gitsvc/config.toml',config)
    hooks=Path('/usr/local/libexec/gitsvc/hooks')
    hooks.parent.mkdir(exist_ok=True)
    os.chmod(hooks.parent,0o755)
    if not hooks.exists():run(executable,'install-hooks')
    for name in ['pre-receive','post-receive']:assert (hooks/name).is_symlink() and (hooks/name).readlink()==executable
    ensure_real_dir(data,'ssh-host-keys',0o700)
    ensure_host_key(data/'ssh-host-keys')
    sshconfig=(bundle/'packaging/sshd_config').read_text().replace('ListenAddress 0.0.0.0','ListenAddress 127.0.0.1')
    write('/etc/gitsvc/sshd_config',sshconfig)
    run('/usr/sbin/sshd','-t','-f','/etc/gitsvc/sshd_config')
    for name in ['gitsvc.service','gitsvc-ssh.service']:
        unit=(bundle/'packaging/systemd'/name).read_text().replace('[Service]','[Service]\nSlice=gitsvc.slice')
        if name=='gitsvc.service':unit=unit.replace('MemoryMax=512M','MemoryHigh=256M\nMemoryMax=384M')
        else:unit=unit.replace('MemoryMax=1536M','MemoryHigh=320M\nMemoryMax=448M').replace('CPUQuota=200%','CPUQuota=100%')
        write('/etc/systemd/system/'+name,unit)
    write('/etc/systemd/system/gitsvc.slice','[Unit]\nDescription=Bounded Git rehearsal resources\n[Slice]\nMemoryHigh=512M\nMemoryMax=640M\nMemorySwapMax=0\nCPUQuota=100%\nTasksMax=256\n')
    runtime=Path('/run/gitsvc');runtime.mkdir(exist_ok=True)
    os.chown(runtime,daemon.pw_uid,git_gid);os.chmod(runtime,0o711)
    ensure_real_dir(data,'git-home',0o755,0,0)
    home=data/'git-home'
    run('usermod','--home',home,'git')
    token=data/'control/rehearsal-operator-token'
    if not (data/'control/service.sqlite3').exists():
        result=json.loads(run('runuser','-u','gitctl','--',executable,'init',capture=True))
        write(token,result['token']+'\n',0o600,daemon.pw_uid,daemon.pw_gid)
        state['operator_user_id']=result['user_id'];state['operator_token_id']=result['token_id']
    else:assert token.is_file(),'existing policy without known rehearsal credential requires explicit recovery'
    run('systemctl','daemon-reload')
    run('systemd-analyze','verify','/etc/systemd/system/gitsvc.service','/etc/systemd/system/gitsvc-ssh.service')
    run('systemctl','start','gitsvc.service')
    run('systemctl','start','gitsvc-ssh.service')
    for _ in range(50):
        status=subprocess.run(['runuser','-u','gitctl','--',str(executable),'status','--token-file',str(token)],capture_output=True,text=True)
        if status.returncode==0 and json.loads(status.stdout).get('ready'):
            try:
                with socket.create_connection(('127.0.0.1',2222),timeout=.2):break
            except OSError:pass
        time.sleep(.2)
    else:raise RuntimeError('installed units did not become ready')
    state['phase']='loopback-rehearsal-installed'
    state['binary_sha256']=hashlib.sha256(executable.read_bytes()).hexdigest()
    write(state_path,json.dumps(state,indent=2)+'\n',0o600)
    print(json.dumps({'phase':state['phase'],'volume_bytes':state['bytes'],'listen':'127.0.0.1:2222','memory_max_bytes':640*1024**2,'accounts':{u:pwd.getpwnam(u).pw_uid for u in ['gitctl','git','gitlookup']}},indent=2))

if __name__=='__main__':main()
