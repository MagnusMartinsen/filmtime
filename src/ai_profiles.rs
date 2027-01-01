use super::*;
use serde::Serialize;
#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    #[serde(default = "context")]
    pub context_tokens: usize,
}
fn context() -> usize { 8192 }
#[derive(Deserialize)]
pub struct Change {
    #[serde(flatten)]
    pub profile: Profile,
    #[serde(default, rename="apiKey")]
    pub api_key: String,
    #[serde(default, rename="clearKey")]
    pub clear_key: bool,
}
pub fn secondary(c: &features::Settings) -> Option<features::Settings> {
    let p = c.secondary.as_ref()?;
    let mut next = c.clone();
    next.provider = p.provider.clone();
    next.endpoint = p.endpoint.clone();
    next.model = p.model.clone();
    next.context_tokens = p.context_tokens;
    next.key_prefix = "secondary:".into();
    next.secondary = None;
    next.fallback = false;
    Some(next)
}
pub async fn validate(v: &Change) -> Result<()> {
    let p = &v.profile;
    if p.provider.is_empty() { return Ok(()); }
    if !["ollama","openai","hermes","claude","openai-cloud"].contains(&p.provider.as_str()) || p.model.len()>200 || p.endpoint.len()>500 || !(8192..=200000).contains(&p.context_tokens) || v.api_key.len()>4096 || v.api_key.chars().any(|c| c.is_control()) {
        return Err(Error(StatusCode::BAD_REQUEST,"Ogiltiga AI-inställningar."));
    }
    if !ai::cloud(&p.provider) && !p.endpoint.is_empty() { features::ai_client(&p.endpoint).await?; }
    Ok(())
}
pub async fn test(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    features::admin(&a,&h)?;
    let c = a.settings.lock().unwrap().clone();
    let c = secondary(&c).ok_or(Error(StatusCode::BAD_REQUEST,"Sekundär AI är inte konfigurerad."))?;
    let models = ai::models(&a,&c).await?;
    Ok(Json(json!({"ok":true,"models":models})))
}

