#!/usr/bin/env python3
"""Validate the packaged listener using disposable host keys; never starts it."""
from pathlib import Path
import subprocess
import tempfile
from integration import ROOT, BIN

with tempfile.TemporaryDirectory(prefix='cpgit-sshd-check-') as tmp:
    tmp=Path(tmp)
    key=tmp/'hostkey'
    subprocess.run(['ssh-keygen','-q','-t','ed25519','-N','','-f',str(key)],check=True)
    config=((ROOT/'packaging/sshd_config').read_text()
            .replace('/var/lib/gitsvc/ssh-host-keys/ssh_host_ed25519_key',str(key))
            .replace('/usr/local/bin/gitsvc',str(BIN)))
    file=tmp/'sshd_config'
    file.write_text(config)
    subprocess.run(['/usr/sbin/sshd','-t','-f',str(file)],check=True)
    result=subprocess.run(['/usr/sbin/sshd','-T','-f',str(file),'-C','user=git,host=localhost,addr=127.0.0.1'],capture_output=True,text=True,check=True)
    fields=dict(line.split(' ',1) for line in result.stdout.splitlines())
    for name in ['passwordauthentication','kbdinteractiveauthentication','permittty','allowagentforwarding','allowtcpforwarding','allowstreamlocalforwarding','x11forwarding','permittunnel','permituserrc','permituserenvironment']:
        assert fields[name]=='no',(name,fields[name])
    assert fields['authorizedkeysfile']=='none'
    assert fields['forcecommand']=='none'
    assert fields['authorizedkeyscommanduser']=='gitlookup'
    assert fields['requiredrsasize']=='3072'
    print('PASS: packaged OpenSSH configuration syntax and effective security settings')
