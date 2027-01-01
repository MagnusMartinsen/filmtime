#!/usr/bin/env python3
"""Synthetic Docker installation/migration regression; never mounts production data."""
import json,os,pathlib,subprocess,sys,tempfile,time,urllib.request,urllib.error,uuid
image=sys.argv[1] if len(sys.argv)>1 else 'local/filmkvall-setup-candidate:0.13.0'
def docker(*args):return subprocess.check_output(['docker',*args],text=True).strip()
def request(base,path,method='GET',body=None,headers=None):
 h={'Content-Type':'application/json','Origin':base,'X-Filmkvall':'1'};h.update(headers or {})
 q=urllib.request.Request(base+path,data=json.dumps(body).encode() if body is not None else None,headers=h,method=method)
 try:
  with urllib.request.urlopen(q,timeout=10) as r:return r.status,r.read()
 except urllib.error.HTTPError as e:return e.code,e.read()
for mode in ['fresh','legacy']:
 name='filmtime-test-'+uuid.uuid4().hex[:8]
 with tempfile.TemporaryDirectory(prefix='filmtime-synthetic-') as tmp:
  p=pathlib.Path(tmp);p.chmod(0o777);sid=str(uuid.uuid4());env=[]
  if mode=='legacy':
   (p/'history-source.json').write_text(json.dumps({'url':'http://127.0.0.1:9','key':'synthetic-api-secret','plexToken':'synthetic-owner-secret','ownerId':'1','machine':'test-machine'}));(p/'sessions').mkdir()
   (p/'sessions'/f'{sid}.json').write_text(json.dumps({'machine':'test-machine','expires':int(time.time())+600,'token':'synthetic-session','name':'Test admin','userId':'1','admin':True}))
   # UID 1000 is used by the image. Fixtures contain no real personal data or credentials.
   (p/'sessions').chmod(0o777)
   env=['-e','PLEX_URL=http://127.0.0.1:9','-e','PLEX_MACHINE_ID=test-machine']
  try:
   docker('run','-d','--user',str(os.getuid())+':'+str(os.getgid()),'--name',name,'-p','127.0.0.1::8110','-e','ALLOWED_HOSTS=127.0.0.1:8110,fixture.local',*env,'-v',tmp+':/data',image)
   port=json.loads(docker('inspect',name))[0]['NetworkSettings']['Ports']['8110/tcp'][0]['HostPort'];base='http://127.0.0.1:'+port
   # Host allowlist stays explicit while Docker assigns an ephemeral port.
   h={'Host':'fixture.local','Origin':'http://fixture.local'}
   for _ in range(60):
    try:
     if request(base,'/health',headers=h)[0]==200:break
    except (OSError,urllib.error.URLError):pass
    time.sleep(.25)
   else:raise AssertionError('App did not become ready')
   assert request(base,'/health',headers={'Host':'wrong.invalid'})[0]==400
   if mode=='fresh':
    assert request(base,'/setup',headers=h)[0]==200
    assert request(base,'/api/admin/integrations',headers=h)[0]==404
    assert request(base,'/api/setup/pin','POST',{},h)[0]==403
    code=docker('exec',name,'filmkvall','setup-code');assert len(code)>30
    assert not (p/'installation.json').exists()
    assert request(base,'/api/setup/pin','POST',{},dict(h,Origin='https://wrong.invalid',**{'X-Setup-Code':code}))[0]==403
    docker('restart',name)
    assert docker('exec',name,'filmkvall','setup-code')==code,'Setup code changed after restart'
   else:
    before=(p/'history-source.json').read_bytes();doc=json.loads((p/'installation.json').read_text());assert doc['plex']['ownerId']=='1'
    assert request(base,'/api/admin/integrations',headers=h)[0]==401
    h['Cookie']='filmkvall_session='+sid
    status,raw=request(base,'/api/admin/integrations',headers=h);assert status==200
    assert b'synthetic-api-secret' not in raw and b'synthetic-owner-secret' not in raw
    change={'revision':1,'kind':'tautulli','url':'http://127.0.0.1:9','key':'','enabled':False}
    assert request(base,'/api/admin/integrations','POST',change,h)[0]==200
    assert request(base,'/api/admin/integrations','POST',change,h)[0]==409
    assert (p/'history-source.json').read_bytes()==before
    assert json.loads((p/'installation.json').read_text())['integrations']['tautulli']['key']=='synthetic-api-secret'
    assert request(base,'/api/setup/pin','POST',{},h)[0]==404
    docker('restart',name)
    port=json.loads(docker('inspect',name))[0]['NetworkSettings']['Ports']['8110/tcp'][0]['HostPort'];base='http://127.0.0.1:'+port
    for _ in range(60):
     try:
      if request(base,'/api/admin/integrations',headers=h)[0]==200:break
     except (OSError,urllib.error.URLError):pass
     time.sleep(.25)
    else:raise AssertionError('Migration restart failed: '+docker('logs',name)[-500:])
    assert json.loads((p/'installation.json').read_text())['revision']==2
    saved=json.loads((p/'installation.json').read_text());(p/'restore-input.json').write_text(json.dumps(saved))
    blocked=subprocess.run(['docker','exec',name,'filmkvall','restore-config','/data/restore-input.json'],capture_output=True,text=True)
    assert blocked.returncode!=0,'Restore must refuse a running instance'
    docker('stop',name)
    (p/'installation.json').write_text('{corrupt')
    docker('run','--rm','--user',str(os.getuid())+':'+str(os.getgid()),'-v',tmp+':/data',image,'filmkvall','restore-config','/data/restore-input.json')
    assert json.loads((p/'installation.json').read_text())==saved
    assert (p/'history-source.json').read_bytes()==before
    print('offline recovery and live-restore refusal: passed',flush=True)
    if len(sys.argv)>2:
     rollback=name+'-rollback'
     try:
      docker('run','-d','--user',str(os.getuid())+':'+str(os.getgid()),'--name',rollback,'-p','127.0.0.1::8110','-e','ALLOWED_HOSTS=127.0.0.1:8110,fixture.local',*env,'-v',tmp+':/data',sys.argv[2])
      port=json.loads(docker('inspect',rollback))[0]['NetworkSettings']['Ports']['8110/tcp'][0]['HostPort'];oldbase='http://127.0.0.1:'+port
      for _ in range(60):
       try:
        if request(oldbase,'/api/admin/diagnostics',headers=h)[0]==200:break
       except (OSError,urllib.error.URLError):pass
       time.sleep(.25)
      else:raise AssertionError('Previous version failed after migration')
      assert json.loads((p/'installation.json').read_text())==saved
      assert (p/'history-source.json').read_bytes()==before
      print('previous-image rollback with retained session and legacy config: passed',flush=True)
     finally:subprocess.run(['docker','rm','-f',rollback],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)

   print(mode+': passed',flush=True)
  finally:
   subprocess.run(['docker','rm','-f',name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
