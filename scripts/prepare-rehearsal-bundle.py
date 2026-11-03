#!/usr/bin/env python3
"""Preflight a local source mirror, then build a portable, self-contained artifact.

Only heads/tags are selected. Source refs/config are never changed. Object sizes
are inspected before creating a bundle or sending data to the target service.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time
import uuid


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('repository',type=Path)
    parser.add_argument('destination',type=Path)
    parser.add_argument('--name',required=True)
    parser.add_argument('--max-blob-bytes',type=int,default=100*1024**2)
    parser.add_argument('--max-objects',type=int,default=200000)
    args=parser.parse_args()
    assert not args.destination.exists(),'destination must be new'
    assert args.max_blob_bytes>0 and args.max_objects>0
    repo=args.repository.resolve()
    env={'PATH':'/usr/bin:/bin','LC_ALL':'C','GIT_CONFIG_NOSYSTEM':'1','GIT_CONFIG_GLOBAL':'/dev/null','GIT_TERMINAL_PROMPT':'0'}
    prefix=['git','--git-dir='+str(repo),'-c','core.hooksPath=/dev/null','-c','core.fsmonitor=false','-c','gc.auto=0','-c','pack.threads=1','-c','pack.windowMemory=33554432','-c','pack.deltaCacheSize=16777216']
    def git(*command,input=None):
        p=subprocess.run(prefix+list(command),env=env,input=input,capture_output=True,timeout=900)
        if p.returncode:raise RuntimeError('native Git source preflight failed')
        return p.stdout
    object_format=git('rev-parse','--show-object-format').decode().strip()
    default_branch=git('symbolic-ref','HEAD').decode().strip().removeprefix('refs/heads/')
    refs={};excluded=[]
    for line in git('for-each-ref','--format=%(refname) %(objectname)').decode().splitlines():
        name,oid=line.split(' ')
        if name.startswith(('refs/heads/','refs/tags/')):refs[name]=oid
        else:excluded.append(name)
    assert len(refs)<=10000,'ref count exceeds service default'
    objects=git('rev-list','--objects','--branches','--tags','--no-object-names')
    count=len(objects.splitlines());assert count<=args.max_objects,'object count exceeds configured limit'
    sizes=git('cat-file','--batch-check=%(objecttype) %(objectsize)',input=objects)
    rows=[(kind,int(size)) for kind,size in (line.split() for line in sizes.decode().splitlines())]
    largest=max((size for kind,size in rows if kind=='blob'),default=0)
    assert largest<=args.max_blob_bytes,f'source blob {largest} bytes exceeds the {args.max_blob_bytes}-byte limit; no artifact created'
    args.destination.mkdir(mode=0o700,parents=False)
    bundle=args.destination/'bundle'
    if refs:git('bundle','create','--version=3',str(bundle.resolve()),'--branches','--tags')
    else:bundle.write_bytes(b'')
    os.chmod(bundle,0o600)
    digest=hashlib.sha256()
    with bundle.open('rb') as f:
        for chunk in iter(lambda:f.read(1024*1024),b''):digest.update(chunk)
    manifest={'version':1,'repository_id':str(uuid.uuid4()),'name':args.name,'object_format':object_format,'default_branch':default_branch,'refs':refs,'state':'active','created_at':int(time.time()),'bundle_sha256':digest.hexdigest(),'bundle_bytes':bundle.stat().st_size}
    inventory={'object_count':count,'largest_blob_bytes':largest,'reachable_uncompressed_bytes':sum(size for _,size in rows),'supported_refs':len(refs),'excluded_refs':excluded,'default_branch':default_branch}
    for name,value in [('manifest.json',manifest),('inventory.json',inventory)]:
        fd=os.open(args.destination/name,os.O_CREAT|os.O_EXCL|os.O_WRONLY,0o600)
        with os.fdopen(fd,'w') as file:json.dump(value,file,indent=2);file.write('\n')
    print(json.dumps({**inventory,'bundle_bytes':manifest['bundle_bytes'],'bundle_sha256':manifest['bundle_sha256']},indent=2))

if __name__=='__main__':main()
