"""Private, incremental lexical/vector index. No user history or media files."""
import array,contextlib,hashlib,hmac,json,math,os,pathlib,re,sqlite3,threading,time,urllib.request
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
ROOT=pathlib.Path(os.environ.get('INDEX_DATA','/index'));ROOT.mkdir(exist_ok=True)
MODEL=os.environ.get('EMBED_MODEL','embeddinggemma');OLLAMA=os.environ.get('OLLAMA_URL','http://ollama:11434')
KEY=pathlib.Path(os.environ.get('INDEX_KEY','/run/index-key')).read_text().strip()
LOCK=threading.Lock();INFER=threading.Lock();WAKE=threading.Event();SEARCHING=threading.Event()
FIELDS=('id','kind','title','originalTitle','year','summary','genres','cast','roles','directors','writers','countries','language','studio','tagline','collections','keywords','contentRating','imdbRating','imdbVotes','minutes','searchTranslations','seasons','episodes','releaseDate','imdbId','tmdbId','posterVersion','trailerUrl')
@contextlib.contextmanager
def db():
 c=sqlite3.connect(ROOT/'index.sqlite',timeout=30)
 try:
  c.execute('pragma busy_timeout=30000');c.execute('pragma temp_store=MEMORY')
  with c:yield c
 finally:c.close()
def init():
 with db() as c:
  c.executescript('''pragma journal_mode=WAL;
  create table if not exists docs(id text primary key, revision text not null, metadata text not null, active integer not null default 1);
  create table if not exists chunks(id text, part integer, revision text, text text, vector blob, model text, primary key(id,part));
  create virtual table if not exists lexical using fts5(id UNINDEXED, text, tokenize='unicode61 remove_diacritics 2');
  create table if not exists staged(id text, part integer, revision text, text text, vector blob, model text, primary key(id,part));
  create table if not exists formats(id text primary key, revision text, version integer);
  create table if not exists query_cache(hash text primary key, vector blob, updated real);
  create table if not exists state(key text primary key,value text);
  ''')
def state(key,value):
 with db() as c:c.execute('insert or replace into state values (?,?)',(key,json.dumps(value)))
def vector(values):
 a=array.array('f',values)
 if not a or any(not math.isfinite(x) for x in a):raise ValueError('invalid embedding')
 return a.tobytes()
def semantic_metadata(meta):
 return {k:v for k,v in meta.items() if k not in ('imdbRating','imdbVotes','imdbId','tmdbId','posterVersion','trailerUrl')}
def chunks(meta):
 # Readable field-aware documents; sentences overlap without dropping metadata.
 title=meta.get('title','');parts=[];current=''
 for field,value in semantic_metadata(meta).items():
  text=value if isinstance(value,str) else json.dumps(value,ensure_ascii=False)
  for sentence in re.split(r'(?<=[.!?])\s+',text):
   words=sentence.split();segments=[];segment=''
   for word in words:
    if len(segment)+len(word)>1100:segments.append(segment);segment=''
    segment+=(' ' if segment else '')+word
   if segment:segments.append(segment)
   for segment in segments:
    entry=field+': '+segment
    if len(current)+len(entry)>1400 and current:
     parts.append('title: '+title+' | text: '+current);current=current[-150:]+' '
    current+=entry+'\n'
 if current:parts.append('title: '+title+' | text: '+current)
 return parts or ['title: '+title]

