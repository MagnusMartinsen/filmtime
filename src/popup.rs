use super::*;
fn pref_path(a: &App, s: &Session) -> std::path::PathBuf {
    a.data
        .join(format!("description-language-{}.json", s.user_id))
}
pub async fn preference(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let (_, s) = authenticated(&a, &h)?;
    Ok(Json(
        std::fs::read(pref_path(&a, &s))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(json!({"language":"en"})),
    ))
}
pub async fn save_preference(
    State(a): State<App>,
    h: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>> {
    let (_, s) = authenticated(&a, &h)?;
    if ![Some("sv"), Some("en")].contains(&v["language"].as_str()) {
        return Err(Error(StatusCode::BAD_REQUEST, "Ogiltigt språk."));
    }
    let out = json!({"language":v["language"]});
    ai::private_write(&pref_path(&a, &s), &out).map_err(|_| upstream())?;
    Ok(Json(out))
}
async fn metadata(a: &App, s: &Session, key: &str) -> Result<Value> {
    if !key_ok(key) {
        return Err(Error(StatusCode::BAD_REQUEST, "Ogiltigt ID."));
    }
    let path = a
        .data
        .join(format!("popup-plex-{}-{}-{key}.json", a.machine, s.user_id));
    let permitted = s.movies.as_ref().is_some_and(|(at, rows)| {
        at.elapsed() < Duration::from_secs(900) && rows.iter().any(|m| m["id"] == key)
    });
    if permitted {
        if let Some(v) = json_cache::read(&path) {
            if features::now().saturating_sub(v["updated"].as_u64().unwrap_or(0)) < 900 {
                return Ok(v["metadata"].clone());
            }
        }
    }
    let v = value(plexreq(
        a,
        &format!("{}/library/metadata/{key}?includeExtras=1", a.plex),
        s.token.as_deref(),
    ))
    .await?;
    let m = v["MediaContainer"]["Metadata"][0].clone();
    if ![Some("movie"), Some("show")].contains(&m["type"].as_str()) {
        return Err(Error(StatusCode::NOT_FOUND, "Titeln saknas."));
    }
    let _ = ai::private_write(&path, &json!({"updated":features::now(),"metadata":m}));
    Ok(m)
}
fn trailer_part(m: &Value) -> Option<&str> {
    m["Extras"]["Metadata"]
        .as_array()?
        .iter()
        .filter(|x| x["subtype"] == "trailer" || x["extraType"] == 1)
        .flat_map(|x| x["Media"].as_array().into_iter().flatten())
        .flat_map(|x| x["Part"].as_array().into_iter().flatten())
        .filter_map(|x| x["key"].as_str())
        .find(|s| safe_part(s))
}
fn safe_part(s: &str) -> bool {
    (s.starts_with("/library/parts/") || s.starts_with("/services/iva/assets/"))
        && !s.contains("..")
        && !s.contains('\\')
        && !s.contains('\r')
        && !s.contains('\n')
}
pub async fn trailer(
    State(a): State<App>,
    Path(key): Path<String>,
    h: HeaderMap,
) -> Result<Response> {
    let (_, s) = authenticated(&a, &h)?;
    let m = metadata(&a, &s, &key).await?;
    let part = trailer_part(&m).ok_or(Error(StatusCode::NOT_FOUND, "Trailer saknas i Plex."))?;
    let mut req = plexreq(&a, &format!("{}{part}", a.plex), s.token.as_deref())
        .timeout(Duration::from_secs(600));
    if let Some(range) = h.get(header::RANGE) {
        req = req.header(header::RANGE, range)
    }
    let mut r = req.send().await.map_err(|_| upstream())?;
    for _ in 0..3 {
        if !r.status().is_redirection() {
            break;
        }
        let url = r
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| reqwest::Url::parse(v).ok())
            .ok_or_else(upstream)?;
        let host = url.host_str().unwrap_or("");
        if url.scheme() != "https"
            || !(host == "dlza6g8e6iucb.cloudfront.net"
                || host == "internetvideoarchive.net"
                || host.ends_with(".internetvideoarchive.net")
                || host == "internetvideoarchive.com"
                || host.ends_with(".internetvideoarchive.com"))
        {
            return Err(upstream());
        }
        let mut next = a.http.get(url).timeout(Duration::from_secs(600));
        if let Some(range) = h.get(header::RANGE) {
            next = next.header(header::RANGE, range)
        }
        r = next.send().await.map_err(|_| upstream())?;
    }
    if !r.status().is_success() {
        return Err(upstream());
    }
    let mut builder = Response::builder().status(r.status());
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(v) = r.headers().get(&name) {
            builder = builder.header(name, v)
        }
    }
    builder
        .body(axum::body::Body::from_stream(r.bytes_stream()))
        .map_err(|_| upstream())
}
pub async fn details(
    State(a): State<App>,
    Path(key): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Result<Json<Value>> {
    let (_, s) = authenticated(&a, &h)?;
    let cached = s
        .movies
        .as_ref()
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(900))
        .and_then(|(_, rows)| rows.iter().find(|m| m["id"] == key));
    let m = if let Some(row) = cached {
        json!({"type":if row["kind"]=="show"{"show"}else{"movie"},"summary":row["summary"],"Guid":[{"id":format!("tmdb://{}",row["tmdbId"].as_str().unwrap_or(""))}]})
    } else {
        metadata(&a, &s, &key).await?
    };
    let lang = if q.get("language").is_some_and(|s| s == "sv") {
        "sv"
    } else {
        "en"
    };
    let kind = if m["type"] == "show" { "tv" } else { "movie" };
    let id = movie_info::identity(&m, "tmdb://");
    let mut out = json!({"summary":m["summary"],"translated":false,"plexTrailer":cached.is_some()||trailer_part(&m).is_some(),"collectionIds":[],"collectionName":null});
    if let Some(id) = id.filter(|s| key_ok(s)) {
        let existing = read_description(&a, kind, &id, lang);
        let data = if existing["updated"].is_number() {
            if !fresh(&existing) {
                let app = a.clone();
                let kind = kind.to_owned();
                let id = id.clone();
                let lang = lang.to_owned();
                tokio::spawn(async move {
                    fetch_description(&app, &kind, &id, &lang).await;
                });
            }
            (*existing).clone()
        } else {
            fetch_description(&a, kind, &id, lang).await
        };
        if data["overview"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        {
            out["summary"] = data["overview"].clone();
            out["translated"] = json!(true)
        }
        out["videos"] = data["videos"].clone();
        if let Some(collection) = data["collection"]["id"].as_u64() {
            out["collectionName"] = data["collection"]["name"].clone();
            // Resolve collection membership by exact TMDB identity, then intersect with this account in the UI.
            out["collectionIds"] = collection_index(&a)
                .get(collection.to_string())
                .cloned()
                .unwrap_or(json!([]));
        }
    }
    // Never return inaccessible collection identities.
    let allowed = s
        .movies
        .as_ref()
        .map(|(_, rows)| rows.as_slice())
        .unwrap_or(&[]);
    out["collectionIds"] = json!(
        out["collectionIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|id| allowed
                .iter()
                .any(|r| r["kind"] != "show" && r["tmdbId"] == **id))
            .cloned()
            .collect::<Vec<_>>()
    );
    Ok(Json(out))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trailer_paths_are_local_and_selected_from_extras() {
        assert!(!safe_part("https://evil.example/a"));
        assert!(!safe_part("//evil.example/a"));
        assert!(!safe_part("/library/parts/../secret"));
        assert!(safe_part("/services/iva/assets/123/video.mp4?fmt=4"));
        assert_eq!(
            trailer_part(
                &json!({"Extras":{"Metadata":[{"subtype":"interview","Media":[{"Part":[{"key":"/library/parts/1/file.mp4"}]}]}]}})
            ),
            None
        );
    }
}

fn fresh(v: &Value) -> bool {
    features::now().saturating_sub(v["updated"].as_u64().unwrap_or(0)) < 604800
}
fn read_description(a: &App, kind: &str, id: &str, lang: &str) -> Arc<Value> {
    json_cache::read(&a.data.join(format!("popup-{kind}-{id}-{lang}.json")))
        .unwrap_or_else(|| Arc::new(json!({})))
}
async fn fetch_description(a: &App, kind: &str, id: &str, lang: &str) -> Value {
    refresh_description(a,kind,id,lang,false).await
}
pub(crate) async fn refresh_description(a: &App, kind: &str, id: &str, lang: &str, force:bool) -> Value {
    let mut repaired=false;
    let path = a.data.join(format!("popup-{kind}-{id}-{lang}.json"));
    let mut data = (*read_description(a, kind, id, lang)).clone();
    if !force && (fresh(&data)
        || data["retryAfter"]
            .as_u64()
            .is_some_and(|t| t > features::now()))
    {
        return data;
    }
    static LOCKS: std::sync::OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        std::sync::OnceLock::new();
    let key = path.display().to_string();
    let lock = {
        let mut locks = LOCKS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap();
        locks.retain(|_, v| Arc::strong_count(v) > 1);
        locks
            .entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    };
    let _guard = lock.lock().await;
    data = (*read_description(a, kind, id, lang)).clone();
    if force || (!fresh(&data)
        && data["retryAfter"]
            .as_u64()
            .is_none_or(|t| t <= features::now()))
    {
        data["retryAfter"] = json!(features::now() + 60);
        if let Some(c) = installation::source(a, "discovery-source.json")
        {
            if let (Some(url), Some(token)) = (c["url"].as_str(), c["key"].as_str()) {
                if let Ok(r) = a
                    .http
                    .get(format!("{url}/api/v1/{kind}/{id}"))
                    .header("X-Api-Key", token)
                    .query(&[("language", lang)])
                    .send()
                    .await
                {
                    if r.status().is_success() {
                        if let Ok(v) = r.json::<Value>().await {
                            if force && v["overview"].as_str().is_none_or(|s|s.trim().is_empty()) {
                                data["_repairSucceeded"]=json!(false);return data;
                            }
                            data = json!({"updated":features::now(),"overview":v["overview"],"collection":v["collection"],"videos":v["relatedVideos"]});
                            if installation::store_from(a,&c,&path,&data).await.is_err(){return (*read_description(a,kind,id,lang)).clone();}
                            repaired=true;
                        }
                    }
                }
            }
        }
    }
    if !fresh(&data) {
        let _ = ai::private_write(&path, &data);
    }
    if force {data["_repairSucceeded"]=json!(repaired);}
    data
}
fn collection_index(a: &App) -> Value {
    static INDEX: std::sync::OnceLock<Mutex<Option<(Instant, Value)>>> = std::sync::OnceLock::new();
    let mut cache = INDEX.get_or_init(|| Mutex::new(None)).lock().unwrap();
    if let Some((at, v)) = &*cache {
        if at.elapsed() < Duration::from_secs(900) {
            return v.clone();
        }
    }
    let mut index = json!({});
    if let Some(r) = std::fs::read(a.data.join("radarr-metadata.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    {
        for m in r["movies"].as_array().into_iter().flatten() {
            if let (Some(c), Some(id)) = (m["collection"]["tmdbId"].as_u64(), m["tmdbId"].as_u64())
            {
                let k = c.to_string();
                if index.get(&k).is_none() {
                    index[&k] = json!([])
                }
                index[&k]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(id.to_string()));
            }
        }
    }
    *cache = Some((Instant::now(), index.clone()));
    index
}
pub async fn descriptions(
    State(a): State<App>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Result<Json<Value>> {
    let (_, s) = authenticated(&a, &h)?;
    let lang = if q.get("language").is_some_and(|s| s == "sv") {
        "sv"
    } else {
        "en"
    };
    let (_, rows) = s
        .movies
        .as_ref()
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(900))
        .ok_or(Error(StatusCode::CONFLICT, "Uppdatera biblioteket först."))?;
    let rows = rows.clone();
    let lang = lang.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut plots = json!({});
        for m in rows.iter() {
            if let Some(id) = m["tmdbId"].as_str().filter(|s| key_ok(s)) {
                let d = read_description(
                    &a,
                    if m["kind"] == "show" { "tv" } else { "movie" },
                    id,
                    &lang,
                );
                if let Some(text) = d["overview"].as_str().filter(|s| !s.is_empty()) {
                    plots[m["id"].as_str().unwrap_or("")] = json!(text);
                }
            }
        }
        Ok(Json(json!({"plots":plots})))
    })
    .await
    .map_err(|_| upstream())?
}
pub fn warm(a: App, rows: &[Value]) {
    static JOB: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    let Ok(permit) = JOB
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
        .try_acquire_owned()
    else {
        return;
    };
    let keys: Vec<(String, String)> = rows
        .iter()
        .filter_map(|m| {
            m["tmdbId"].as_str().filter(|s| key_ok(s)).map(|id| {
                (
                    if m["kind"] == "show" { "tv" } else { "movie" }.to_owned(),
                    id.to_owned(),
                )
            })
        })
        .collect();
    tokio::spawn(async move {
        let _permit = permit;
        let mut pending = Vec::new();
        let mut cached = 0;
        let mut missing = 0;
        let total = keys.len() * 2;
        for (kind, id) in keys {
            for lang in ["sv", "en"] {
                let d = read_description(&a, &kind, &id, lang);
                if fresh(&d) {
                    cached += 1;
                    if d["overview"].as_str().is_none_or(|s| s.is_empty()) {
                        missing += 1
                    }
                } else {
                    pending.push((kind.clone(), id.clone(), lang));
                }
            }
        }
        let mut failed = 0;
        let path = a.data.join("description-cache-status.json");
        let save = |cached, failed, missing, running| {
            let _ = ai::private_write(
                &path,
                &json!({"total":total,"cached":cached,"failed":failed,"missing":missing,"running":running,"updated":features::now()}),
            );
        };
        save(cached, failed, missing, true);
        for chunk in pending.chunks(4) {
            let mut jobs = tokio::task::JoinSet::new();
            for (kind, id, lang) in chunk {
                let app = a.clone();
                let kind = kind.clone();
                let id = id.clone();
                let lang = *lang;
                jobs.spawn(async move { fetch_description(&app, &kind, &id, lang).await });
            }
            while let Some(v) = jobs.join_next().await {
                if let Ok(v) = v {
                    if fresh(&v) {
                        cached += 1;
                        if v["overview"].as_str().is_none_or(|s| s.is_empty()) {
                            missing += 1
                        }
                    } else {
                        failed += 1
                    }
                } else {
                    failed += 1
                }
            }
            save(cached, failed, missing, true);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        save(cached, failed, missing, false);
    });
}

#[cfg(test)] mod repair_tests {
 use super::*;
 #[tokio::test] async fn unavailable_source_preserves_good_cache_and_reports_failure(){
  let mut a=crate::tests::app();let dir=std::env::temp_dir().join(Uuid::new_v4().to_string());std::fs::create_dir(&dir).unwrap();Arc::get_mut(&mut a).unwrap().data=dir.clone();
  let path=dir.join("popup-movie-1-en.json");let old=json!({"updated":features::now(),"overview":"Existing description"});ai::private_write(&path,&old).unwrap();
  let result=refresh_description(&a,"movie","1","en",true).await;
  assert_eq!(result["_repairSucceeded"],false);assert_eq!(result["overview"],old["overview"]);
  assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap(),old);
  std::fs::remove_dir_all(dir).unwrap();
 }
}
