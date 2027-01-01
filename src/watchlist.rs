use super::*;
const DISCOVER: &str = "https://discover.provider.plex.tv";
fn plex_id(m: &Value) -> Option<&str> {
    let prefix = match m["type"].as_str()? {
        "movie" => "plex://movie/",
        "show" => "plex://show/",
        _ => return None,
    };
    m["guid"]
        .as_str()?
        .strip_prefix(prefix)
        .filter(|s| s.len() == 24 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}
fn added(v: &Value) -> bool {
    let s = &v["MediaContainer"]["UserState"];
    let s = if s.is_array() { &s[0] } else { s };
    s["watchlistedAt"].as_u64().is_some_and(|n| n > 0)
}
async fn account_token(a: &App, sid: &str, s: &Session) -> Result<String> {
    let saved = std::fs::read(a.data.join("sessions").join(format!("{sid}.json")))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let token = saved
        .as_ref()
        .and_then(|v| v["accountToken"].as_str())
        .or(s.token.as_deref())
        .ok_or_else(unauth)?;
    let r = plexreq(a, "https://plex.tv/api/v2/user", Some(token))
        .send()
        .await
        .map_err(|_| upstream())?;
    if !r.status().is_success() {
        return Err(Error(
            StatusCode::CONFLICT,
            "Logga ut och in med Plex igen för att ansluta din Watchlist.",
        ));
    }
    let v = r.json::<Value>().await.map_err(|_| upstream())?;
    if v["id"].as_u64().map(|n| n.to_string()).as_deref() != Some(s.user_id.as_str()) {
        return Err(Error(
            StatusCode::CONFLICT,
            "Logga in med ditt eget Plex-konto för att ansluta din Watchlist.",
        ));
    }
    Ok(token.to_owned())
}
async fn resolve(a: &App, h: &HeaderMap, key: &str) -> Result<(String, String)> {
    let (sid, s) = authenticated(a, h)?;
    if !key_ok(key) {
        return Err(Error(StatusCode::BAD_REQUEST, "Ogiltigt ID."));
    }
    let m = value(plexreq(
        a,
        &format!("{}/library/metadata/{key}", a.plex),
        s.token.as_deref(),
    ))
    .await?;
    let id = plex_id(&m["MediaContainer"]["Metadata"][0])
        .ok_or(Error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Titeln saknar Plex-matchning för Watchlist.",
        ))?
        .to_owned();
    let token = account_token(a, &sid, &s).await?;
    Ok((id, token))
}
async fn state(a: &App, id: &str, token: &str) -> Result<bool> {
    let r = plexreq(
        a,
        &format!("{DISCOVER}/library/metadata/{id}/userState"),
        Some(token),
    )
    .send()
    .await
    .map_err(|_| upstream())?;
    if !r.status().is_success() {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "Din Plex-Watchlist kunde inte läsas. Försök igen.",
        ));
    }
    let v = r.json::<Value>().await.map_err(|_| upstream())?;
    if v["MediaContainer"]["UserState"].is_null() {
        return Err(upstream());
    }
    Ok(added(&v))
}
pub async fn get_state(
    State(a): State<App>,
    Path(key): Path<String>,
    h: HeaderMap,
) -> Result<Json<Value>> {
    let (id, token) = resolve(&a, &h, &key).await?;
    Ok(Json(json!({"added":state(&a,&id,&token).await?})))
}
async fn change(a: &App, id: &str, token: &str, base: &str, action: &str) -> Result<()> {
    let r = a
        .http
        .put(format!("{base}/actions/{action}"))
        .header("X-Plex-Token", token)
        .header("X-Plex-Client-Identifier", &a.client)
        .header("X-Plex-Product", "Filmtime")
        .header("Accept", "application/json")
        .query(&[("ratingKey", id)])
        .send()
        .await
        .map_err(|_| upstream())?;
    if !r.status().is_success() {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "Plex kunde inte uppdatera din Watchlist. Försök igen.",
        ));
    }
    Ok(())
}
pub async fn add(
    State(a): State<App>,
    Path(key): Path<String>,
    h: HeaderMap,
) -> Result<Json<Value>> {
    let (id, token) = resolve(&a, &h, &key).await?;
    // Serialize refreshes of the same user's title, including clicks from multiple tabs.
    static LOCKS: std::sync::OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        std::sync::OnceLock::new();
    let (_, session) = authenticated(&a, &h)?;
    let lock = LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .entry(format!("{}:{id}", session.user_id))
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone();
    let _guard = lock.lock().await;
    let existed = state(&a, &id, &token).await?;
    refresh(&a, &id, &token, DISCOVER, existed).await?;
    if !state(&a, &id, &token).await? {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "Plex har ännu inte bekräftat tillägget. Försök igen om en stund.",
        ));
    }
    Ok(Json(json!({"added":true,"refreshed":existed})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_plex_identity_and_watchlist_state() {
        assert_eq!(
            plex_id(&json!({"type":"movie","guid":"plex://movie/5d77682d103a2d001f565c58"})),
            Some("5d77682d103a2d001f565c58")
        );
        assert!(
            plex_id(&json!({"type":"show","guid":"plex://movie/5d77682d103a2d001f565c58"}))
                .is_none()
        );
        assert!(plex_id(&json!({"type":"movie","guid":"imdb://tt1234"})).is_none());
        assert!(added(
            &json!({"MediaContainer":{"UserState":[{"watchlistedAt":100}]}})
        ));
        assert!(added(
            &json!({"MediaContainer":{"UserState":{"watchlistedAt":100}}})
        ));
        assert!(!added(
            &json!({"MediaContainer":{"UserState":[{"viewCount":1}]}})
        ));
    }
}

async fn refresh(a: &App, id: &str, token: &str, base: &str, existed: bool) -> Result<()> {
    if existed {
        change(a, id, token, base, "removeFromWatchlist").await?;
    }
    if change(a, id, token, base, "addToWatchlist").await.is_err() {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if change(a, id, token, base, "addToWatchlist").await.is_err() {
            return Err(Error(
                StatusCode::BAD_GATEWAY,
                if existed {
                    "Titeln kunde inte läggas tillbaka i Watchlist. Tryck igen för att återställa den."
                } else {
                    "Titeln kunde inte läggas till i Watchlist. Försök igen."
                },
            ));
        }
    }
    Ok(())
}
#[cfg(test)]
mod refresh_tests {
    use super::*;
    #[tokio::test]
    async fn refresh_order_retry_and_account_token() {
        for (existed, fail_at, expected, success) in [
            (false, 0, vec!["addToWatchlist"], true),
            (true, 0, vec!["removeFromWatchlist", "addToWatchlist"], true),
            (
                true,
                2,
                vec!["removeFromWatchlist", "addToWatchlist", "addToWatchlist"],
                true,
            ),
            (true, 1, vec!["removeFromWatchlist"], false),
        ] {
            let calls = Arc::new(Mutex::new(Vec::<String>::new()));
            let record = calls.clone();
            let app = Router::new().route(
                "/actions/{action}",
                axum::routing::put(
                    move |Path(action): Path<String>,
                          h: HeaderMap,
                          Query(q): Query<HashMap<String, String>>| {
                        let record = record.clone();
                        async move {
                            assert_eq!(h["X-Plex-Token"], "this-user-token");
                            assert_eq!(q["ratingKey"], "title-id");
                            let mut calls = record.lock().unwrap();
                            calls.push(action);
                            if calls.len() == fail_at {
                                StatusCode::BAD_GATEWAY
                            } else {
                                StatusCode::OK
                            }
                        }
                    },
                ),
            );
            let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", socket.local_addr().unwrap());
            let server = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
            let result = refresh(
                &crate::tests::app(),
                "title-id",
                "this-user-token",
                &base,
                existed,
            )
            .await;
            assert_eq!(result.is_ok(), success);
            assert_eq!(*calls.lock().unwrap(), expected);
            server.abort();
        }
    }
}

fn card_metadata(m: &Value) -> Value {
 let poster=m["thumb"].as_str().and_then(|v|reqwest::Url::parse(v).ok()).filter(|u|u.scheme()=="https" && matches!(u.host_str(),Some("metadata-static.plex.tv"|"images.plex.tv"|"image.tmdb.org"))).map(|mut u|{u.set_query(None);u.set_fragment(None);u.to_string()});
 let mut out=json!({"id":plex_id(m),"title":m["title"],"year":m["year"],"kind":m["type"],"summary":m["summary"],"genres":m["Genre"].as_array().into_iter().flatten().filter_map(|g|g["tag"].as_str()).collect::<Vec<_>>(),"minutes":m["duration"].as_u64().unwrap_or(0)/60000,"poster":poster,"seasons":m["childCount"],"episodes":m["leafCount"]});
 movie_info::details(m,&mut out);
 if let Some(r)=m["Rating"].as_array().into_iter().flatten().find(|r|r["image"].as_str().is_some_and(|s|s.starts_with("imdb://")) && r["value"].as_f64().is_some_and(|n| n>0.0 && n<=10.0)) {
  out["imdbRating"]=r["value"].clone(); out["imdbSource"]=json!("Plex / IMDb");
 }
 out["rating"]=out["imdbRating"].clone();
 out
}
async fn enriched_card(a:&App,token:&str,m:&Value)->Value {
 let Some(id)=plex_id(m) else{return card_metadata(m)};
 let path=a.data.join(format!("watchlist-metadata-{id}.json"));
 if let Some(v)=json_cache::read(&path) {
  if v["card"]["id"]==id && v["card"]["kind"]==m["type"] && features::now().saturating_sub(v["updated"].as_u64().unwrap_or(0))<21600 {return v["card"].clone()}
 }
 if let Ok(Ok(v))=tokio::time::timeout(Duration::from_secs(3),value(plexreq(a,&format!("{DISCOVER}/library/metadata/{id}?includeGuids=1"),Some(token)))).await {
  let detail=&v["MediaContainer"]["Metadata"][0];
  if plex_id(detail)==Some(id) && detail["type"]==m["type"] {
   let card=card_metadata(detail);
   let _=ai::private_write(&path,&json!({"updated":features::now(),"card":card}));
   return card;
  }
 }
 card_metadata(m)
}
pub async fn list(State(a):State<App>,h:HeaderMap)->Result<Json<Value>> {
 let (sid,s)=authenticated(&a,&h)?;let token=account_token(&a,&sid,&s).await?;
 let mut rows=Vec::new();
 for start in (0..10000).step_by(10) {
  let v=value(plexreq(&a,&format!("{DISCOVER}/library/sections/watchlist/all?X-Plex-Container-Start={start}&X-Plex-Container-Size=10&includeGuids=1&includeUserState=1&sort=watchlistedAt:desc"),Some(&token))).await?;
  let page=v["MediaContainer"]["Metadata"].as_array().cloned().unwrap_or_default();let count=page.len();
  for m in page { if plex_id(&m).is_some() {
   let mut card=enriched_card(&a,&token,&m).await;
   let imdb=card["imdbId"].as_str().unwrap_or("");
   let local=s.movies.as_ref().and_then(|(_,ms)|ms.iter().find(|x| !imdb.is_empty() && x["imdbId"].as_str()==Some(imdb) && x["kind"]==m["type"]));
   card["libraryMovie"]=local.map(catalog::compact).unwrap_or(Value::Null);
   card["watchlistOrder"]=json!(10000-rows.len());
   rows.push(card);
  }}
  if count<10 || start+count>=v["MediaContainer"]["totalSize"].as_u64().unwrap_or(u64::MAX) as usize {return Ok(Json(json!({"items":rows})));}
 }
 Err(Error(StatusCode::BAD_GATEWAY,"Watchlist är för stor för att hämtas fullständigt."))
}
#[cfg(test)]
mod metadata_tests {
 use super::*;
 #[test]
 fn watchlist_uses_only_attributed_imdb_rating_and_safe_poster() {
  let mut m=json!({"guid":"plex://movie/aaaaaaaaaaaaaaaaaaaaaaaa","type":"movie","title":"Example","Guid":[{"id":"imdb://tt12345"}],"audienceRating":9.9,"audienceRatingImage":"rottentomatoes://rating","Rating":[{"image":"imdb://image.rating","value":7.3}],"thumb":"https://metadata-static.plex.tv/poster.jpg?token=private","token":"private","path":"private"});
  let c=card_metadata(&m); assert_eq!(c["imdbId"],"tt12345");assert_eq!(c["imdbRating"],7.3);assert_eq!(c["poster"],"https://metadata-static.plex.tv/poster.jpg");assert!(c.get("token").is_none());assert!(c.get("path").is_none());
  m["Rating"]=json!([]);m["thumb"]=json!("http://127.0.0.1/private");let c=card_metadata(&m);assert!(c["imdbRating"].is_null());assert!(c["poster"].is_null());
 }
}
pub async fn remove(State(a):State<App>,Path(id):Path<String>,h:HeaderMap)->Result<Json<Value>> {
 let (sid,s)=authenticated(&a,&h)?;
 if id.len()!=24 || !id.bytes().all(|c|c.is_ascii_hexdigit()){return Err(Error(StatusCode::BAD_REQUEST,"Ogiltigt ID."));}
 let token=account_token(&a,&sid,&s).await?;
 change(&a,&id,&token,DISCOVER,"removeFromWatchlist").await?;
 if state(&a,&id,&token).await? {return Err(upstream());}
 Ok(Json(json!({"removed":true})))
}