def sync(rows,allow_empty=False,machine="test"):
 if not isinstance(rows,list) or len(rows)>100000:raise ValueError('invalid snapshot')
 docs={}
 for row in rows:
  if not isinstance(row,dict) or not re.fullmatch(r'\d{1,23}',str(row.get('id',''))):raise ValueError('invalid document')
  m={k:row[k] for k in FIELDS if k in row};m['id']=str(m['id']);m['kind']=m.get('kind','movie')
  if m['kind'] not in ('movie','show'):raise ValueError('invalid media type')
  text=json.dumps(m,ensure_ascii=False,sort_keys=True,separators=(',',':'));revision=hashlib.sha256(json.dumps(semantic_metadata(m),ensure_ascii=False,sort_keys=True,separators=(',',':')).encode()).hexdigest()
  docs[m['id']]=(revision,text,m)
 now=time.time();changed=0
 with LOCK,db() as c:
  source=c.execute("select value from state where key='machine'").fetchone()
  if source and json.loads(source[0])!=machine:
   for table in ('docs','chunks','lexical','staged','formats'):c.execute('delete from '+table)
  c.execute('insert or replace into state values (?,?)',('machine',json.dumps(machine)))
  old={r[0]:(r[1],r[2]) for r in c.execute('select id,revision,active from docs')}
  lexical_rows={id:rowid for rowid,id in c.execute('select rowid,id from lexical')}
  if not docs and any(active for _,active in old.values()) and not allow_empty:
   raise ValueError('empty snapshot requires explicit confirmation')
  for id,(rev,text,m) in docs.items():
   if old.get(id)==(rev,1):
    ready=c.execute('select 1 from formats where id=? and revision=? and version=2',(id,rev)).fetchone()
    queued=c.execute('select 1 from staged where id=? and revision=?',(id,rev)).fetchone()
    if not ready and not queued:
     c.execute('delete from staged where id=?',(id,))
     c.executemany('insert into staged values (?,?,?,?,NULL,?)',[(id,i,rev,t,MODEL) for i,t in enumerate(chunks(m))])
    previous=c.execute('select metadata from docs where id=?',(id,)).fetchone()[0]
    if previous!=text:
     c.execute('update docs set metadata=? where id=?',(text,id));c.execute('delete from lexical where rowid=?',(lexical_rows.get(id,-1),));c.execute('insert into lexical values (?,?)',(id,text))
    continue
   changed+=1;c.execute('insert or replace into docs values (?,?,?,1)',(id,rev,text));c.execute('delete from lexical where rowid=?',(lexical_rows.get(id,-1),));c.execute('insert into lexical values (?,?)',(id,text))
   c.execute('delete from chunks where id=?',(id,));c.execute('delete from staged where id=?',(id,));c.execute('insert or replace into formats values (?,?,2)',(id,rev))
   c.executemany('insert into chunks values (?,?,?,?,NULL,?)',[(id,i,rev,t,MODEL) for i,t in enumerate(chunks(m))])
  removed={id for id in old if id not in docs and old[id][1]==1}
  for id in removed:
   # Tombstones remove availability immediately; stale vectors cannot be searched.
   c.execute('update docs set active=0 where id=?',(id,));c.execute('delete from lexical where rowid=?',(lexical_rows.get(id,-1),));c.execute('delete from chunks where id=?',(id,));c.execute('delete from staged where id=?',(id,));c.execute('delete from formats where id=?',(id,))
  c.execute('insert or replace into state values (?,?)',('sync',json.dumps({'updated':now,'total':len(docs),'changed':changed,'removed':len(removed)})))
 WAKE.set();return {'total':len(docs),'changed':changed,'removed':len(removed)}
def embed(texts):
 body={'model':MODEL,'input':texts,'truncate':False,'keep_alive':'30m','options':{'num_thread':2}}
 with INFER:
  req=urllib.request.Request(OLLAMA+'/api/embed',data=json.dumps(body).encode(),headers={'Content-Type':'application/json'})
  with urllib.request.urlopen(req,timeout=180) as r:v=json.load(r)
 values=v.get('embeddings',[])
 if len(values)!=len(texts):raise ValueError('embedding count mismatch')
 return [vector(x) for x in values]
def query_vector(text):
 key=hashlib.sha256((MODEL+'\0'+text).encode()).hexdigest()
 with db() as c:hit=c.execute('select vector from query_cache where hash=?',(key,)).fetchone()
 if hit:return hit[0]
 result=embed(['task: search result | query: '+text])[0]
 with db() as c:
  c.execute('insert or replace into query_cache values (?,?,?)',(key,result,time.time()))
  c.execute('delete from query_cache where hash in (select hash from query_cache order by updated desc limit -1 offset 256)')
 return result
