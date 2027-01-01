use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use tower::ServiceExt;

#[tokio::test]
async fn marking_seen_uses_only_requesting_users_token_and_verifies_plex() {
    let changed = Arc::new(AtomicBool::new(false));
    let mock = Router::new().fallback({
        let changed = changed.clone();
        move |request: Request| {
            let changed = changed.clone();
            async move {
                assert_eq!(request.headers().get("X-Plex-Token").unwrap(), "alice-token");
                match request.uri().path() {
                    "/library/metadata/42" => Json(json!({"MediaContainer":{"Metadata":[{"ratingKey":"42","type":"movie","viewCount":if changed.load(Ordering::SeqCst){1}else{0}}]}})).into_response(),
                    "/:/scrobble" => {
                        assert!(request.uri().query().unwrap().contains("key=42"));
                        changed.store(true,Ordering::SeqCst);
                        StatusCode::OK.into_response()
                    },
                    _ => panic!("unexpected Plex endpoint"),
                }
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let a = Arc::new(Config {
        http: reqwest::Client::new(),
        plex: format!("http://{addr}"),
        machine: "test".into(),
        client: "test".into(),
        hosts: vec!["filmkvall.vb".into()],
        sessions: Mutex::new(HashMap::new()),
        logins: Mutex::new(Vec::new()),
        settings: Mutex::new(features::Settings {
            approval: false,
            ..Default::default()
        }),
        settings_write: tokio::sync::Mutex::new(()),
        data: std::env::temp_dir(),
        ai_slots: tokio::sync::Semaphore::new(2),
        history: Mutex::new(Value::Null),
        history_sync: tokio::sync::Mutex::new(()),
        library_sync: tokio::sync::Mutex::new(()),
    });
    for (id, token) in [("alice", "alice-token"), ("bob", "bob-token")] {
        a.sessions.lock().unwrap().insert(
            id.into(),
            Session {
                until: Instant::now() + Duration::from_secs(60),
                pin: None,
                token: Some(token.into()),
                name: id.into(),
                user_id: id.into(),
                admin: false,
                movies: Some((
                    Instant::now(),
                    Arc::new(vec![json!({"id":"42","watched":false})]),
                )),
            },
        );
    }
    let response = router(a.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/movies/42/watched")
                .header("host", "filmkvall.vb")
                .header("origin", "http://filmkvall.vb")
                .header("x-filmkvall", "1")
                .header("cookie", "filmkvall_session=alice")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"watched":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(changed.load(Ordering::SeqCst));
    let sessions = a.sessions.lock().unwrap();
    assert_eq!(
        sessions["alice"].movies.as_ref().unwrap().1[0]["watched"],
        true
    );
    assert_eq!(
        sessions["bob"].movies.as_ref().unwrap().1[0]["watched"],
        false
    );
    server.abort();
}

#[test]
fn plex_pin_origin_and_callback_match_the_validated_app_origin() {
    let a = Arc::new(Config {
        http: reqwest::Client::new(),
        plex: "http://localhost".into(),
        machine: "test".into(),
        client: "client-test".into(),
        hosts: vec![],
        sessions: Mutex::new(HashMap::new()),
        logins: Mutex::new(Vec::new()),
        settings: Mutex::new(features::Settings {
            approval: false,
            ..Default::default()
        }),
        settings_write: tokio::sync::Mutex::new(()),
        data: std::env::temp_dir(),
        ai_slots: tokio::sync::Semaphore::new(2),
        history: Mutex::new(Value::Null),
        history_sync: tokio::sync::Mutex::new(()),
        library_sync: tokio::sync::Mutex::new(()),
    });
    for origin in [
        "http://filmkvall.vb",
        "http://192.0.2.22:8110",
        "https://filmkvall.vb",
    ] {
        let req = pin_request(&a, origin).build().unwrap();
        assert_eq!(req.headers()["Origin"], origin);
        assert_eq!(req.headers()["X-Plex-Product"], "Filmkvall");
        assert!(
            req.url()
                .query_pairs()
                .any(|(k, v)| k == "strong" && v == "true")
        );
        let url = auth_url("client-test", "opaque+code", origin);
        let decoded =
            reqwest::Url::parse(&format!("https://localhost/{}", url.fragment().unwrap())).unwrap();
        let params: HashMap<_, _> = decoded.query_pairs().into_owned().collect();
        assert_eq!(params["forwardUrl"], format!("{origin}/auth/complete"));
        assert_eq!(params["context[device][product]"], "Filmkvall");
        assert_eq!(params["clientID"], "client-test");
        assert_eq!(params["code"], "opaque+code");
    }
}

#[tokio::test]
async fn ai_never_returns_a_movie_outside_the_requesting_users_candidates() {
    let mock=Router::new().route("/api/chat",post(|Json(body):Json<Value>|async move{if body["messages"][0]["content"].as_str().unwrap_or("").starts_with("Översätt") {return Json(json!({"message":{"content":"{\"sv\":\"En bra film\",\"en\":\"A good movie\"}"}}));}let user:Value=serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();assert_eq!(user["candidates"][0]["cast"][0],"Tom Hanks");assert_eq!(user["candidates"][0]["writers"][0],"Eric Roth");assert_eq!(user["candidates"][0]["summary"],"Complete plot text");Json(json!({"message":{"content":"{\"ids\":[\"999\",\"43\",\"44\",\"42\"],\"reason\":\"Ett fint val\"}"}}))}));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let a = crate::tests::app();
    {
        let mut c = a.settings.lock().unwrap();
        c.endpoint = format!("http://{addr}");
        c.model = "test".into();
    }
    a.sessions.lock().unwrap().insert(
        "ai-user".into(),
        Session {
            until: Instant::now() + Duration::from_secs(60),
            pin: None,
            token: Some("private".into()),
            name: "A".into(),
            user_id: "123".into(),
            admin: false,
            movies: Some((
                Instant::now(),
                Arc::new(vec![json!({"id":"42","title":"Allowed","watched":false,"minutes":90,"year":2021,"cast":["Tom Hanks"],"directors":["Robert Zemeckis"],"writers":["Eric Roth"],"summary":"Complete plot text"}), json!({"id":"43","title":"Too old","watched":false,"minutes":90,"year":1990}),json!({"id":"44","title":"Too new","watched":false,"minutes":90,"year":2025})]),
            )),
        },
    );
    let response = router(a)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/recommend")
                .header("host", "filmkvall.vb")
                .header("origin", "http://filmkvall.vb")
                .header("x-filmkvall", "1")
                .header("cookie", "filmkvall_session=ai-user")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"prompt":"En bra film","max_minutes":100,"watched":false,"min_year":2000,"max_year":2022,"answers":["1","2","3","4","5"]}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["movies"].as_array().unwrap().len(), 1);
    assert_eq!(v["movies"][0]["id"], "42");
    server.abort();
}

#[tokio::test]
async fn ai_defaults_to_six_respects_count_and_all_uses_full_user_catalog() {
    let mock=Router::new().route("/api/chat",post(|Json(body):Json<Value>|async move {
  let system=body["messages"][0]["content"].as_str().unwrap_or("");
  let answer=if system.contains("strikt metadatafilter") {json!({"where":[{"field":"cast","op":"contains","values":["Tom Hanks"]}]})}
  else if system.starts_with("Översätt") {json!({"sv":"Bra filmer","en":"Good movies"})}
  else {json!({"ids":(0..20).map(|id|id.to_string()).collect::<Vec<_>>(),"reason":"Förslag"})};
  Json(json!({"message":{"content":answer.to_string()}}))
 }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let a = crate::tests::app();
    {
        let mut c = a.settings.lock().unwrap();
        c.endpoint = format!("http://{addr}");
        c.model = "test".into();
    }
    a.sessions.lock().unwrap().insert("count-user".into(),Session{until:Instant::now()+Duration::from_secs(60),pin:None,token:Some("private".into()),name:"A".into(),user_id:"123".into(),admin:false,movies:Some((Instant::now(),(0..400).map(|id|json!({"id":id.to_string(),"title":"Film","cast":["Tom Hanks"],"year":2000,"watched":false})).collect::<Vec<_>>().into()))});
    Arc::make_mut(
        &mut a
            .sessions
            .lock()
            .unwrap()
            .get_mut("count-user")
            .unwrap()
            .movies
            .as_mut()
            .unwrap()
            .1,
    )
    .push(json!({"id":"tv1","kind":"show","title":"Series","cast":["Tom Hanks"]}));
    for (body, expected) in [
        (json!({"prompt":"Bra filmer"}), 6),
        (json!({"prompt":"Bra filmer","count":12}), 12),
        (json!({"prompt":"Visa alla filmer med Tom Hanks"}), 400),
        (
            json!({"prompt":"Visa alla serier med Tom Hanks","kind":"show"}),
            1,
        ),
    ] {
        let response = router(a.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/recommend")
                    .header("host", "filmkvall.vb")
                    .header("origin", "http://filmkvall.vb")
                    .header("x-filmkvall", "1")
                    .header("cookie", "filmkvall_session=count-user")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(result["movies"].as_array().unwrap().len(), expected);
    }
    server.abort();
}

#[test]
fn series_watch_state_counts_available_episodes() {
    let partial = movie(
        &json!({"type":"show","ratingKey":"55","leafCount":10,"viewedLeafCount":3,"childCount":2}),
        "TV",
    );
    assert_eq!(partial["kind"], "show");
    assert_eq!(partial["watched"], false);
    assert_eq!(partial["progress"], 3);
    assert_eq!(partial["seasons"], 2);
    let seen = movie(
        &json!({"type":"show","leafCount":10,"viewedLeafCount":10}),
        "TV",
    );
    assert_eq!(seen["watched"], true);
    assert_eq!(seen["progress"], 0);
}

#[test]
fn poster_cache_revalidates_and_unchanged_response_has_no_body() {
    let h = HeaderMap::new();
    let r = poster_response(&h, "image/jpeg", b"image-one");
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        r.headers()[header::CACHE_CONTROL],
        "private, max-age=0, must-revalidate"
    );
    let mut h = HeaderMap::new();
    h.insert(header::IF_NONE_MATCH, r.headers()[header::ETAG].clone());
    assert_eq!(
        poster_response(&h, "image/jpeg", b"image-one").status(),
        StatusCode::NOT_MODIFIED
    );
    assert_eq!(
        poster_response(&h, "image/jpeg", b"image-two").status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn cloud_capable_route_limits_wire_metadata_for_movies_and_series() {
    let mock=Router::new().route("/chat/completions",post(|Json(body):Json<Value>|async move {
        let system=body["messages"][0]["content"].as_str().unwrap_or("");
        let answer=if system.starts_with("Översätt") {json!({"sv":"Bra förslag","en":"Good suggestions"})} else {
            let task:Value=serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
            let rows=task["candidates"].as_array().unwrap();assert_eq!(rows.len(),60);
            let kind=&rows[0]["kind"];
            for m in rows {
                assert_eq!(&m["kind"],kind);
                for field in ["watched","progress","episodesWatched","token","path","searchTranslations","_searchText"] {assert!(m.get(field).is_none(),"{field}");}
            }
            json!({"ids":["forbidden-id",rows[0]["id"]],"reason":"A suitable choice"})
        };
        Json(json!({"choices":[{"message":{"content":answer.to_string()}}]}))
    }));
    let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();
    let server=tokio::spawn(async move {axum::serve(listener,mock).await.unwrap()});
    let a=crate::tests::app();
    {let mut c=a.settings.lock().unwrap();c.provider="openai".into();c.endpoint=format!("http://{addr}");c.model="mock".into();c.fallback=true;c.secondary=Some(crate::ai_profiles::Profile{provider:"claude".into(),endpoint:String::new(),model:"mock".into(),context_tokens:64000});}
    let rows=(0..120).map(|id|json!({"id":id.to_string(),"kind":if id<60{"movie"}else{"show"},"title":"Example","summary":"Complete synopsis","watched":false,"progress":999,"token":"private","path":"private"})).collect();
    let sid=Uuid::new_v4().to_string();a.sessions.lock().unwrap().insert(sid.clone(),Session{until:Instant::now()+Duration::from_secs(60),pin:None,token:Some("test".into()),name:"test".into(),user_id:"123".into(),admin:true,movies:Some((Instant::now(),Arc::new(rows)))});
    for kind in ["movie","show"] {
        let mut h=HeaderMap::new();h.insert(header::COOKIE,format!("filmkvall_session={sid}").parse().unwrap());
        let input=serde_json::from_value(json!({"prompt":"Good suggestions","kind":kind,"count":6})).unwrap();
        let Json(result)=features::recommend(State(a.clone()),h,Json(input)).await.unwrap();
        assert_eq!(result["movies"].as_array().unwrap().len(),1);assert_eq!(result["movies"][0]["kind"],kind);
    }
    server.abort();
}
