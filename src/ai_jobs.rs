use super::*;
type Jobs = Mutex<HashMap<String, (String, tokio::sync::watch::Sender<bool>)>>;
fn jobs() -> &'static Jobs {
    static JOBS: std::sync::OnceLock<Jobs> = std::sync::OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}
pub async fn cancel(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let (sid, _) = authenticated(&a, &h)?;
    if let Some(job) = background().lock().unwrap().remove(&sid) {
        let _ = job.cancel.send(true);
    }
    if let Some((_, tx)) = jobs().lock().unwrap().get(&sid) {
        let _ = tx.send(true);
    }
    Ok(Json(json!({"ok":true})))
}

// Short HTTP requests keep CPU inference independent of proxy timeouts. Results
// belong to a login session, expire, and never enter a shared/public cache.
struct Job {
    id: String,
    started: Instant,
    touched: Instant,
    cancel: tokio::sync::watch::Sender<bool>,
    result: Option<(StatusCode, Value)>,
}
fn background() -> &'static Mutex<HashMap<String, Job>> {
    static JOBS: std::sync::OnceLock<Mutex<HashMap<String, Job>>> = std::sync::OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}
fn prune(jobs: &mut HashMap<String, Job>) {
    jobs.retain(|_, job| {
        let keep = job.touched.elapsed() < Duration::from_secs(120);
        if !keep { let _ = job.cancel.send(true); }
        keep
    });
}
pub async fn start(State(a): State<App>, h: HeaderMap, input: Json<features::Find>) -> Result<(StatusCode, Json<Value>)> {
    let (sid, _) = authenticated(&a, &h)?;
    let id = Uuid::new_v4().to_string();
    let (tx, mut rx) = tokio::sync::watch::channel(false);
    {
        let mut jobs = background().lock().unwrap();
        prune(&mut jobs);
        if jobs.get(&sid).is_some_and(|j| j.result.is_none()) || jobs.len() >= 8 && !jobs.contains_key(&sid) {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "AI:n hjälper någon annan. Försök igen snart."));
        }
        jobs.insert(sid.clone(), Job { id: id.clone(), started: Instant::now(), touched: Instant::now(), cancel: tx, result: None });
    }
    let job_id = id.clone();
    tokio::spawn(async move {
        let work = features::recommend(State(a.clone()), h, input);
        tokio::pin!(work);
        let deadline = tokio::time::sleep(Duration::from_secs(600));
        tokio::pin!(deadline);
        let mut lease = tokio::time::interval(Duration::from_secs(10));
        let result = loop {
            tokio::select! {
                result = &mut work => break result,
                _ = rx.changed() => break Err(Error(StatusCode::CONFLICT, "Sökningen avbröts.")),
                _ = &mut deadline => break Err(Error(StatusCode::GATEWAY_TIMEOUT, "AI-sökningen tog för lång tid. Prova en mer avgränsad fråga.")),
                _ = lease.tick() => {
                    let active = background().lock().unwrap().get(&sid).is_some_and(|j| j.id == job_id && j.touched.elapsed() < Duration::from_secs(120));
                    let signed_in = a.sessions.lock().unwrap().get(&sid).is_some_and(|s| s.until > Instant::now());
                    if !active || !signed_in { break Err(Error(StatusCode::CONFLICT, "Sökningen avbröts.")); }
                }
            }
        };
        let mut jobs = background().lock().unwrap();
        if let Some(job) = jobs.get_mut(&sid).filter(|j| j.id == job_id) {
            job.result = Some(match result {
                Ok(Json(value)) => (StatusCode::OK, value),
                Err(Error(status, message)) => (status, json!({"error":message})),
            });
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"jobId":id,"status":"running"}))))
}
pub async fn status(State(a): State<App>, h: HeaderMap, Path(id): Path<String>) -> Result<(StatusCode, Json<Value>)> {
    let (sid, session) = authenticated(&a, &h)?;
    let mut jobs = background().lock().unwrap();
    prune(&mut jobs);
    let job = jobs.get_mut(&sid).filter(|j| j.id == id).ok_or(Error(StatusCode::NOT_FOUND, "Sökningen har avslutats. Starta en ny sökning."))?;
    job.touched = Instant::now();
    if let Some((status, value)) = &job.result {
        // A provider error is a completed job, not a broken status endpoint.
        // Avoid proxy-generated HTML error pages hiding the actionable message.
        if !status.is_success() {
            return Ok((StatusCode::OK, Json(json!({"status":"failed","error":value["error"]}))));
        }
        let mut current=value.clone();
        if let Some(rows)=current["movies"].as_array_mut() {
            rows.retain(|m|session.movies.as_ref().is_some_and(|(_,allowed)|allowed.iter().any(|a|a["id"]==m["id"])));
            if value["all"]==true {current["total"]=json!(rows.len());}
        }
        return Ok((StatusCode::OK, Json(current)));
    }
    Ok((StatusCode::OK, Json(json!({"status":"running","elapsedSeconds":job.started.elapsed().as_secs()}))))
}
pub async fn recommend(
    State(a): State<App>,
    h: HeaderMap,
    input: Json<features::Find>,
) -> Result<Json<Value>> {
    let (sid, _) = authenticated(&a, &h)?;
    let id = Uuid::new_v4().to_string();
    let (tx, mut rx) = tokio::sync::watch::channel(false);
    if let Some((_, old)) = jobs().lock().unwrap().insert(sid.clone(), (id.clone(), tx)) {
        let _ = old.send(true);
    }
    struct Cleanup(String, String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let mut jobs = jobs().lock().unwrap();
            if jobs.get(&self.0).is_some_and(|(id, _)| id == &self.1) {
                jobs.remove(&self.0);
            }
        }
    }
    let _cleanup = Cleanup(sid, id);
    tokio::select! {r=features::recommend(State(a),h,input)=>r,_=rx.changed()=>Err(Error(StatusCode::CONFLICT,"Sökningen avbröts."))}
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cancel_is_scoped_to_session() {
        let a = crate::tests::app();
        let one = Uuid::new_v4().to_string();
        let two = Uuid::new_v4().to_string();
        for id in [&one, &two] {
            a.sessions.lock().unwrap().insert(
                id.clone(),
                Session {
                    until: Instant::now() + Duration::from_secs(60),
                    pin: None,
                    token: Some("test".into()),
                    name: "test".into(),
                    user_id: "1".into(),
                    admin: true,
                    movies: None,
                },
            );
        }
        let (tx1, rx1) = tokio::sync::watch::channel(false);
        let (tx2, rx2) = tokio::sync::watch::channel(false);
        jobs()
            .lock()
            .unwrap()
            .insert(one.clone(), ("job1".into(), tx1));
        jobs()
            .lock()
            .unwrap()
            .insert(two.clone(), ("job2".into(), tx2));
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            format!("filmkvall_session={one}").parse().unwrap(),
        );
        let _ = cancel(State(a), h).await.unwrap();
        assert!(*rx1.borrow());
        assert!(!*rx2.borrow());
        jobs().lock().unwrap().remove(&one);
        jobs().lock().unwrap().remove(&two);
    }

    #[tokio::test]
    async fn background_errors_are_polled_privately_and_cancel_removes_result() {
        let a = crate::tests::app();
        let one = Uuid::new_v4().to_string();
        let two = Uuid::new_v4().to_string();
        for id in [&one, &two] {
            a.sessions.lock().unwrap().insert(id.clone(), Session {
                until: Instant::now() + Duration::from_secs(60), pin: None,
                token: Some("test".into()), name: "test".into(), user_id: "1".into(),
                admin: true, movies: None,
            });
        }
        let headers = |sid: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::COOKIE, format!("filmkvall_session={sid}").parse().unwrap());
            h
        };
        let input = serde_json::from_value(json!({"prompt":"test","kind":"invalid"})).unwrap();
        let (code, Json(started)) = start(State(a.clone()), headers(&one), Json(input)).await.unwrap();
        assert_eq!(code, StatusCode::ACCEPTED);
        let id = started["jobId"].as_str().unwrap().to_owned();
        let err = status(State(a.clone()), headers(&two), Path(id.clone())).await.err().unwrap();
        assert_eq!(err.0, StatusCode::NOT_FOUND);
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let (code, Json(value)) = status(State(a.clone()), headers(&one), Path(id.clone())).await.unwrap();
            if value["status"] != "running" {
                assert_eq!(code, StatusCode::OK);
                assert_eq!(value["status"], "failed");
                assert!(value["error"].is_string());
                cancel(State(a.clone()), headers(&one)).await.unwrap();
                assert!(status(State(a), headers(&one), Path(id)).await.is_err());
                return;
            }
        }
        panic!("background validation did not complete");
    }

    #[tokio::test]
    async fn completed_results_drop_titles_removed_by_a_new_library_sync() {
        let a=crate::tests::app();let sid=Uuid::new_v4().to_string();let id=Uuid::new_v4().to_string();
        a.sessions.lock().unwrap().insert(sid.clone(),Session{until:Instant::now()+Duration::from_secs(60),pin:None,token:Some("test".into()),name:"test".into(),user_id:"1".into(),admin:true,movies:Some((Instant::now(),Arc::new(vec![json!({"id":"1"})])))});
        let (cancel,_)=tokio::sync::watch::channel(false);
        background().lock().unwrap().insert(sid.clone(),Job{id:id.clone(),started:Instant::now(),touched:Instant::now(),cancel,result:Some((StatusCode::OK,json!({"all":true,"total":2,"movies":[{"id":"1"},{"id":"2"}]})))});
        let mut h=HeaderMap::new();h.insert(header::COOKIE,format!("filmkvall_session={sid}").parse().unwrap());
        let (_,Json(result))=status(State(a),h,Path(id)).await.unwrap();
        assert_eq!(result["movies"],json!([{"id":"1"}]));assert_eq!(result["total"],1);
        background().lock().unwrap().remove(&sid);
    }

    #[test]
    fn abandoned_jobs_are_cancelled_and_expired() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let mut jobs = HashMap::new();
        jobs.insert("session".into(), Job {id:"id".into(), started:Instant::now(), touched:Instant::now()-Duration::from_secs(121), cancel:tx, result:None});
        prune(&mut jobs);
        assert!(jobs.is_empty());
        assert!(*rx.borrow());
    }
}