#[derive(Deserialize)]
pub struct Swap { #[serde(rename="expectedSwapped")] pub expected_swapped:bool }
pub async fn swap(State(a):State<App>,h:HeaderMap,Json(input):Json<Swap>)->Result<Json<Value>> {
    features::admin(&a,&h)?;
    let _guard=a.settings_write.lock().await;
    let mut next=a.settings.lock().unwrap().clone();
    if next.key_slots_swapped!=input.expected_swapped {return Err(Error(StatusCode::CONFLICT,"AI-ordningen har ändrats. Öppna inställningarna igen."));}
    let second=next.secondary.take().filter(|s|!s.provider.is_empty()&&!s.model.trim().is_empty()).ok_or(Error(StatusCode::BAD_REQUEST,"Lägg till en sekundär AI innan du byter ordning."))?;
    if next.model.trim().is_empty(){return Err(Error(StatusCode::BAD_REQUEST,"Välj en primär AI-modell innan du byter ordning."));}
    let first=Profile{provider:next.provider.clone(),endpoint:next.endpoint.clone(),model:next.model.clone(),context_tokens:next.context_tokens};
    next.provider=second.provider;next.endpoint=second.endpoint;next.model=second.model;next.context_tokens=second.context_tokens;
    next.secondary=Some(first);next.key_slots_swapped=!next.key_slots_swapped;
    // Persist before publishing. Keys never move or leave the server.
    ai::private_write(&a.data.join("settings.json"),&serde_json::to_value(&next).map_err(|_|upstream())?)?;
    *a.settings.lock().unwrap()=next.clone();
    Ok(Json(json!({"settings":next,"keys":ai::key_status(&a),"aiReady":ai::ready(&a,&next)})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[test]
    fn legacy_settings_and_secondary_key_scope() {
        let mut c: features::Settings = serde_json::from_value(json!({"provider":"claude","model":"primary"})).unwrap();
        assert!(c.secondary.is_none()); assert!(!c.fallback);
        c.secondary = Some(Profile {provider:"claude".into(), endpoint:"".into(),model:"backup".into(),context_tokens:8192});
        let s = secondary(&c).unwrap();
        assert_eq!(s.key_prefix,"secondary:"); assert_eq!(s.model,"backup");
        assert_eq!(c.model,"primary"); assert!(s.secondary.is_none());
        assert!(serde_json::to_value(s).unwrap().get("key_prefix").is_none());
    }
    #[tokio::test]
    async fn fallback_is_opt_in_and_only_runs_after_failure() {
        let hits = Arc::new(AtomicUsize::new(0));
        let counter=hits.clone();
        let router = Router::new()
            .route("/fail/api/chat",post(|| async {StatusCode::SERVICE_UNAVAILABLE}))
            .route("/ok/api/chat",post(|| async {Json(json!({"message":{"content":"primary"}}))}))
            .route("/backup/api/chat",post(move || {let counter=counter.clone(); async move {counter.fetch_add(1,Ordering::SeqCst);Json(json!({"message":{"content":"secondary"}}))}}));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base=format!("http://{}",listener.local_addr().unwrap());
        let server=tokio::spawn(async move {axum::serve(listener,router).await.unwrap()});
        let a=crate::tests::app();
        let mut c=features::Settings {provider:"ollama".into(),model:"primary".into(),endpoint:format!("{base}/fail"),secondary:Some(Profile {provider:"ollama".into(),endpoint:format!("{base}/backup"),model:"secondary".into(),context_tokens:8192}),..Default::default()};
        let messages=json!([{"role":"system","content":"test"}]);
        assert!(ai::complete(&a,&c,&messages).await.is_err());
        assert_eq!(hits.load(Ordering::SeqCst),0);
        c.fallback=true;
        assert_eq!(ai::complete(&a,&c,&messages).await.unwrap(),"secondary");
        assert_eq!(hits.load(Ordering::SeqCst),1);
        c.endpoint=format!("{base}/ok");
        assert_eq!(ai::complete(&a,&c,&messages).await.unwrap(),"primary");
        assert_eq!(hits.load(Ordering::SeqCst),1);
        server.abort();
    }
    #[tokio::test]
    async fn secondary_credentials_are_independent() {
        let mut a=crate::tests::app();
        let dir=std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();Arc::get_mut(&mut a).unwrap().data=dir.clone();
        ai::save_key(&a,"claude","primary-test-key").unwrap();
        ai::save_key(&a,"secondary:claude","secondary-test-key").unwrap();
        ai::save_key(&a,"secondary:claude","").unwrap();
        let status=ai::key_status(&a);
        assert_eq!(status["claude"],true); assert_eq!(status["secondary:claude"],false);
        assert!(!status.to_string().contains("test-key"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod swap_tests {
    use super::*;
    fn setup()->(App,HeaderMap,std::path::PathBuf) {
        let mut a=crate::tests::app();let dir=std::env::temp_dir().join(Uuid::new_v4().to_string());std::fs::create_dir(&dir).unwrap();Arc::get_mut(&mut a).unwrap().data=dir.clone();
        a.sessions.lock().unwrap().insert("swap-admin".into(),Session{until:Instant::now()+Duration::from_secs(60),pin:None,token:Some("test".into()),name:"Admin".into(),user_id:"1".into(),admin:true,movies:None});
        let mut h=HeaderMap::new();h.insert(header::COOKIE,"filmkvall_session=swap-admin".parse().unwrap());
        {let mut c=a.settings.lock().unwrap();c.provider="claude".into();c.model="first".into();c.context_tokens=8192;c.fallback=true;c.secondary=Some(Profile{provider:"claude".into(),model:"second".into(),endpoint:"".into(),context_tokens:64000});c.allowed_emails=vec!["allowed@example.test".into()];}
        ai::save_key(&a,"claude","test-first").unwrap();ai::save_key(&a,"secondary:claude","test-second").unwrap();(a,h,dir)
    }
    #[tokio::test]
    async fn swap_preserves_keys_settings_and_restart_then_saves_to_correct_slot() {
        let (a,h,dir)=setup();let before=std::fs::read(dir.join("ai-keys.json")).unwrap();
        let Json(reply)=swap(State(a.clone()),h.clone(),Json(Swap{expected_swapped:false})).await.unwrap();
        assert_eq!(reply["settings"]["model"],"second");assert!(!reply.to_string().contains("test-first"));
        assert_eq!(before,std::fs::read(dir.join("ai-keys.json")).unwrap());
        let c:features::Settings=serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap();
        assert_eq!(c.context_tokens,64000);assert_eq!(c.secondary.as_ref().unwrap().context_tokens,8192);assert!(c.fallback);assert_eq!(c.allowed_emails,vec!["allowed@example.test"]);
        assert_eq!(ai::credential_prefix(&c),"secondary:");assert_eq!(ai::credential_prefix(&secondary(&c).unwrap()),"");
        assert!(ai::ready(&a,&c));assert!(ai::ready(&a,&secondary(&c).unwrap()));
        assert_eq!(swap(State(a.clone()),h.clone(),Json(Swap{expected_swapped:false})).await.err().unwrap().0,StatusCode::CONFLICT);
        let input=serde_json::from_value(json!({"approval":true,"provider":"claude","endpoint":"","model":"second","apiKey":"updated-primary"})).unwrap();
        let _=features::settings_post(State(a.clone()),h.clone(),Json(input)).await.unwrap();
        let keys:Value=serde_json::from_slice(&std::fs::read(dir.join("ai-keys.json")).unwrap()).unwrap();assert_eq!(keys["secondary:claude"],"updated-primary");assert_eq!(keys["claude"],"test-first");
        let _=swap(State(a.clone()),h,Json(Swap{expected_swapped:true})).await.unwrap();let c=a.settings.lock().unwrap().clone();assert_eq!(c.model,"first");assert!(!c.key_slots_swapped);assert_eq!(c.secondary.unwrap().model,"second");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[tokio::test]
    async fn swap_requires_admin_and_does_not_change_memory_when_persistence_fails() {
        let (a,h,dir)=setup();a.sessions.lock().unwrap().get_mut("swap-admin").unwrap().admin=false;
        assert_eq!(swap(State(a.clone()),h.clone(),Json(Swap{expected_swapped:false})).await.err().unwrap().0,StatusCode::FORBIDDEN);
        a.sessions.lock().unwrap().get_mut("swap-admin").unwrap().admin=true;
        std::fs::remove_dir_all(&dir).unwrap();assert!(swap(State(a.clone()),h.clone(),Json(Swap{expected_swapped:false})).await.is_err());assert_eq!(a.settings.lock().unwrap().model,"first");
        a.settings.lock().unwrap().secondary=None;
        assert_eq!(swap(State(a),h,Json(Swap{expected_swapped:false})).await.err().unwrap().0,StatusCode::BAD_REQUEST);
    }
}
