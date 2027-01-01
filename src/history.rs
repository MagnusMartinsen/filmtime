use super::*;

fn history_error() -> Error {
    Error(
        StatusCode::BAD_GATEWAY,
        "Historiken kunde inte uppdateras från Tautulli. Tidigare cache behålls.",
    )
}
fn numeric(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(0.0)
}
fn identifier(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
        .unwrap_or_default()
}
fn id(v: &Value) -> Option<String> {
    let s = identifier(v);
    if key_ok(&s) { Some(s) } else { None }
}
async fn api(a: &App, c: &Value, cmd: &str, extra: &[(&str, String)]) -> Result<Value> {
    let url = c["url"].as_str().ok_or_else(history_error)?;
    let key = c["key"].as_str().ok_or_else(history_error)?;
    let v: Value = a
        .http
        .get(format!("{}/api/v2", url.trim_end_matches('/')))
        .header("X-Api-Key", key)
        .query(&[("cmd", cmd)])
        .query(extra)
        .send()
        .await
        .map_err(|_| history_error())?
        .error_for_status()
        .map_err(|_| history_error())?
        .json()
        .await
        .map_err(|_| history_error())?;
    if v["response"]["result"] != "success" {
        return Err(history_error());
    }
    Ok(v["response"]["data"].clone())
}
fn account(u: &Value) -> Value {
    json!({"name":u["friendly_name"].as_str().filter(|s|!s.is_empty()).or(u["username"].as_str()).unwrap_or("Plex-konto"),"active":numeric(&u["is_active"])==1.0,"archived":numeric(&u["is_archived"])==1.0,"keepsHistory":numeric(&u["keep_history"])==1.0,"movies":{},"events":0})
}
fn merge(accounts: &mut Value, row: &Value, live: bool) {
    if row["media_type"] != "movie" {
        return;
    }
    let (Some(uid), Some(key)) = (id(&row["user_id"]), id(&row["rating_key"])) else {
        return;
    };
    // Tautulli's user 0 is an unidentified local user, never a Plex account.
    if uid == "0" {
        return;
    }
    if accounts.get(&uid).is_none() {
        accounts[&uid] = json!({"name":row["friendly_name"].as_str().unwrap_or("Tidigare Plex-konto"),"active":false,"archived":true,"keepsHistory":true,"movies":{},"events":0});
    }
    let complete = numeric(&row["watched_status"]) >= 1.0;
    let percent = numeric(&row["percent_complete"]).clamp(0.0, 100.0);
    let timestamp = numeric(&row["date"])
        .max(numeric(&row["stopped"]))
        .max(numeric(&row["started"])) as u64;
    let state = if live {
        match row["state"].as_str() {
            Some("paused") => "paused",
            _ => "playing",
        }
    } else if complete {
        "completed"
    } else {
        "started"
    };
    let movies = accounts[&uid]["movies"].as_object_mut().unwrap();
    let previous = movies.get(&key).cloned().unwrap_or(Value::Null);
    if live || timestamp >= previous["lastPlayedAt"].as_u64().unwrap_or(0) {
        let entry = json!({"status":state,"percentComplete":percent,"lastPlayedAt":timestamp,"everCompleted":complete || previous["everCompleted"]==true,"active":live,"viewOffset":if live{numeric(&row["view_offset"]) as u64}else{0},"source":"tautulli"});
        movies.insert(key, entry);
    } else if complete {
        movies.get_mut(&key).unwrap()["everCompleted"] = json!(true);
    }
    if !live {
        accounts[&uid]["events"] = json!(accounts[&uid]["events"].as_u64().unwrap_or(0) + 1);
    }
}
async fn sync(a: &App) -> Result<()> {
    let _guard = a.history_sync.lock().await;
    let c = installation::source(a, "history-source.json").ok_or_else(history_error)?;
    if c["machine"] != a.machine {
        return Err(history_error());
    }
    let users = api(a, &c, "get_users", &[]).await?;
    let mut accounts = json!({});
    for u in users.as_array().ok_or_else(history_error)? {
        if let Some(uid) = id(&u["user_id"]) {
            if uid != "0" {
                accounts[uid] = account(u);
            }
        }
    }
    let mut start = 0usize;
    let mut dedup = std::collections::HashSet::new();
    let mut unassigned = 0usize;
    loop {
        let page = api(
            a,
            &c,
            "get_history",
            &[
                ("media_type", "movie".into()),
                ("length", "500".into()),
                ("start", start.to_string()),
                ("grouping", "0".into()),
                ("include_activity", "0".into()),
                ("order_column", "date".into()),
                ("order_dir", "desc".into()),
            ],
        )
        .await?;
        let rows = page["data"].as_array().ok_or_else(history_error)?;
        let total = page["recordsFiltered"].as_u64().ok_or_else(history_error)? as usize;
        if rows.is_empty() && start < total {
            return Err(history_error());
        }
        for row in rows {
            let rid = identifier(&row["row_id"]);
            if !rid.is_empty() && !dedup.insert(rid) {
                continue;
            }
            if identifier(&row["user_id"]) == "0" {
                unassigned += 1;
            }
            merge(&mut accounts, row, false);
        }
        start += rows.len();
        if start >= total {
            break;
        }
        if start >= 200000 {
            return Err(history_error());
        }
    }
    let activity = api(a, &c, "get_activity", &[]).await?;
    for row in activity["sessions"].as_array().ok_or_else(history_error)? {
        merge(&mut accounts, row, true);
    }
    let cache = json!({"machine":a.machine,"updated":features::now(),"accounts":accounts,"fetchedEvents":start,"unassignedEvents":unassigned,"source":"tautulli","scope":"available_history","error":Value::Null});
    installation::store_from(a,&c,&a.data.join("history.json"), &cache).await?;
    *a.history.lock().unwrap() = cache;
    Ok(())
}
async fn checked_sync(a: &App) -> Result<()> {
    let r = sync(a).await;
    if let Err(e) = &r {
        let mut h = a.history.lock().unwrap();
        if !h.is_object() {
            *h = json!({});
        }
        h["error"] = json!(e.1);
        h["attemptedAt"] = json!(features::now());
        eprintln!("Tautulli history sync failed; retaining previous cache");
    }
    r
}
pub fn start(a: App) {
    if let Ok(bytes) = std::fs::read(a.data.join("history.json")) {
        if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
            if v["machine"] == a.machine {
                *a.history.lock().unwrap() = v;
            }
        }
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        loop {
            if installation::source(&a, "history-source.json").is_some() { let _ = checked_sync(&a).await; }
            tokio::time::sleep(installation::interval(&a,"history_seconds")).await;
        }
    });
}
pub async fn manual_sync(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    features::admin(&a, &h)?;
    if a.history_sync.try_lock().is_err() {
        return Err(Error(
            StatusCode::CONFLICT,
            "Historiken synkas redan. Försök igen om en stund.",
        ));
    }
    checked_sync(&a).await?;
    Ok(Json(summary(&a)))
}
pub fn summary(a: &App) -> Value {
    let h = a.history.lock().unwrap();
    let mut accounts = Vec::new();
    if h["machine"] == a.machine {
        for (uid, u) in h["accounts"].as_object().into_iter().flatten() {
            let rows: Vec<_> = u["movies"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, m)| m)
                .collect();
            accounts.push(json!({"id":uid,"name":u["name"],"active":u["active"],"archived":u["archived"],"keepsHistory":u["keepsHistory"],"films":rows.len(),"completed":rows.iter().filter(|m|m["everCompleted"]==true).count(),"started":rows.iter().filter(|m|m["status"]!="completed").count(),"events":u["events"]}));
        }
    }
    accounts.sort_by_key(|u| u["name"].as_str().unwrap_or("").to_lowercase());
    json!({"configured":installation::source(&a, "history-source.json").is_some(),"updated":h["updated"],"error":h["error"],"accounts":accounts,"events":h["fetchedEvents"],"unassignedEvents":h["unassignedEvents"],"scope":"available_history"})
}
pub fn decorate(a: &App, s: &Session, rows: &[Value]) -> Vec<Value> {
    let h = a.history.lock().unwrap();
    rows.iter()
        .map(|m| {
            let mut m = m.clone();
            if m["kind"] == "show" {
                return m;
            }
            let key = identifier(&m["id"]);
            let state = if h["machine"] == a.machine {
                &h["accounts"][&s.user_id]["movies"][&key]
            } else {
                &Value::Null
            };
            m["history"] = if state.is_object() {
                let mut state = state.clone();
                state["updated"] = h["updated"].clone();
                state["stale"] = json!(
                    features::now().saturating_sub(h["updated"].as_u64().unwrap_or(0)) > 600
                        || h["error"].is_string()
                );
                state
            } else {
                json!({"status":"unknown","source":"tautulli"})
            };
            m
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn per_account_history_is_private_and_missing_is_unknown() {
        let a = crate::tests::app();
        let mut accounts = json!({});
        merge(
            &mut accounts,
            &json!({"user_id":1,"rating_key":42,"media_type":"movie","watched_status":1,"date":100,"percent_complete":98}),
            false,
        );
        merge(
            &mut accounts,
            &json!({"user_id":1,"rating_key":42,"media_type":"movie","watched_status":0,"date":90,"percent_complete":20}),
            false,
        );
        merge(
            &mut accounts,
            &json!({"user_id":2,"rating_key":42,"media_type":"movie","watched_status":0.5,"date":200,"percent_complete":50}),
            false,
        );
        *a.history.lock().unwrap() =
            json!({"machine":"test","updated":features::now(),"accounts":accounts});
        let mut s = Session {
            until: Instant::now(),
            pin: None,
            token: None,
            name: "A".into(),
            user_id: "1".into(),
            admin: false,
            movies: None,
        };
        let rows = vec![
            json!({"id":"42","watched":false}),
            json!({"id":"43","watched":false}),
        ];
        let m = decorate(&a, &s, &rows);
        assert_eq!(m[0]["history"]["status"], "completed");
        assert_eq!(m[0]["watched"], false);
        assert_eq!(m[1]["history"]["status"], "unknown");
        s.user_id = "2".into();
        let m = decorate(&a, &s, &rows);
        assert_eq!(m[0]["history"]["status"], "started");
        assert_eq!(m[0]["history"]["everCompleted"], false);
        s.user_id = "3".into();
        assert_eq!(decorate(&a, &s, &rows)[0]["history"]["status"], "unknown");
    }
    #[test]
    fn live_progress_and_previous_completion_are_kept_separate() {
        let mut a = json!({});
        merge(
            &mut a,
            &json!({"user_id":"1","rating_key":"2","media_type":"movie","date":10,"watched_status":1}),
            false,
        );
        merge(
            &mut a,
            &json!({"user_id":"1","rating_key":"2","media_type":"movie","state":"paused","percent_complete":"23","view_offset":"1000"}),
            true,
        );
        assert_eq!(a["1"]["movies"]["2"]["everCompleted"], true);
        assert_eq!(a["1"]["movies"]["2"]["status"], "paused");
        assert_eq!(a["1"]["movies"]["2"]["viewOffset"], 1000);
        merge(
            &mut a,
            &json!({"user_id":0,"rating_key":5,"media_type":"movie"}),
            false,
        );
        assert!(a.get("0").is_none());
    }
    #[tokio::test]
    async fn sync_pages_all_accounts_and_preserves_cache_on_failure() {
        let pages = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = pages.clone();
        let mock=Router::new().route("/api/v2",get(move |h:HeaderMap,Query(q):Query<HashMap<String,String>>|{let calls=calls.clone();async move {
            assert_eq!(h.get("X-Api-Key").unwrap(),"test-history-key");
            let data=match q.get("cmd").map(String::as_str){
                Some("get_users")=>json!([{"user_id":1,"friendly_name":"A","is_active":1,"keep_history":1},{"user_id":2,"friendly_name":"B","is_active":1,"keep_history":1},{"user_id":3,"friendly_name":"C","is_active":1,"keep_history":1}]),
                Some("get_history")=>{calls.fetch_add(1,std::sync::atomic::Ordering::SeqCst);let start=q["start"].parse::<usize>().unwrap();json!({"recordsFiltered":2,"recordsTotal":900,"data":[{"row_id":start+1,"user_id":start+1,"rating_key":42,"media_type":"movie","watched_status":if start==0{1}else{0},"date":100,"percent_complete":if start==0{99}else{20}}]})},
                Some("get_activity")=>json!({"sessions":[]}),_=>panic!("unexpected command")};
            Json(json!({"response":{"result":"success","data":data}}))
        }}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
        let mut a = crate::tests::app();
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        Arc::get_mut(&mut a).unwrap().data = dir.clone();
        ai::private_write(
            &dir.join("history-source.json"),
            &json!({"url":format!("http://{address}"),"key":"test-history-key","machine":"test"}),
        )
        .unwrap();
        checked_sync(&a).await.unwrap();
        assert_eq!(pages.load(std::sync::atomic::Ordering::SeqCst), 2);
        let before = a.history.lock().unwrap().clone();
        assert_eq!(before["accounts"].as_object().unwrap().len(), 3);
        assert_eq!(before["fetchedEvents"], 2);
        assert_eq!(before["accounts"]["3"]["events"], 0);
        server.abort();
        let _ = server.await;
        assert!(checked_sync(&a).await.is_err());
        let after = a.history.lock().unwrap().clone();
        assert_eq!(after["accounts"], before["accounts"]);
        assert!(after["error"].is_string());
        let disk: Value =
            serde_json::from_slice(&std::fs::read(dir.join("history.json")).unwrap()).unwrap();
        assert_eq!(disk["accounts"], before["accounts"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
