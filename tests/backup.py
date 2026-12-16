#!/usr/bin/env python3
"""Offline disaster recovery with disposable data, keys and off-server transport.
The off-server SSH endpoint is a separate loopback process, not a physical host.
"""
import getpass
import hashlib
import json
import os
from pathlib import Path
import shutil
import socket
import sqlite3
import subprocess
import tempfile
import time
import uuid
from integration import BIN, Service, run


def recovery(root):
    s = Service(root)
    remote = None
    try:
        repo = s.provision('Recovery Unicode café')
        writer, key, keypath = s.identity('writer')
        revoked, revoked_key, revoked_path = s.identity('revoked')
        s.acl(repo, [(writer, 'admin'), (revoked, 'reader')])
        s.request('POST', f'/v1/keys/{revoked_key}/revoke')
        source = root/'source'
        run(['git', 'init', '-b', 'main', source])
        for number in range(2):
            (source/'日本語.txt').write_text(f'History {number}\n')
            run(['git', '-C', source, 'add', '.'])
            run(['git', '-C', source, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.com', 'commit', '-m', f'Commit {number}'])
        run(['git', '-C', source, 'tag', '-a', 'v1', '-m', 'Recovery tag'], env={**os.environ,'GIT_COMMITTER_NAME':'Fixture','GIT_COMMITTER_EMAIL':'fixture@example.com'})
        repository = root/'data/repos'/repo[:2]/(repo+'.git')
        run(['git', '-C', source, 'push', str(repository), 'main', '--tags'])
        refs = run(['git', '--git-dir', repository, 'show-ref']).stdout
        hostkey = root/'hostkey'
        run(['ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', hostkey])
        inventory = root/'inventory.json'
        inventory.write_text(json.dumps({'paths':[{'path':str(hostkey),'purpose':'ssh-host-key'},{'path':str(s.token_file),'purpose':'operator-token'}]}))
        archive = root/'instance.cpgbackup'
        # Never back up concurrently with the daemon, or without the explicit stop assertion.
        s.cli('backup', 'create', '--inventory', inventory, '--output', archive, ok=False)
        s.cli('backup', 'create', '--workers-stopped', '--inventory', inventory, '--output', archive, ok=False)
        s.stop()
        # Leave committed changes only in a real WAL and hold the connection open.
        # VACUUM INTO must capture these, not just the old main database file.
        db = sqlite3.connect(root/'data/control/service.sqlite3')
        db.execute('PRAGMA journal_mode=WAL')
        db.execute('PRAGMA wal_autocheckpoint=0')
        db.execute('UPDATE users SET display_name=? WHERE id=?', ('WAL-only name', writer))
        db.execute('INSERT INTO web_sessions(id_hash,user_id,user_version,expires_at,created_at) VALUES(?,?,?,?,?)', ('a'*64,writer,1,int(time.time())+3600,int(time.time())))
        db.commit()
        assert (root/'data/control/service.sqlite3-wal').stat().st_size > 0
        db.execute("INSERT INTO pull_requests(repository_id,number,author_id,source,target,title,body,created_at,updated_at,head,target_oid,base) VALUES(?,1,?,'topic','main','Test','',1,1,?,?,?)", (repo,writer,'a'*40,'b'*40,'b'*40))
        db.execute("INSERT INTO pull_events(repository_id,number,actor,action,body,created_at) VALUES(?,1,?,'comment','review',2)",(repo,writer))
        db.execute("INSERT INTO pull_receipts VALUES(?,1,?,'merge','digest','caller','correlation',NULL)",(repo,writer))
        db.commit()
        s.cli('backup','create','--workers-stopped','--inventory',inventory,'--output',archive,ok=False)
        assert not archive.exists()
        db.execute("UPDATE pull_receipts SET response='{}' WHERE key='merge'")
        failed_purge = str(uuid.uuid4())
        db.execute("INSERT INTO operations(id,kind,repository_id,phase,status,created_at,updated_at) VALUES(?,'purge',?,'validation_failed','failed',?,?)", (failed_purge,repo,int(time.time()),int(time.time())))
        db.commit()
        s.cli('backup','create','--workers-stopped','--inventory',inventory,'--output',archive,ok=False)
        assert not archive.exists()
        # End this injected fault as an ordinary failed check; no real purge runs.
        db.execute("UPDATE operations SET kind='maintenance-check' WHERE id=?", (failed_purge,))
        db.commit()
        result = json.loads(s.cli('backup', 'create', '--workers-stopped', '--inventory', inventory, '--output', archive).stdout)
        db.close()
        assert result['status'] == 'completed' and archive.stat().st_mode & 0o077 == 0
        assert result['sha256'] == hashlib.sha256(archive.read_bytes()).hexdigest()
        s.cli('backup', 'create', '--workers-stopped', '--inventory', inventory, '--output', archive, ok=False)
        manifest = json.loads(run([BIN, 'backup', 'verify', archive]).stdout)['manifest']
        assert manifest['version'] == 1 and manifest['schema'] == 8
        assert not any(e['path'].endswith(('-wal','-shm','owner.lock')) for e in manifest['entries'])
        destination = root/'recovered'
        for change in ('payload', 'manifest', 'truncated', 'trailing'):
            corrupt = root/(change+'.cpgbackup')
            content = bytearray(archive.read_bytes())
            if change == 'payload': content[-1] ^= 1
            elif change == 'manifest': content[60] ^= 1
            elif change == 'truncated': content = content[:-20]
            else: content += b'bad'
            corrupt.write_bytes(content); corrupt.chmod(0o600)
            run([BIN, 'backup', 'restore', corrupt, destination, '--workers-stopped'], ok=False)
            assert not destination.exists()
        occupied = root/'occupied'; occupied.mkdir(); (occupied/'keep').write_text('existing')
        run([BIN, 'backup', 'restore', archive, occupied, '--workers-stopped'], ok=False)
        assert (occupied/'keep').read_text() == 'existing'
        # Rehash a malicious manifest: checksums are not a substitute for path validation.
        content = archive.read_bytes(); length = int.from_bytes(content[8:16], 'big')
        malicious = json.loads(content[48:48+length]); malicious['entries'][0]['path'] = 'data/../../escape'
        encoded = json.dumps(malicious).encode(); bad = root/'traversal.cpgbackup'
        bad.write_bytes(content[:8]+len(encoded).to_bytes(8,'big')+hashlib.sha256(encoded).digest()+encoded+content[48+length:]); bad.chmod(0o600)
        run([BIN,'backup','restore',bad,destination,'--workers-stopped'],ok=False)
        assert not destination.exists() and not (root/'escape').exists()
        # A valid checksum cannot authorize a new repository-local remote.
        edited=json.loads(content[48:48+length]); payload=content[48+length:]
        offset=0
        for entry in edited['entries']:
            end=offset+entry['bytes']
            if entry['path'].endswith(repo+'.git/config'):
                config=payload[offset:end]+b'\n[remote "fixture"]\n\tpromisor = true\n'
                payload=payload[:offset]+config+payload[end:]
                entry.update(bytes=len(config),sha256=hashlib.sha256(config).hexdigest())
                break
            offset=end
        else:raise AssertionError('missing repository config')
        encoded=json.dumps(edited).encode(); bad=root/'remote.cpgbackup'
        bad.write_bytes(content[:8]+len(encoded).to_bytes(8,'big')+hashlib.sha256(encoded).digest()+encoded+payload);bad.chmod(0o600)
        run([BIN,'backup','verify',bad])
        run([BIN,'backup','restore',bad,destination,'--workers-stopped'],ok=False)
        assert not destination.exists()
        print('PASS: lock/stop assertion, SQLite WAL snapshot, checksums, traversal, corruption and occupied-destination refusal', flush=True)

        # Documented encryption + off-server-copy workflow, exercised with an
        # isolated administrative OpenSSH endpoint. No production host is contacted.
        remote_root = root/'offserver'; remote_root.mkdir()
        secret = root/'recovery-passphrase'; secret.write_text(os.urandom(32).hex()); secret.chmod(0o600)
        gnupg = root/'gnupg'; gnupg.mkdir(mode=0o700)
        encrypted = root/'instance.cpgbackup.gpg'
        gpg = ['gpg','--homedir',str(gnupg),'--batch','--yes','--pinentry-mode','loopback','--passphrase-file',str(secret)]
        run([*gpg,'--symmetric','--cipher-algo','AES256','--output',encrypted,archive]); encrypted.chmod(0o600)
        authorized = root/'authorized_keys'; authorized.write_text(keypath.with_suffix('.pub').read_text()); authorized.chmod(0o600)
        with socket.socket() as listener: listener.bind(('127.0.0.1',0)); port = listener.getsockname()[1]
        sshcfg = root/'offserver-sshd.conf'
        sshcfg.write_text(f'''Port {port}
ListenAddress 127.0.0.1
HostKey {hostkey}
PidFile {root}/offserver.pid
AuthorizedKeysFile {authorized}
AllowUsers {getpass.getuser()}
AuthenticationMethods publickey
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PermitRootLogin no
AllowTcpForwarding no
AllowAgentForwarding no
PermitTTY no
Subsystem sftp internal-sftp
''')
        log = open(root/'offserver.log','w+')
        remote = subprocess.Popen(['/usr/sbin/sshd','-D','-e','-f',str(sshcfg)],stdout=log,stderr=log)
        for _ in range(100):
            try:
                with socket.create_connection(('127.0.0.1',port),timeout=.1): break
            except OSError: time.sleep(.03)
        known = root/'known_hosts'; known.write_text(f'[127.0.0.1]:{port} '+hostkey.with_suffix('.pub').read_text())
        scp = ['scp','-P',str(port),'-i',str(keypath),'-o','IdentitiesOnly=yes','-o','BatchMode=yes','-o','StrictHostKeyChecking=yes','-o',f'UserKnownHostsFile={known}']
        target = f'{getpass.getuser()}@127.0.0.1:'
        run([*scp,encrypted,target+str(remote_root/'copy.gpg')])
        # Recovery uses only the encrypted remote copy, not the original data tree.
        shutil.rmtree(root/'data')
        returned = root/'returned.gpg'; run([*scp,target+str(remote_root/'copy.gpg'),returned])
        assert hashlib.sha256(returned.read_bytes()).digest() == hashlib.sha256(encrypted.read_bytes()).digest()
        recovered_archive = root/'returned.cpgbackup'
        run([*gpg,'--output',recovered_archive,'--decrypt',returned]); recovered_archive.chmod(0o600)
        run([BIN,'backup','restore',recovered_archive,destination,'--workers-stopped'])
        recovered = destination/'data'
        assert not list((recovered/'control').glob('service.sqlite3-*'))
        assert run(['git','--git-dir',recovered/'repos'/repo[:2]/(repo+'.git'),'show-ref']).stdout == refs
        assert run(['git','--git-dir',recovered/'repos'/repo[:2]/(repo+'.git'),'rev-list','--count','main']).stdout.strip() == '2'
        assert (destination/'system'/hostkey.relative_to('/')).read_bytes() == hostkey.read_bytes()
        assert (destination/'system'/s.cfg.relative_to('/')).read_bytes() == s.cfg.read_bytes()
        recovered_cfg = destination/'config.toml'
        recovered_cfg.write_text(s.cfg.read_text().replace(str(root/'data'),str(recovered)))
        with sqlite3.connect(recovered/'control/service.sqlite3') as check:
            assert check.execute('SELECT count(*) FROM web_sessions WHERE revoked_at IS NULL').fetchone()[0] == 0
            assert check.execute("SELECT body,response FROM pull_events JOIN pull_receipts USING(repository_id,number)").fetchall() == [('review','{}')]
        s.cfg = recovered_cfg
        s.start()
        users = s.request('GET','/v1/users')['items']
        assert next(u for u in users if u['id'] == writer)['display_name'] == 'WAL-only name'
        assert next(m for m in s.request('GET',f'/v1/repositories/{repo}/memberships')['items'] if m['user_id'] == writer)['role'] == 'admin'
        public = keypath.with_suffix('.pub').read_text().split()
        assert key in s.cli('authorized-key', *public[:2]).stdout
        public = revoked_path.with_suffix('.pub').read_text().split()
        assert s.cli('authorized-key', *public[:2]).stdout.strip() == ''
        s.api('POST',f'/v1/users/{writer}/keys',{'label':'reuse','public_key':revoked_path.with_suffix('.pub').read_text().strip()},expected=409)
        # Exercise the actual restricted Git entry point under restored current policy.
        command=f"git-upload-pack 'repos/{repo}.git'"
        for identity,allowed in [(key,True),(revoked_key,False)]:
            result=subprocess.run([str(BIN),'--config',str(s.cfg),'restricted-login','-c','gitsvc-session '+identity],input=b'0000',capture_output=True,env={**os.environ,'SSH_ORIGINAL_COMMAND':command},timeout=15)
            assert (result.returncode == 0) == allowed,(identity,result.returncode,result.stderr)
            if allowed:assert b'refs/heads/main' in result.stdout
        assert s.request('GET','/v1/health/ready')['ready']
        print('PASS: encrypted OpenSSH off-server transport rehearsal; fresh restore preserves refs/history, configuration, host identity, users, ACLs and revoked-key tombstones',flush=True)
    finally:
        s.stop(); s.log.close()
        if remote and remote.poll() is None: remote.terminate(); remote.wait(timeout=10)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='cpgit-backup-') as directory:
        recovery(Path(directory))