def search(text,ids):
 if not isinstance(text,str) or len(text)>8000 or not isinstance(ids,list) or len(ids)>100000:raise ValueError('invalid search')
 allowed={str(x) for x in ids}
 with db() as c:
  ready={r[0] for r in c.execute('select id from docs where active=1 and not exists(select 1 from chunks where chunks.id=docs.id and (vector is null or model<>?))',(MODEL,))}
 # The app requires 90% coverage of this eligible subset. Avoid computing an
 # embedding that would be discarded, and free CPU for the background index.
 use_vectors=bool(allowed) and len(allowed&ready)*100>=len(allowed)*90
 q=None
 if use_vectors:
  SEARCHING.set()
  try:q=array.array('f');q.frombytes(query_vector(text))
  except Exception:q=None
  finally:SEARCHING.clear()
 scores={};lex={}
 with db() as c:
  terms=re.findall(r'[^\W_]+',text.lower(),re.UNICODE)[:40]
  if terms:
   query=' OR '.join('"'+t+'"' for t in terms)
   for id,rank in c.execute('select id,bm25(lexical) from lexical where lexical match ? order by bm25(lexical)',(query,)):
    if id in allowed:lex[id]=float(-rank)
  for id,blob in c.execute('select chunks.id,vector from chunks join docs on docs.id=chunks.id where docs.active=1 and chunks.revision=docs.revision and chunks.model=? and vector is not null and not exists(select 1 from chunks pending where pending.id=docs.id and (pending.vector is null or pending.model<>?))',(MODEL,MODEL)):
   if id not in allowed or q is None:continue
   a=array.array('f');a.frombytes(blob)
   if len(a)!=len(q):continue
   score=sum(x*y for x,y in zip(a,q));scores[id]=max(scores.get(id,-1),score)
 # Return only allowed IDs, never another user's titles or metadata.
 return {'scores':scores,'lexical':lex,'embedded':len(scores),'model':MODEL,'mode':'hybrid' if scores else 'lexical'}
def status():
 with db() as c:
  return {'model':MODEL,'migrationQueued':c.execute('select count(distinct id) from staged').fetchone()[0],'documents':c.execute('select count(*) from docs where active=1').fetchone()[0],'chunks':c.execute('select count(*) from chunks').fetchone()[0],'indexed':c.execute('select count(*) from chunks where vector is not null and model=?',(MODEL,)).fetchone()[0],'coverage':{kind:{'titles':c.execute("select count(*) from docs where active=1 and json_extract(metadata,'$.kind')=?",(kind,)).fetchone()[0],'complete':c.execute("select count(*) from docs where active=1 and json_extract(metadata,'$.kind')=? and not exists(select 1 from chunks where chunks.id=docs.id and (vector is null or model<>?))",(kind,MODEL)).fetchone()[0]} for kind in ('movie','show')},'state':{k:json.loads(v) for k,v in c.execute('select key,value from state')}}
