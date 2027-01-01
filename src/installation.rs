//! Versioned installation document. Atomic commits; legacy files are import-only.
use super::*;
use std::path::Path as FilePath;
const FILE: &str = "installation.json";
pub const SOURCES: &[(&str,&str)] = &[("radarr","movie-info-source.json"),("sonarr","series-info-source.json"),("seerr","discovery-source.json"),("tautulli","history-source.json")];
fn invalid() -> Error { Error(StatusCode::CONFLICT,"Installationskonfigurationen behöver återställas. Befintliga data har inte ändrats.") }
pub fn load(dir: &FilePath) -> Result<Option<Value>> {
    match std::fs::read(dir.join(FILE)) {
        Err(e) if e.kind()==std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(invalid()),
        Ok(b) => {
            let v:Value=serde_json::from_slice(&b).map_err(|_|invalid())?;
            validate(&v)?;
            Ok(Some(v))
        }
    }
}
fn read_legacy(dir:&FilePath,file:&str)->Result<Option<Value>> {
    match std::fs::read(dir.join(file)) {
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),
        Err(_)=>Err(invalid()),
        Ok(b)=>serde_json::from_slice(&b).map(Some).map_err(|_|invalid())
    }
}
pub fn migrate(dir:&FilePath,plex:&str,machine:&str,hosts:&[String])->Result<Value> {
    if let Some(v)=load(dir)? { return Ok(v); }
    if plex.is_empty() || machine.is_empty() || hosts.is_empty(){return Err(invalid());}
    let mut connections=serde_json::Map::new();
    let mut owner=json!({"url":plex,"machine":machine});
    for (kind,file) in SOURCES {
        if let Some(mut c)=read_legacy(dir,file)? {
            if !c.is_object(){return Err(invalid());}
            if *kind=="tautulli" {
                for key in ["plexToken","ownerId"] {if let Some(v)=c.get(key){owner[key]=v.clone();}}
                c.as_object_mut().unwrap().remove("plexToken");
                c.as_object_mut().unwrap().remove("ownerId");
            }
            c["enabled"]=json!(true);connections.insert(kind.to_string(),c);
        }
    }
    let v=json!({"schema":1,"revision":1,"configured":true,"migratedAt":features::now(),"plex":owner,"hosts":hosts,"integrations":connections});
    ai::private_write(&dir.join(FILE),&v)?;
    Ok(v)
}
pub fn source(a:&App,file:&str)->Option<Value> {
    // Never fall back to old credentials when a canonical document exists but is broken.
    match load(&a.data) {
        Err(_)=>None,
        Ok(None)=>read_legacy(&a.data,file).ok().flatten(),
        Ok(Some(v))=>{
            if file=="plex-source.json" {return Some(v["plex"].clone());}
            let kind=SOURCES.iter().find(|(_,f)|*f==file)?.0;
            let mut c=v["integrations"].get(kind)?.clone();
            if c["enabled"]==false{return None;}
            c["machine"]=v["plex"]["machine"].clone();
            c["_revision"]=v["revision"].clone();
            Some(c)
        }
    }
}
pub fn plex_source(a:&App)->Option<Value> {
    if a.data.join(FILE).exists(){source(a,"plex-source.json")}
    else{read_legacy(&a.data,"history-source.json").ok().flatten()}
}
pub fn summary(v:&Value)->Value {
    let mut rows=Vec::new();
    for (kind,_) in SOURCES {
        let c=&v["integrations"][kind];
        rows.push(json!({"kind":kind,"url":c["url"].as_str().unwrap_or(""),"enabled":c["enabled"]==true,"keySaved":c["key"].as_str().is_some_and(|s|!s.is_empty())}));
    }
    json!({"schema":v["schema"],"revision":v["revision"],"plex":{"url":v["plex"]["url"],"machine":v["plex"]["machine"]},"hosts":v["hosts"],"integrations":rows})
}
#[cfg(test)] mod tests {
    use super::*;
    fn dir()->std::path::PathBuf {let p=std::env::temp_dir().join(Uuid::new_v4().to_string());std::fs::create_dir(&p).unwrap();p}
    #[test] fn migration_is_idempotent_private_and_masks_secrets(){
        use std::os::unix::fs::PermissionsExt;
        let p=dir();std::fs::write(p.join("history-source.json"),r#"{"url":"http://tautulli:8181","key":"secret-key","plexToken":"private-owner","ownerId":"1","machine":"abc"}"#).unwrap();
        let v=migrate(&p,"http://plex:32400","abc",&["localhost:8110".into()]).unwrap();
        assert_eq!(v["plex"]["plexToken"],"private-owner");assert!(v["integrations"]["tautulli"].get("plexToken").is_none());
        assert_eq!(migrate(&p,"different","different",&["different".into()]).unwrap(),v);
        assert!(!summary(&v).to_string().contains("secret-key"));assert!(!summary(&v).to_string().contains("private-owner"));
        assert_eq!(std::fs::metadata(p.join(FILE)).unwrap().permissions().mode()&0o777,0o600);
        std::fs::remove_dir_all(p).unwrap();
    }
    #[test] fn corrupt_or_unknown_configuration_never_becomes_fresh_setup(){
        let p=dir();for content in ["{",r#"{"schema":999}"#] {std::fs::write(p.join(FILE),content).unwrap();assert!(load(&p).is_err());assert!(migrate(&p,"x","y",&["z".into()]).is_err());}
        std::fs::remove_dir_all(p).unwrap();
    }
    #[test] fn corrupt_legacy_file_does_not_commit_partial_import(){
        let p=dir();std::fs::write(p.join("movie-info-source.json"),"{").unwrap();assert!(migrate(&p,"x","y",&["z".into()]).is_err());assert!(!p.join(FILE).exists());std::fs::remove_dir_all(p).unwrap();
    }
    #[test] fn disabled_or_broken_canonical_source_does_not_use_legacy_secret(){
        let mut a=crate::tests::app();let p=dir();Arc::get_mut(&mut a).unwrap().data=p.clone();std::fs::write(p.join("movie-info-source.json"),r#"{"key":"old"}"#).unwrap();
        let mut v=migrate(&p,"x","y",&["z".into()]).unwrap();v["integrations"]["radarr"]["enabled"]=json!(false);ai::private_write(&p.join(FILE),&v).unwrap();assert!(source(&a,"movie-info-source.json").is_none());std::fs::write(p.join(FILE),"{").unwrap();assert!(source(&a,"movie-info-source.json").is_none());std::fs::remove_dir_all(p).unwrap();
    }
}
#[derive(Deserialize)]
pub struct ConnectionChange { revision:u64, kind:String, url:String, #[serde(default)] key:String, enabled:bool, #[serde(default)] clear_key:bool }
pub fn valid_url(s:&str)->bool {
    reqwest::Url::parse(s).is_ok_and(|u|matches!(u.scheme(),"http"|"https") && u.host_str().is_some() && u.username().is_empty() && u.password().is_none() && u.query().is_none() && u.fragment().is_none() && !u.host_str().unwrap_or("").starts_with("169.254."))
}
fn changed(v:&Value,c:&ConnectionChange)->Result<Value>{
    if !SOURCES.iter().any(|(k,_)|*k==c.kind) || (!c.url.is_empty() && !valid_url(&c.url)) || (c.enabled && c.url.is_empty()){return Err(Error(StatusCode::BAD_REQUEST,"Ogiltig anslutning eller tjänsteadress."));}
    if v["revision"].as_u64()!=Some(c.revision){return Err(Error(StatusCode::CONFLICT,"Inställningarna ändrades i ett annat fönster. Ladda om innan du sparar."));}
    let mut row=v["integrations"][&c.kind].clone();if !row.is_object(){row=json!({});}
    row["url"]=json!(c.url.trim_end_matches('/'));row["enabled"]=json!(c.enabled);
    if c.clear_key {row["key"]=json!("");}else if !c.key.is_empty(){row["key"]=json!(c.key);}
    if c.enabled && row["key"].as_str().is_none_or(|x|x.is_empty()){return Err(Error(StatusCode::BAD_REQUEST,"En API-nyckel krävs."));}
    Ok(row)
}
pub async fn get(State(a):State<App>,h:HeaderMap)->Result<Json<Value>>{
    features::admin(&a,&h)?;
    let v=load(&a.data)?.ok_or_else(invalid)?;Ok(Json(summary(&v)))
}
pub async fn save(State(a):State<App>,h:HeaderMap,Json(c):Json<ConnectionChange>)->Result<Json<Value>>{
    let actor=features::admin(&a,&h)?;
    // Background commits compare this revision under the same short-lived lock.
    let _lock=a.settings_write.lock().await;
    let mut v=load(&a.data)?.ok_or_else(invalid)?;let row=changed(&v,&c)?;
    v["integrations"][&c.kind]=row;v["revision"]=json!(c.revision+1);
    audit(&mut v,"integration_saved",&c.kind,&actor.user_id);
    ai::private_write(&a.data.join(FILE),&v)?;
    Ok(Json(summary(&v)))
}
pub async fn test(State(a):State<App>,h:HeaderMap,Json(c):Json<ConnectionChange>)->Result<Json<Value>>{
    features::admin(&a,&h)?;let v=load(&a.data)?.ok_or_else(invalid)?;let row=changed(&v,&c)?;
    let path=match c.kind.as_str(){"radarr"|"sonarr"=>"/api/v3/system/status","seerr"=>"/api/v1/settings/main","tautulli"=>"/api/v2?cmd=get_server_info",_=>return Err(invalid())};
    let response=a.http.get(format!("{}{}",row["url"].as_str().ok_or_else(invalid)?,path)).header("X-Api-Key",row["key"].as_str().unwrap_or("")).timeout(Duration::from_secs(10)).send().await.map_err(|_|Error(StatusCode::BAD_GATEWAY,"Anslutningen misslyckades. Kontrollera adress och nätverk."))?;
    if !response.status().is_success(){return Err(Error(StatusCode::BAD_GATEWAY,"Tjänsten nekade anslutningen. Kontrollera adress och API-nyckel."));}
    let body:Value=response.json().await.map_err(|_|Error(StatusCode::BAD_GATEWAY,"Tjänsten gav ett oväntat svar."))?;
    let valid=match c.kind.as_str(){"radarr"|"sonarr"=>body["version"].is_string(),"seerr"=>body.is_object() && body.get("apiKey").is_some(),"tautulli"=>body["response"]["result"]=="success",_=>false};
    if !valid{return Err(Error(StatusCode::BAD_GATEWAY,"Svaret matchar inte den valda tjänsten."));}
    Ok(Json(json!({"ok":true})))
}
#[cfg(test)]mod endpoint_tests{
 use super::*;
 #[test]fn revisions_keys_and_urls_are_validated(){let v=json!({"revision":4,"integrations":{"radarr":{"key":"preserved","enabled":true}}});let mut c=ConnectionChange{revision:3,kind:"radarr".into(),url:"http://radarr:7878/base".into(),key:"".into(),enabled:true,clear_key:false};assert!(changed(&v,&c).is_err());c.revision=4;assert_eq!(changed(&v,&c).unwrap()["key"],"preserved");for url in ["file:///etc/passwd","http://user:pass@host/","http://169.254.169.254/","https://host/?token=x"]{c.url=url.into();assert!(changed(&v,&c).is_err());}c.url="http://radarr:7878".into();c.clear_key=true;assert!(changed(&v,&c).is_err());c.enabled=false;assert_eq!(changed(&v,&c).unwrap()["key"],"");}
 #[tokio::test]async fn integrations_require_admin(){let a=crate::tests::app();assert!(get(State(a.clone()),HeaderMap::new()).await.is_err());let c=ConnectionChange{revision:0,kind:"radarr".into(),url:"http://host".into(),key:"x".into(),enabled:true,clear_key:false};assert!(save(State(a),HeaderMap::new(),Json(c)).await.is_err());}
}
pub async fn store_from(a:&App,source:&Value,path:&FilePath,value:&Value)->Result<()> {
 let _lock=a.settings_write.lock().await;
 if let Some(v)=load(&a.data)? {if source["_revision"]!=v["revision"] {return Err(Error(StatusCode::CONFLICT,"Anslutningen ändrades. Det gamla bakgrundsresultatet ignorerades."));}}
 ai::private_write(path,value)
}
#[cfg(test)]mod job_tests{
 use super::*;
 #[tokio::test]async fn outdated_job_cannot_commit_after_revision_change(){let mut a=crate::tests::app();let p=std::env::temp_dir().join(Uuid::new_v4().to_string());std::fs::create_dir(&p).unwrap();Arc::get_mut(&mut a).unwrap().data=p.clone();std::fs::write(p.join("movie-info-source.json"),r#"{"key":"test"}"#).unwrap();let mut v=migrate(&p,"http://plex","m",&["localhost".into()]).unwrap();let old=source(&a,"movie-info-source.json").unwrap();v["revision"]=json!(2);ai::private_write(&p.join(FILE),&v).unwrap();let target=p.join("test-cache.json");assert!(store_from(&a,&old,&target,&json!({"outdated":true})).await.is_err());assert!(!target.exists());let current=source(&a,"movie-info-source.json").unwrap();store_from(&a,&current,&target,&json!({"current":true})).await.unwrap();std::fs::remove_dir_all(p).unwrap();}
}

