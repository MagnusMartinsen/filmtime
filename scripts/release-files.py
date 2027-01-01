#!/usr/bin/env python3
"""Deterministic source distribution; never include the server working directory."""
import argparse,hashlib,io,json,re,tarfile
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
EXCLUDED={'load.py','ai-live.py','performance.cjs','relevance-eval.py','relevance-index-baseline.py','relevance-cases.py'}
TOP=['Cargo.toml','Cargo.lock','Dockerfile','compose.example.yaml','compose.registry.yaml','.env.example','.dockerignore','.gitignore','README.md','CHANGELOG.md','INSTALL.md','SECURITY.md','CONTRIBUTING.md','THIRD_PARTY.md','LICENSE','ASSET-RIGHTS.md']
def source_files(root=ROOT):
 files=[]
 for folder in ['src','static','tests','scripts','.github','indexer','docs']:
  for p in (root/folder).rglob('*'):
   if any(x in p.relative_to(root).parts for x in ['node_modules','__pycache__','.git']):continue
   if p.is_symlink():raise ValueError('Symlink in release source: '+str(p.relative_to(root)))
   if p.is_file() and p.name not in EXCLUDED and str(p.relative_to(root)) != 'indexer/compose.yaml':files.append(p)
 files += [root/name for name in TOP if (root/name).is_file()]
 for p in files:
  relative=p.relative_to(root)
  if p.is_symlink() or p.suffix in ['.db','.sqlite','.log','.enc'] or p.name.startswith('.env') and p.name!='.env.example':raise ValueError('Private file type: '+str(relative))
  if p.suffix not in ['.png','.jpg','.webp','.ico']:
   text=p.read_text()
   if re.search(r'(?:sk-ant-api\w*-|sk-proj-)[A-Za-z0-9_-]{20,}',text):raise ValueError('Credential pattern in '+str(relative))
 return sorted(files,key=lambda p:str(p.relative_to(root)))
def package(files,target):
 if target.exists():raise ValueError('Destination already exists')
 manifest={str(p.relative_to(ROOT)):hashlib.sha256(p.read_bytes()).hexdigest() for p in files}
 target.parent.mkdir(parents=True,exist_ok=True)
 with tarfile.open(target,'w') as archive:
  for name in list(manifest)+['SOURCE-MANIFEST.json']:
   data=(ROOT/name).read_bytes() if name in manifest else (json.dumps(manifest,indent=2)+'\n').encode()
   if name in manifest and hashlib.sha256(data).hexdigest()!=manifest[name]:raise ValueError('Source changed during packaging')
   item=tarfile.TarInfo('filmtime/'+name);item.size=len(data);item.mode=0o644;item.mtime=0
   archive.addfile(item,io.BytesIO(data))
 # Read back every entry and verify source allowlist and bytes.
 with tarfile.open(target) as archive:
  expected={'filmtime/'+n for n in manifest}|{'filmtime/SOURCE-MANIFEST.json'}
  if set(archive.getnames())!=expected:raise ValueError('Archive manifest mismatch')
  for name,digest in manifest.items():
   if hashlib.sha256(archive.extractfile('filmtime/'+name).read()).hexdigest()!=digest:raise ValueError('Archive verification failed')
 target.with_suffix(target.suffix+'.sha256').write_text(hashlib.sha256(target.read_bytes()).hexdigest()+'  '+target.name+'\n')
 print(f'Verified {len(files)} source files: {target}')
if __name__=='__main__':
 parser=argparse.ArgumentParser();parser.add_argument('--package',type=Path);parser.add_argument('--public',action='store_true');args=parser.parse_args()
 try:
  files=source_files()
  if args.public and (not (ROOT/'LICENSE').exists() or not (ROOT/'ASSET-RIGHTS.md').exists()):raise ValueError('Public release requires an approved LICENSE and ASSET-RIGHTS.md. No publication performed.')
  if args.package:package(files,args.package.resolve())
  else:print('\n'.join(str(p.relative_to(ROOT)) for p in files))
 except (ValueError,OSError) as error:parser.exit(1,str(error)+'\n')
