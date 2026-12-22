import bz2, gzip, lzma, hashlib, random, subprocess, time, shutil, json, os, platform, sys
from pathlib import Path
R=random.Random(831245)
def build():
    source=(b'''#include <stdio.h>\n/* portable sample */\nint main(void) {\n  for (int i=0; i<100; ++i) printf("record=%d value=%d\\n", i, i*i);\n  return 0;\n}\n'''*1800)
    logs=(b'''2026-12-02T10:13:22Z INFO request_id=abc123 user=service status=200 elapsed_ms=17\n2026-12-02T10:13:23Z WARN retry request_id=def456 reason=timeout attempt=2\n'''*5000)
    noise=R.randbytes(1024*1024)
    already=gzip.compress(R.randbytes(1024*1024), compresslevel=6, mtime=0)
    return {'source':source,'logs':logs,'noise':noise,'already-gzip':already}

def pipe(args, data):
    return subprocess.run(args,input=data,stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True).stdout
methods={
 'gzip-6':(lambda b:gzip.compress(b,compresslevel=6,mtime=0),lambda b:gzip.decompress(b)),
 'bzip2-9':(lambda b:bz2.compress(b,compresslevel=9),lambda b:bz2.decompress(b)),
 'xz-6':(lambda b:lzma.compress(b,format=lzma.FORMAT_XZ,preset=6),lambda b:lzma.decompress(b)),
 'zstd-3':(lambda b:pipe(['zstd','-q','-3','-c'],b),lambda b:pipe(['zstd','-q','-d','-c'],b)),
 'lz4-default':(lambda b:pipe(['lz4','-q','-c'],b),lambda b:pipe(['lz4','-q','-d','-c'],b)),
 'brotli-default':(lambda b:pipe(['brotli','-c'],b),lambda b:pipe(['brotli','-d','-c'],b)),
}
# warm each implementation and separately validate availability
available={}
for name,(enc,dec) in methods.items():
 try:
  x=enc(b'warmup'*100); assert dec(x)==b'warmup'*100; available[name]=(enc,dec)
 except Exception as e: print('UNAVAILABLE',name,repr(e),file=sys.stderr)

data=build(); rounds=4; rows=[]
for dataset,raw in data.items():
 for rnd in range(rounds):
  order=list(available); R.shuffle(order)
  for name in order:
   enc,dec=available[name]
   t=time.perf_counter_ns(); packed=enc(raw); enc_ns=time.perf_counter_ns()-t
   t=time.perf_counter_ns(); decoded=dec(packed); dec_ns=time.perf_counter_ns()-t
   verified=hashlib.sha256(decoded).digest()==hashlib.sha256(raw).digest() and decoded==raw
   if not verified: raise RuntimeError(f'verification failed: {dataset}/{name}')
   rows.append(dict(dataset=dataset,method=name,round=rnd,input_bytes=len(raw),output_bytes=len(packed),ratio=len(packed)/len(raw),encode_s=enc_ns/1e9,decode_s=dec_ns/1e9,verified=verified))
print(json.dumps({'platform':platform.platform(),'python':sys.version,'tools':{x:shutil.which(x) for x in ('zstd','lz4','brotli')},'dataset_sha256':{k:hashlib.sha256(v).hexdigest() for k,v in data.items()},'rows':rows},indent=2))