pub fn validate(v:&Value)->Result<()> {
 if v["schema"]!=1 || !v["revision"].is_u64() || !v["integrations"].is_object() || !v["plex"]["url"].is_string() || v["plex"]["machine"].as_str().is_none_or(|s|s.is_empty()) || v["hosts"].as_array().is_none_or(|h|h.is_empty() || h.iter().any(|x|x.as_str().is_none_or(|s|s.is_empty()))) {return Err(invalid());}
 Ok(())
}
pub fn interval(a:&App,kind:&str)->Duration{Duration::from_secs(load(&a.data).ok().flatten().and_then(|v|v["jobs"][kind].as_u64()).unwrap_or(300).clamp(60,86400))}
#[derive(Deserialize)]pub struct SystemChange{revision:u64,history_seconds:u64,library_seconds:u64,public_url:String,#[serde(default)] plex_url:Option<String>}
pub async fn system_get(State(a):State<App>,h:HeaderMap)->Result<Json<Value>>{
 features::admin(&a,&h)?;let v=load(&a.data)?.ok_or_else(invalid)?;
 Ok(Json(json!({"revision":v["revision"],"history_seconds":interval(&a,"history_seconds").as_secs(),"library_seconds":interval(&a,"library_seconds").as_secs(),"public_url":v["public_url"].as_str().unwrap_or(""),"hosts":a.hosts,"plex_url":v["plex"]["url"],"restartRequired":v["plex"]["url"]!=a.plex,"environmentOverrides":{"hosts":std::env::var_os("ALLOWED_HOSTS").is_some(),"plex":std::env::var_os("PLEX_URL").is_some()},"version":env!("CARGO_PKG_VERSION"),"setupComplete":true,"events":v["audit"].as_array().cloned().unwrap_or_default()})))
}
pub async fn system_save(State(a):State<App>,h:HeaderMap,Json(c):Json<SystemChange>)->Result<Json<Value>>{
 let actor=features::admin(&a,&h)?;
 if !(60..=86400).contains(&c.history_seconds)||!(60..=86400).contains(&c.library_seconds)||(!c.public_url.is_empty() && (!valid_url(&c.public_url)||reqwest::Url::parse(&c.public_url).is_ok_and(|u|u.path()!="/"))){return Err(Error(StatusCode::BAD_REQUEST,"Använd intervall från 60 till 86400 sekunder och en appadress utan undersökväg."));}
 let mut restart=false;
 if let Some(ref url)=c.plex_url {
  if !valid_url(url){return Err(Error(StatusCode::BAD_REQUEST,"Ogiltig Plex-adress."));}
  if url.trim_end_matches('/')!=a.plex {
   if std::env::var_os("PLEX_URL").is_some(){return Err(Error(StatusCode::CONFLICT,"Plex-adressen styrs av miljövariabeln PLEX_URL."));}
   let response=a.http.get(format!("{}/identity",url.trim_end_matches('/'))).timeout(Duration::from_secs(10)).send().await.map_err(|_|upstream())?.error_for_status().map_err(|_|upstream())?.text().await.map_err(|_|upstream())?;
   let doc=roxmltree::Document::parse(&response).map_err(|_|upstream())?;
   if doc.root_element().attribute("machineIdentifier")!=Some(a.machine.as_str()){return Err(Error(StatusCode::CONFLICT,"Adressen tillhör en annan Plex-server."));}
   restart=true;
  }
 }
 let _lock=a.settings_write.lock().await;let mut v=load(&a.data)?.ok_or_else(invalid)?;
 if v["revision"].as_u64()!=Some(c.revision){return Err(Error(StatusCode::CONFLICT,"Inställningarna ändrades. Ladda om innan du sparar."));}
 if let Some(ref url)=c.plex_url {v["plex"]["url"]=json!(url.trim_end_matches('/'));}
 v["jobs"]=json!({"history_seconds":c.history_seconds,"library_seconds":c.library_seconds});v["public_url"]=json!(c.public_url);v["revision"]=json!(c.revision+1);
 audit(&mut v,"system_settings_saved","system",&actor.user_id);
 ai::private_write(&a.data.join(FILE),&v)?;Ok(Json(json!({"ok":true,"revision":c.revision+1,"restartRequired":restart})))
}

fn audit(v:&mut Value,action:&str,kind:&str,actor:&str){
 let mut rows=v["audit"].as_array().cloned().unwrap_or_default();
 rows.push(json!({"at":features::now(),"action":action,"kind":kind,"actor":actor,"revision":v["revision"]}));
 if rows.len()>200{rows.drain(..rows.len()-200);}
 v["audit"]=json!(rows);
}
