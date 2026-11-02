#!/usr/bin/env python3
"""Run inside a private user+mount namespace; mounts affect this test only."""
import errno
import os
from pathlib import Path
import subprocess
import tempfile
import uuid
from integration import Service


def bounded_test(root, inodes):
    subprocess.run(['mount','-t','tmpfs','-o',f'size=32m,nr_inodes={inodes}','tmpfs',str(root)],check=True)
    s=Service(root)
    try:
        repo=s.provision('Retain through exhaustion')
        filler=root/'filler'
        if inodes>1000:
            with filler.open('wb',buffering=0) as f:
                try:
                    while True:f.write(b'x'*(1024*1024))
                except OSError as error:assert error.errno==errno.ENOSPC,error
            assert os.statvfs(root).f_bavail==0
            s.api('POST','/v1/repositories',{'name':'cannot reserve'},key=str(uuid.uuid4()),expected=503)
            s.api('POST','/v1/users',{'display_name':'cannot audit'},expected=503)
            s.api('GET','/v1/health/ready',expected=503)
            filler.unlink()
        else:
            filler.mkdir()
            try:
                for i in range(10000):(filler/str(i)).touch()
            except OSError as error:assert error.errno==errno.ENOSPC,error
            # Check the actual file-creation failure and an error response when the
            # service cannot allocate required provisioning/audit files.
            s.api('POST','/v1/repositories',{'name':'inode full'},key=str(uuid.uuid4()),expected=503)
            for file in filler.iterdir():file.unlink()
            filler.rmdir()
        s.stop();s.start()
        assert s.request('GET','/v1/repositories/'+repo)['state']=='active'
        assert s.request('GET','/v1/health/ready')['ready']
        assert s.provision('Capacity restored')
        print('PASS: real '+('ENOSPC bytes' if inodes>1000 else 'ENOSPC inodes')+', durable repository retained, recovery after space returns',flush=True)
    finally:
        s.stop()
        s.log.close()
        subprocess.run(['umount',str(root)],check=True)


if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='cpgit-space-') as tmp:
        bounded_test(Path(tmp),4096)
    with tempfile.TemporaryDirectory(prefix='cpgit-inodes-') as tmp:
        bounded_test(Path(tmp),96)