def worker():
 turn=0
 while True:
  try:
   with db() as c:paused=c.execute("select value from state where key='pausedUntil'").fetchone()
   if paused and float(json.loads(paused[0]))>time.time():time.sleep(1);continue
   if SEARCHING.is_set():time.sleep(.2);continue
   with db() as c:
    pending=[]
    # Alternate format migration and initial indexing; both media types get turns.
    turn+=1;table='staged' if turn%2 else 'chunks'
    for kind in ('show','movie'):
     for source in (table,'chunks' if table=='staged' else 'staged'):
      rows=c.execute("select x.id,part,x.revision,text from "+source+" x join docs on docs.id=x.id where docs.active=1 and json_extract(metadata,'$.kind')=? and (vector is null or model<>?) order by part,cast(x.id as integer) desc limit 2",(kind,MODEL)).fetchall()
      if rows:
       pending.extend((source,*r) for r in rows);break
   if pending:
    vectors=embed([r[4] for r in pending])
    with db() as c:
     for (source,id,part,rev,_),v in zip(pending,vectors):
      c.execute('update '+source+' set vector=?,model=? where id=? and part=? and revision=?',(v,MODEL,id,part,rev))
      if source=='staged' and not c.execute('select 1 from staged where id=? and (vector is null or model<>?)',(id,MODEL)).fetchone():
       if c.execute('select 1 from docs where id=? and revision=? and active=1',(id,rev)).fetchone():
        c.execute('delete from chunks where id=?',(id,));c.execute('insert into chunks select * from staged where id=?',(id,));c.execute('insert or replace into formats values (?,?,2)',(id,rev))
       c.execute('delete from staged where id=?',(id,))
    state('worker',{'updated':time.time(),'error':False});time.sleep(.2)
   else:WAKE.wait(10);WAKE.clear()
   # Daily reconciliation verifies DB consistency and removes orphaned vectors.
   with db() as c:
    old=c.execute("select value from state where key='reconciled'").fetchone()
    if not old or time.time()-json.loads(old[0])>86400:
     if c.execute('pragma quick_check').fetchone()[0]!='ok':raise ValueError('index consistency check failed')
     c.execute('delete from chunks where id not in (select id from docs where active=1)')
     c.execute('delete from docs where active=0')
     c.execute('insert or replace into state values (?,?)',('reconciled',json.dumps(time.time())))
  except Exception as e:
   # Never log query text, credentials, metadata or provider response bodies.
   state('worker',{'updated':time.time(),'error':True,'errorType':type(e).__name__});time.sleep(10)
class Handler(BaseHTTPRequestHandler):
 def log_message(self,*args):pass
 def reply(self,status,value):
  b=json.dumps(value,separators=(',',':')).encode();self.send_response(status);self.send_header('Content-Type','application/json');self.send_header('Cache-Control','no-store');self.send_header('Content-Length',str(len(b)));self.end_headers();self.wfile.write(b)
 def do_GET(self):
  if self.path=='/health':return self.reply(200,{'ok':True})
  return self.reply(404,{'error':'not found'})
 def do_POST(self):
  if not KEY or not hmac.compare_digest(self.headers.get('X-Index-Key',''),KEY):return self.reply(403,{'error':'forbidden'})
  try:
   size=int(self.headers.get('Content-Length','0'))
   if size<0 or size>64*1024*1024:return self.reply(413,{'error':'too large'})
   body=json.loads(self.rfile.read(size) or b'{}')
   if self.path=='/sync':
    if not isinstance(body.get('machine'),str) or not body['machine']:raise ValueError('missing server scope')
    result=sync(body['movies'],body.get('confirmEmpty') is True,body['machine'])
   elif self.path=='/search':
    with db() as c:source=c.execute("select value from state where key='machine'").fetchone()
    if not source or json.loads(source[0])!=body.get('machine'):return self.reply(503,{'error':'index is not ready for this server'})
    result=search(body['query'],body['ids'])
   elif self.path=='/status':result=status()
   elif self.path=='/pause':state('pausedUntil',time.time()+min(3600,max(0,int(body.get('seconds',0)))));result={'ok':True}
   else:return self.reply(404,{'error':'not found'})
   self.reply(200,result)
  except (ValueError,KeyError,TypeError):self.reply(400,{'error':'invalid request'})
  except Exception as e:
   print(json.dumps({'event':'index_request_failed','error':type(e).__name__,'code':getattr(e,'sqlite_errorname',None)}),flush=True)
   self.reply(503,{'error':'index temporarily unavailable'})
if __name__=='__main__':
 init();threading.Thread(target=worker,daemon=True).start();ThreadingHTTPServer(('0.0.0.0',8111),Handler).serve_forever()
