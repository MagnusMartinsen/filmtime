use super::*;
#[derive(Clone)]
struct Setup { dir:std::path::PathBuf, client:String, hosts:Vec<String>, http:reqwest::Client, done:Arc<tokio::sync::Notify>, lock:Arc<tokio::sync::Mutex<()>> }
fn bad()->Error{Error(StatusCode::BAD_REQUEST,"Installationssteget kunde inte slutföras.")}
fn authorize(s:&Setup,h:&HeaderMap)->Result<()> {
 if installation::load(&s.dir)?.is_some(){return Err(Error(StatusCode::CONFLICT,"Installationen är redan slutförd."));}
 let v=std::fs::read_to_string(s.dir.join("setup-code")).map_err(|_|bad())?;
 if h.get("x-setup-code").and_then(|v|v.to_str().ok())!=Some(v.trim()){return Err(Error(StatusCode::FORBIDDEN,"Ange den lokala installationskoden."));} Ok(())
}
async fn guard_setup(State(s):State<Setup>,r:Request,n:Next)->Response {
 if !r.headers().get(header::HOST).and_then(|v|v.to_str().ok()).is_some_and(|h|s.hosts.iter().any(|x|x==h)) {return Error(StatusCode::BAD_REQUEST,"Värdnamnet är inte tillåtet. Konfigurera ALLOWED_HOSTS.").into_response();}
 if r.method()!=axum::http::Method::GET && !valid_origin(r.headers()){return Error(StatusCode::FORBIDDEN,"Begäran kommer från en otillåten webbadress.").into_response();}
 let mut response=n.run(r).await;response.headers_mut().insert("x-content-type-options","nosniff".parse().unwrap());response.headers_mut().insert("referrer-policy","no-referrer".parse().unwrap());response.headers_mut().insert(header::CACHE_CONTROL,"no-store".parse().unwrap());response.headers_mut().insert("content-security-policy","default-src 'self'; script-src 'self'; style-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'".parse().unwrap());response
}
async fn pin(State(s):State<Setup>,h:HeaderMap)->Result<Json<Value>>{
 let _lock=s.lock.lock().await;authorize(&s,&h)?;
 if let Ok(d)=draft(&s){if let Some(code)=d["code"].as_str(){return Ok(Json(json!({"code":code,"client":s.client})));}}
 let v:Value=s.http.post("https://plex.tv/api/v2/pins").header("X-Plex-Client-Identifier",&s.client).header("X-Plex-Product","Filmtime").header("Accept","application/json").query(&[("strong","true")]).send().await.map_err(|_|bad())?.error_for_status().map_err(|_|bad())?.json().await.map_err(|_|bad())?;
 if !v["id"].is_u64() || !v["code"].is_string(){return Err(bad());}
 ai::private_write(&s.dir.join("setup-draft.json"),&json!({"pin":v["id"],"code":v["code"],"created":features::now()}))?;
 Ok(Json(json!({"code":v["code"],"client":s.client})))
}
fn draft(s:&Setup)->Result<Value>{
 let v:Value=serde_json::from_slice(&std::fs::read(s.dir.join("setup-draft.json")).map_err(|_|bad())?).map_err(|_|bad())?;
 if features::now().saturating_sub(v["created"].as_u64().unwrap_or(0))>900{return Err(Error(StatusCode::CONFLICT,"Installationsinloggningen har gått ut. Starta Plex-inloggningen igen."));}Ok(v)
}
async fn account(s:&Setup)->Result<(Value,String,Vec<Value>)>{
 let mut d=draft(s)?;
 let token=if let Some(token)=d["accountToken"].as_str(){token.to_owned()}else{
 let v:Value=s.http.get(format!("https://plex.tv/api/v2/pins/{}",d["pin"].as_u64().ok_or_else(bad)?)).header("X-Plex-Client-Identifier",&s.client).header("Accept","application/json").send().await.map_err(|_|bad())?.error_for_status().map_err(|_|bad())?.json().await.map_err(|_|bad())?;
 v["authToken"].as_str().ok_or(Error(StatusCode::CONFLICT,"Slutför Plex-inloggningen först."))?.to_owned()};
 let user:Value=s.http.get("https://plex.tv/api/v2/user").header("X-Plex-Token",&token).header("Accept","application/json").send().await.map_err(|_|bad())?.error_for_status().map_err(|_|bad())?.json().await.map_err(|_|bad())?;
 let resources:Vec<Value>=s.http.get("https://plex.tv/api/v2/resources?includeHttps=1").header("X-Plex-Token",&token).header("X-Plex-Client-Identifier",&s.client).header("Accept","application/json").send().await.map_err(|_|bad())?.error_for_status().map_err(|_|bad())?.json().await.map_err(|_|bad())?;
 if d.get("accountToken").is_none(){d["accountToken"]=json!(token);ai::private_write(&s.dir.join("setup-draft.json"),&d)?;}
 Ok((user,token,resources.into_iter().filter(|r|r["owned"]==true && r["provides"].as_str().is_some_and(|p|p.split(',').any(|p|p=="server"))).collect()))
}
async fn servers(State(s):State<Setup>,h:HeaderMap)->Result<Json<Value>>{
 let _lock=s.lock.lock().await;authorize(&s,&h)?;let (_,_,rs)=account(&s).await?;
 Ok(Json(json!({"draft":draft(&s).ok().map(|d|json!({"url":d["url"],"server":d["server"]})),"servers":rs.iter().map(|r|json!({"id":r["clientIdentifier"],"name":r["name"]})).collect::<Vec<_>>()})))
}
#[derive(Deserialize)]struct Finish{server:String,url:String,#[serde(default)] libraries:Vec<String>,#[serde(default)] emails:Vec<String>}
async fn libraries(State(s):State<Setup>,h:HeaderMap,Json(f):Json<Finish>)->Result<Json<Value>>{
 let _lock=s.lock.lock().await;authorize(&s,&h)?;
 if !installation::valid_url(&f.url){return Err(bad());}
 let (_,_,rs)=account(&s).await?;let r=rs.iter().find(|r|r["clientIdentifier"]==f.server).ok_or_else(bad)?;
 let v:Value=s.http.get(format!("{}/library/sections",f.url.trim_end_matches('/'))).header("X-Plex-Token",r["accessToken"].as_str().ok_or_else(bad)?).header("Accept","application/json").send().await.map_err(|_|bad())?.error_for_status().map_err(|_|bad())?.json().await.map_err(|_|bad())?;
 let rows=v["MediaContainer"]["Directory"].as_array().ok_or_else(bad)?;
 let mut d=draft(&s)?;d["url"]=json!(f.url);d["server"]=json!(f.server);ai::private_write(&s.dir.join("setup-draft.json"),&d)?;
 Ok(Json(json!({"libraries":rows.iter().filter(|l|l["type"]=="movie"||l["type"]=="show").map(|l|json!({"id":l["key"],"name":l["title"],"kind":l["type"]})).collect::<Vec<_>>()})))
}
async fn finish(State(s):State<Setup>,h:HeaderMap,Json(f):Json<Finish>)->Result<Json<Value>>{
 let _lock=s.lock.lock().await;authorize(&s,&h)?;
 if !installation::valid_url(&f.url){return Err(bad());}
 let (u,token,rs)=account(&s).await?;
 let resource=rs.iter().find(|r|r["clientIdentifier"]==f.server).ok_or(Error(StatusCode::FORBIDDEN,"Välj en server som ditt Plex-konto äger."))?;
 let access=resource["accessToken"].as_str().ok_or_else(bad)?;
 let response=s.http.get(format!("{}/identity",f.url.trim_end_matches('/'))).header("X-Plex-Token",access).send().await.map_err(|_|bad())?.error_for_status().map_err(|_|bad())?.text().await.map_err(|_|bad())?;
 let doc=roxmltree::Document::parse(&response).map_err(|_|bad())?;
 if doc.root_element().attribute("machineIdentifier")!=Some(f.server.as_str()){return Err(Error(StatusCode::CONFLICT,"Adressen tillhör en annan Plex-server."));}
 if f.libraries.is_empty() || f.libraries.iter().any(|k| k.is_empty() || !k.bytes().all(|c|c.is_ascii_digit())){return Err(Error(StatusCode::BAD_REQUEST,"Välj minst ett bibliotek."));}
 let listed:Value=s.http.get(format!("{}/library/sections",f.url.trim_end_matches('/'))).header("X-Plex-Token",access).header("Accept","application/json").send().await.map_err(|_|bad())?.error_for_status().map_err(|_|bad())?.json().await.map_err(|_|bad())?;
 let available=listed["MediaContainer"]["Directory"].as_array().ok_or_else(bad)?;
 if f.libraries.iter().any(|id|!available.iter().any(|l|l["key"]==*id && (l["type"]=="movie" || l["type"]=="show"))){return Err(bad());}
 let emails:Vec<String>=f.emails.iter().map(|e|e.trim().to_lowercase()).filter(|e|!e.is_empty()).collect();
 if emails.len()>500 || emails.iter().any(|e|!e.contains('@') || e.len()>254 || e.chars().any(char::is_whitespace)){return Err(Error(StatusCode::BAD_REQUEST,"Ogiltig tillåten e-postadress."));}
 let uid=u["id"].as_u64().ok_or_else(bad)?.to_string();
 let v=json!({"schema":1,"revision":1,"configured":true,"plex":{"url":f.url.trim_end_matches('/'),"machine":f.server,"ownerId":uid,"plexToken":token,"libraries":f.libraries},"hosts":s.hosts,"integrations":{},"initialAccess":{"approval":true,"email_only":!emails.is_empty(),"allowed_emails":emails}});
 ai::private_write(&s.dir.join("installation.json"),&v)?;
 let _=std::fs::remove_file(s.dir.join("setup-code"));let _=std::fs::remove_file(s.dir.join("setup-draft.json"));s.done.notify_one();Ok(Json(json!({"ok":true})))
}
pub async fn run(dir:std::path::PathBuf,client:String,hosts:Vec<String>)->Result<Value>{
 use std::os::unix::fs::OpenOptionsExt;use std::io::Write;
 if !dir.join("setup-code").exists(){let mut f=std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join("setup-code")).map_err(|_|bad())?;write!(f,"{}",Uuid::new_v4()).map_err(|_|bad())?;f.sync_all().map_err(|_|bad())?;}
 let s=Setup{dir:dir.clone(),client,hosts,http:reqwest::Client::builder().timeout(Duration::from_secs(15)).redirect(reqwest::redirect::Policy::none()).build().map_err(|_|bad())?,done:Arc::new(tokio::sync::Notify::new()),lock:Arc::new(tokio::sync::Mutex::new(()))};
 let done=s.done.clone();
 let router=Router::new().route("/",get(||async{axum::response::Redirect::temporary("/setup")})).route("/setup",get(||async{Html(include_str!("../static/setup.html"))})).route("/setup.js",get(||async{([(header::CONTENT_TYPE,"text/javascript")],concat!("const SETUP_EN=",include_str!("../static/locales/en.json"),";\n",include_str!("../static/setup.js")))})).route("/style.css",get(||async{([(header::CONTENT_TYPE,"text/css")],include_str!("../static/style.css"))})).route("/health",get(||async{Json(json!({"ok":true,"setupRequired":true}))})).route("/api/setup/pin",post(pin)).route("/api/setup/servers",post(servers)).route("/api/setup/finish",post(finish)).route("/api/setup/libraries",post(libraries)).layer(middleware::from_fn_with_state(s.clone(),guard_setup)).with_state(s);
 let listener=tokio::net::TcpListener::bind("0.0.0.0:8110").await.map_err(|_|bad())?;
 println!("Setup required. Run filmkvall setup-code locally to retrieve the one-time code.");
 axum::serve(listener,router).with_graceful_shutdown(async move{done.notified().await}).await.map_err(|_|bad())?;
 installation::load(&dir)?.ok_or_else(bad)
}
#[cfg(test)]mod tests{
 use super::*;
 fn context()->Setup{let dir=std::env::temp_dir().join(Uuid::new_v4().to_string());std::fs::create_dir(&dir).unwrap();std::fs::write(dir.join("setup-code"),"synthetic-code").unwrap();Setup{dir,client:"test".into(),hosts:vec!["localhost:8110".into()],http:reqwest::Client::new(),done:Arc::new(tokio::sync::Notify::new()),lock:Arc::new(tokio::sync::Mutex::new(()))}}
 #[test]fn setup_requires_local_code_and_cannot_reopen_after_install(){let s=context();let mut h=HeaderMap::new();assert!(authorize(&s,&h).is_err());h.insert("x-setup-code","wrong".parse().unwrap());assert!(authorize(&s,&h).is_err());h.insert("x-setup-code","synthetic-code".parse().unwrap());assert!(authorize(&s,&h).is_ok());installation::migrate(&s.dir,"http://plex:32400","machine",&s.hosts).unwrap();assert!(authorize(&s,&h).is_err());std::fs::remove_dir_all(s.dir).unwrap();}
 #[test]fn setup_draft_expiration_is_enforced(){let s=context();ai::private_write(&s.dir.join("setup-draft.json"),&json!({"pin":1,"created":features::now()-901})).unwrap();assert!(draft(&s).is_err());std::fs::remove_dir_all(s.dir).unwrap();}
 #[tokio::test]async fn host_and_origin_checks_are_enforced_before_setup_handlers(){use tower::ServiceExt;let s=context();let app=Router::new().route("/api/setup/pin",post(||async{StatusCode::OK})).layer(middleware::from_fn_with_state(s.clone(),guard_setup));
 for (host,origin,expected)in[("attacker.invalid","http://attacker.invalid",400),("localhost:8110","http://attacker.invalid",403),("localhost:8110","http://localhost:8110",200)]{let r=app.clone().oneshot(Request::builder().method("POST").uri("/api/setup/pin").header("host",host).header("origin",origin).header("x-filmkvall","1").body(Body::empty()).unwrap()).await.unwrap();assert_eq!(r.status().as_u16(),expected);}
 std::fs::remove_dir_all(s.dir).unwrap();}
}
