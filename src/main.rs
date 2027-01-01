mod maintenance;
mod setup;
mod installation;
const I18N_JS:&str=concat!("const UI_EN=",include_str!("../static/locales/en.json"),";\n",include_str!("../static/i18n.js"));
const APP_JS: &str = concat!(
"const UI_EN=",include_str!("../static/locales/en.json"),";\n",include_str!("../static/i18n.js"),"\n",
    include_str!("../static/network.js"),
    "\n",
    include_str!("../static/app.js")
);
mod ai;
mod ai_profiles;
mod ai_jobs;
mod semantic;
mod cloud_retrieval;
mod cache_maintenance;
mod catalog;
mod metadata_health;
mod genre_catalog;
mod diagnostics;
mod json_cache;
mod preferences;
mod search_constraints;
use tower_http::compression::CompressionLayer;
mod all_movies;
mod discovery;
mod features;
mod film_search;
mod history;
mod imdb_series;
mod library_service;
mod movie_info;
mod popup;
mod poster_library;
mod series_info;
mod sessions;
mod watchlist;
mod retrieval;
mod theme;
#[cfg(test)]
use axum::body::Body;
use axum::{
    Json, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

type App = Arc<Config>;
type Result<T> = std::result::Result<T, Error>;
struct Config {
    http: reqwest::Client,
    plex: String,
    machine: String,
    client: String,
    hosts: Vec<String>,
    sessions: Mutex<HashMap<String, Session>>,
    logins: Mutex<Vec<Instant>>,
    settings: Mutex<features::Settings>,
    settings_write: tokio::sync::Mutex<()>,
    data: std::path::PathBuf,
    ai_slots: tokio::sync::Semaphore,
    history: Mutex<Value>,
    history_sync: tokio::sync::Mutex<()>,
    library_sync: tokio::sync::Mutex<()>,
}
#[derive(Clone)]
struct Session {
    until: Instant,
    pin: Option<u64>,
    token: Option<String>,
    name: String,
    user_id: String,
    admin: bool,
    movies: Option<(Instant, Arc<Vec<Value>>)>,
}
#[derive(Debug)]
struct Error(StatusCode, &'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":self.1,"sessionEnded":self.0==StatusCode::UNAUTHORIZED || self.1=="Administratören behöver godkänna ditt konto, eller har spärrat åtkomsten."}))).into_response()
    }
}
fn upstream() -> Error {
    Error(
        StatusCode::BAD_GATEWAY,
        "Plex kunde inte nås. Försök igen om en stund.",
    )
}
fn unauth() -> Error {
    Error(
        StatusCode::UNAUTHORIZED,
        "Logga in med Plex för att fortsätta.",
    )
}
fn sid(h: &HeaderMap) -> Option<String> {
    h.get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|s| {
            s.trim()
                .strip_prefix("filmkvall_session=")
                .map(str::to_owned)
        })
}
fn session(a: &App, h: &HeaderMap) -> Result<(String, Session)> {
    let id = sid(h).ok_or_else(unauth)?;
    let s = a
        .sessions
        .lock()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(unauth)?;
    if s.until < Instant::now() {
        return Err(unauth());
    }
    Ok((id, s))
}
fn authenticated(a: &App, h: &HeaderMap) -> Result<(String, Session)> {
    let x = session(a, h)?;
    if x.1.token.is_none() {
        return Err(unauth());
    }
    if !features::allowed(a, &x.1) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "Administratören behöver godkänna ditt konto, eller har spärrat åtkomsten.",
        ));
    }
    Ok(x)
}
fn cookie(id: &str, h: &HeaderMap, max: u32) -> String {
    let secure = h
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.starts_with("https://"));
    format!(
        "filmkvall_session={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max}{}",
        if secure { "; Secure" } else { "" }
    )
}
fn plexreq(a: &App, url: &str, token: Option<&str>) -> reqwest::RequestBuilder {
    let r = a
        .http
        .get(url)
        .header("Accept", "application/json")
        .header("X-Plex-Product", "Filmkvall")
        .header("X-Plex-Client-Identifier", &a.client);
    if let Some(t) = token {
        r.header("X-Plex-Token", t)
    } else {
        r
    }
}
async fn value(r: reqwest::RequestBuilder) -> Result<Value> {
    let r = r.send().await.map_err(|_| upstream())?;
    if r.status() == 401 || r.status() == 403 {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "Kontot saknar åtkomst eller Plex-inloggningen har gått ut.",
        ));
    }
    if !r.status().is_success() {
        return Err(upstream());
    }
    r.json().await.map_err(|_| upstream())
}
fn valid_host(a: &Config, h: &HeaderMap) -> bool {
    h.get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| a.hosts.iter().any(|x| x == s))
}
fn valid_origin(h: &HeaderMap) -> bool {
    let Some(host) = h.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    (origin == format!("http://{host}") || origin == format!("https://{host}"))
        && h.get("x-filmkvall").is_some_and(|v| v == "1")
}
async fn guard(State(a): State<App>, req: Request, next: Next) -> Response {
    if !valid_host(&a, req.headers()) {
        return Error(StatusCode::BAD_REQUEST, "Okänd webbadress.").into_response();
    }
    if req.method() != axum::http::Method::GET
        && req.method() != axum::http::Method::HEAD
        && !valid_origin(req.headers())
    {
        return Error(StatusCode::FORBIDDEN, "Begäran måste komma från Filmkväll.").into_response();
    }
    let static_asset = matches!(
        req.uri().path(),
        "/app.js" | "/style.css" | "/select-chevron.svg"
    );
    let versioned_asset =
        static_asset && req.uri().query() == Some(format!("v={}", build_id()).as_str());
    let static_etag = format!("\"{}:{}\"", build_id(), req.uri().path());
    let unchanged = static_asset
        && req
            .headers()
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            == Some(static_etag.as_str());
    let poster_request = req.uri().path().starts_with("/api/poster/");
    let public_icon =
        req.uri().path() == "/app-icon.png" && req.uri().query() == Some("v=popcorn-1");
    static HEAVY: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    let _permit = if matches!(
        req.uri().path(),
        "/api/catalog" | "/api/movies" | "/api/descriptions"
    ) {
        HEAVY
            .get_or_init(|| tokio::sync::Semaphore::new(2))
            .acquire()
            .await
            .ok()
    } else {
        None
    };
    let started = Instant::now();
    let mut r = next.run(req).await;
    diagnostics::record(started.elapsed().as_millis() as u64, r.status().as_u16());
    if static_asset && r.status().is_success() {
        if unchanged {
            r = StatusCode::NOT_MODIFIED.into_response();
        }
        r.headers_mut()
            .insert(header::ETAG, static_etag.parse().unwrap());
    }
    let h = r.headers_mut();
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("referrer-policy", "no-referrer".parse().unwrap());
    if !(poster_request && h.contains_key("etag")) {
        h.insert(
            "cache-control",
            if public_icon || versioned_asset {
                "public, max-age=31536000, immutable"
            } else if static_asset {
                "public, no-cache"
            } else {
                "no-store"
            }
            .parse()
            .unwrap(),
        );
    }
    h.insert("content-security-policy","default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' https://metadata-static.plex.tv https://images.plex.tv https://image.tmdb.org; connect-src 'self'; media-src 'self'; frame-src https://www.youtube-nocookie.com; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'".parse().unwrap());
    r
}
fn pin_request(a: &App, origin: &str) -> reqwest::RequestBuilder {
    a.http
        .post("https://plex.tv/api/v2/pins")
        .header("Accept", "application/json")
        .header("Origin", origin)
        .header("X-Plex-Product", "Filmkvall")
        .header("X-Plex-Version", "0.2.0")
        .header("X-Plex-Platform", "Web")
        .header("X-Plex-Device", "Browser")
        .header("X-Plex-Device-Name", "Filmkvall")
        .header("X-Plex-Client-Identifier", &a.client)
        .query(&[("strong", "true")])
}
fn auth_url(client: &str, code: &str, origin: &str) -> reqwest::Url {
    let mut url = reqwest::Url::parse("https://app.plex.tv/auth").unwrap();
    let mut args = reqwest::Url::parse("https://localhost").unwrap();
    args.query_pairs_mut()
        .append_pair("clientID", client)
        .append_pair("code", code)
        .append_pair("context[device][product]", "Filmkvall")
        .append_pair("forwardUrl", &format!("{origin}/auth/complete"));
    url.set_fragment(Some(&format!("?{}", args.query().unwrap())));
    url
}
async fn login(State(a): State<App>, h: HeaderMap) -> Result<Response> {
    {
        let mut log = a.logins.lock().unwrap();
        log.retain(|t| t.elapsed() < Duration::from_secs(60));
        if log.len() >= 20 {
            return Err(Error(
                StatusCode::TOO_MANY_REQUESTS,
                "Vänta en minut och försök igen.",
            ));
        }
        log.push(Instant::now());
    }
    let origin = h
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .ok_or(Error(StatusCode::FORBIDDEN, "Webbadress saknas."))?;
    let pin = value(pin_request(&a, origin)).await?;
    let id = pin["id"].as_u64().ok_or_else(upstream)?;
    let code = pin["code"].as_str().ok_or_else(upstream)?;
    let url = auth_url(&a.client, code, origin);
    let key = Uuid::new_v4().to_string();
    let mut sessions = a.sessions.lock().unwrap();
    sessions.retain(|_, s| s.until > Instant::now());
    if sessions.len() > 1000 {
        return Err(Error(
            StatusCode::TOO_MANY_REQUESTS,
            "För många sessioner. Försök senare.",
        ));
    }
    if let Some(old) = sid(&h) {
        sessions.remove(&old);
        sessions::remove(&a, &old);
    }
    sessions.insert(
        key.clone(),
        Session {
            until: Instant::now() + Duration::from_secs(600),
            pin: Some(id),
            token: None,
            name: String::new(),
            user_id: String::new(),
            admin: false,
            movies: None,
        },
    );
    let mut r = Json(json!({"url":url.to_string()})).into_response();
    r.headers_mut()
        .insert(header::SET_COOKIE, cookie(&key, &h, 600).parse().unwrap());
    Ok(r)
}
async fn poll(State(a): State<App>, h: HeaderMap) -> Result<Response> {
    let (id, s) = session(&a, &h)?;
    if s.token.is_some() {
        return Ok(Json(json!({"ready":true,"name":s.name})).into_response());
    }
    let response = plexreq(
        &a,
        &format!("https://plex.tv/api/v2/pins/{}", s.pin.ok_or_else(unauth)?),
        None,
    )
    .send()
    .await
    .map_err(|_| upstream())?;
    if response.status() == StatusCode::NOT_FOUND {
        a.sessions.lock().unwrap().remove(&id);
        sessions::remove(&a, &id);
        return Err(Error(
            StatusCode::UNAUTHORIZED,
            "Plex-inloggningen har gått ut. Stäng Plex-fönstret och starta en ny inloggning.",
        ));
    }
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        return Err(Error(
            StatusCode::TOO_MANY_REQUESTS,
            "Plex begränsar tillfälligt antalet försök. Vänta en stund.",
        ));
    }
    if !response.status().is_success() {
        return Err(upstream());
    }
    let p: Value = response.json().await.map_err(|_| upstream())?;
    let Some(token) = p["authToken"].as_str().filter(|s| !s.is_empty()) else {
        return Ok(Json(json!({"ready":false})).into_response());
    };
    let account = value(plexreq(&a, "https://plex.tv/api/v2/user", Some(token))).await?;
    // Shared Plex servers issue a server-specific token per user. Never use the owner's token.
    let resources = value(plexreq(
        &a,
        "https://plex.tv/api/v2/resources?includeHttps=1",
        Some(token),
    ))
    .await?;
    let server = resources
        .as_array()
        .and_then(|rs| {
            rs.iter()
                .find(|r| r["clientIdentifier"].as_str() == Some(&a.machine))
        })
        .ok_or(Error(
            StatusCode::FORBIDDEN,
            "Ditt Plex-konto har inte åtkomst till den här servern.",
        ))?;
    let access = server["accessToken"]
        .as_str()
        .ok_or_else(unauth)?
        .to_owned();
    value(plexreq(
        &a,
        &format!("{}/library/sections", a.plex),
        Some(&access),
    ))
    .await?;
    let name = account["username"]
        .as_str()
        .unwrap_or("Plex-användare")
        .to_owned();
    let user_id = account["id"].as_u64().ok_or_else(unauth)?.to_string();
    let admin = server["owned"].as_bool().unwrap_or(false);
    {
        let _lock = a.settings_write.lock().await;
        let mut c = a.settings.lock().unwrap();
        let approved = admin || !c.approval;
        let email = features::verified_email(&account).unwrap_or_default();
        c.emails.insert(user_id.clone(), email);
        c.users
            .entry(user_id.clone())
            .and_modify(|u| {
                u.name = name.clone();
                u.admin = admin;
                if admin {
                    u.allowed = true
                }
            })
            .or_insert(features::User {
                name: name.clone(),
                allowed: approved,
                admin,
                blocked: false,
            });
        drop(c);
        features::save(&a)?;
    }
    let candidate = Session {
        until: Instant::now(),
        pin: None,
        token: Some(access.clone()),
        name: name.clone(),
        user_id: user_id.clone(),
        admin,
        movies: None,
    };
    if !features::allowed(&a, &candidate) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "Din e-postadress är inte tillåten. Kontakta administratören.",
        ));
    }
    let new_id = Uuid::new_v4().to_string();
    {
        let mut sessions = a.sessions.lock().unwrap();
        if !sessions.contains_key(&id) {
            return Err(unauth());
        }
        sessions.remove(&id);
        sessions.insert(
            new_id.clone(),
            Session {
                until: Instant::now() + Duration::from_secs(sessions::LIFETIME),
                pin: None,
                token: Some(access),
                name: name.clone(),
                user_id: user_id.clone(),
                admin,
                movies: None,
            },
        );
    }
    sessions::persist(&a, &new_id)?;
    sessions::save_account_token(&a, &new_id, token)?;
    let mut r = Json(json!({"ready":true,"name":name})).into_response();
    r.headers_mut().insert(
        header::SET_COOKIE,
        cookie(&new_id, &h, sessions::LIFETIME as u32)
            .parse()
            .unwrap(),
    );
    Ok(r)
}
async fn me_checked(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let (id, s) = authenticated(&a, &h)?;
    {
        let r = plexreq(
            &a,
            &format!("{}/library/sections", a.plex),
            s.token.as_deref(),
        )
        .send()
        .await
        .map_err(|_| upstream())?;
        if [401, 403].contains(&r.status().as_u16()) {
            a.sessions.lock().unwrap().remove(&id);
            sessions::remove(&a, &id);
            return Err(unauth());
        }
        if !r.status().is_success() {
            return Err(upstream());
        }
    }
    me(State(a), h).await
}
async fn me(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let (_, s) = authenticated(&a, &h)?;
    let c = a.settings.lock().unwrap().clone();
    Ok(Json(
        json!({"id":s.user_id,"name":s.name,"machine":a.machine,"admin":s.admin,"aiReady":ai::ready(&a,&c),"aiCloud":ai::cloud(&c.provider),"aiProvider":c.provider}),
    ))
}
async fn logout(State(a): State<App>, h: HeaderMap) -> Response {
    if let Some(id) = sid(&h) {
        a.sessions.lock().unwrap().remove(&id);
        sessions::remove(&a, &id);
    }
    let mut r = Json(json!({"ok":true})).into_response();
    r.headers_mut()
        .insert(header::SET_COOKIE, cookie("", &h, 0).parse().unwrap());
    r
}
fn movie(m: &Value, library: &str) -> Value {
    let mut out = json!({"id":m["ratingKey"],"title":m["title"],"year":m["year"],"summary":m["summary"],"minutes":m["duration"].as_u64().unwrap_or(0)/60000,"watched":m["viewCount"].as_u64().unwrap_or(0)>0,"lastViewedAt":m["lastViewedAt"],"progress":m["viewOffset"].as_u64().unwrap_or(0),"rating":m["audienceRating"],"library":library,"genres":m["Genre"].as_array().map(|g|g.iter().filter_map(|x|x["tag"].as_str()).collect::<Vec<_>>()).unwrap_or_default()});
    out["kind"] = json!(if m["type"] == "show" { "show" } else { "movie" });
    if m["type"] == "show" {
        let total = m["leafCount"].as_u64().unwrap_or(0);
        let seen = m["viewedLeafCount"].as_u64().unwrap_or(0);
        out["watched"] = json!(total > 0 && seen >= total);
        out["progress"] = json!(if seen > 0 && seen < total { seen } else { 0 });
        out["episodes"] = json!(total);
        out["episodesWatched"] = json!(seen);
        out["seasons"] = m["childCount"].clone();
    }
    out["posterVersion"] = m["thumb"]
        .as_str()
        .and_then(|s| s.rsplit('/').next())
        .map(|s| json!(s))
        .unwrap_or(json!("1"));
    movie_info::details(m, &mut out);
    out
}
async fn movies(
    State(a): State<App>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Result<Json<Value>> {
    let (id, s) = authenticated(&a, &h)?;
    if let Some((at, data)) = &s.movies {
        if q.get("refresh").is_none() && at.elapsed() < Duration::from_secs(900) {
            return Ok(Json(json!({"movies":history::decorate(&a,&s,data)})));
        }
    }
    if q.get("refresh").is_none() && (s.admin || s.movies.is_some()) {
        if let Some(v) = features::cached(&a, &s) {
            let age = features::now().saturating_sub(v["updated"].as_u64().unwrap_or(0));
            // Revalidate this user's library scope before serving persisted data after login.
            if s.movies.is_none() {
                let sections = value(plexreq(
                    &a,
                    &format!("{}/library/sections", a.plex),
                    s.token.as_deref(),
                ))
                .await?;
                let allowed: Vec<&str> = sections["MediaContainer"]["Directory"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x["key"].as_str())
                    .collect();
                let rows = v["movies"].as_array().cloned().unwrap_or_default();
                if rows
                    .iter()
                    .any(|m| !allowed.contains(&m["libraryId"].as_str().unwrap_or("")))
                {
                    return sync_movies(a, id, s).await;
                }
            }
            if age < 86400 {
                if age > 900 {
                    let aa = a.clone();
                    let ss = s.clone();
                    let ii = id.clone();
                    tokio::spawn(async move {
                        let _ = sync_movies(aa, ii, ss).await;
                    });
                }
                if let Some(live) = a.sessions.lock().unwrap().get_mut(&id) {
                    live.movies = Some((
                        Instant::now(),
                        Arc::new(v["movies"].as_array().cloned().unwrap_or_default()),
                    ));
                }
                return Ok(Json(
                    json!({"movies":history::decorate(&a,&s,v["movies"].as_array().unwrap_or(&Vec::new())),"updated":v["updated"],"cached":true,"refreshing":age>900}),
                ));
            }
        }
    }
    sync_movies(a, id, s).await
}
async fn sync_movies(a: App, id: String, s: Session) -> Result<Json<Value>> {
    let token = s.token.as_deref().unwrap();
    let sections = value(plexreq(
        &a,
        &format!("{}/library/sections", a.plex),
        Some(token),
    ))
    .await?;
    let mut result = Vec::new();
    let mut full_metadata = Vec::new();
    {
        let libs = sections["MediaContainer"]["Directory"].as_array().ok_or_else(upstream)?;
        for lib in libs
            .iter()
            .filter(|l| l["type"] == "movie" || l["type"] == "show")
        {
            let key = lib["key"]
                .as_str()
                .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
                .ok_or_else(upstream)?;
            if let Some(selected)=installation::load(&a.data).ok().flatten().and_then(|v|v["plex"]["libraries"].as_array().cloned()) {if !selected.iter().any(|id|id.as_str()==Some(key)){continue;}}
            let mut start = 0;
            let mut expected_total=None;
            loop {
                let page = value(
                    plexreq(
                        &a,
                        &format!("{}/library/sections/{key}/all", a.plex),
                        Some(token),
                    )
                    .query(&[
                        ("X-Plex-Container-Start", start.to_string()),
                        ("X-Plex-Container-Size", "300".into()),
                        ("includeGuids", "1".into()),
                    ]),
                )
                .await?;
                let c = &page["MediaContainer"];
                let (rows,total)=snapshot_page(c,start,expected_total)?;
                if start==0 {expected_total=total;}
                if rows.is_empty(){break;}
                full_metadata.extend(rows.iter().cloned());
                result.extend(rows.iter().map(|m| {
                    let mut v = movie(m, lib["title"].as_str().unwrap_or("Filmer"));
                    v["libraryId"] = json!(key);
                    v
                }));
                start += rows.len();
                if start >= total.unwrap_or(start as u64) as usize {
                    break;
                }
                if start > 100000 {
                    return Err(upstream());
                }
            }
        }
    }
    let distinct:std::collections::HashSet<_>=full_metadata.iter().filter_map(|m|m["ratingKey"].as_str()).collect();
    if distinct.len()!=full_metadata.len(){return Err(upstream());}
    if key_ok(&s.user_id) {
        ai::private_write(
            &a.data.join(format!("plex-metadata-{}.json", s.user_id)),
            &json!({"machine":a.machine,"updated":features::now(),"movies":full_metadata}),
        )?;
    }
    drop(full_metadata);
    movie_info::enrich(&a, &mut result).await;
    series_info::enrich(&a, &mut result).await;
    imdb_series::enrich(&a, &mut result).await;
    discovery::enrich(&a, &mut result).await;
    features::persist(&a, &s, &result)?;
    let shared=Arc::new(result.clone());
    for live in a.sessions.lock().unwrap().values_mut().filter(|live|live.user_id==s.user_id) {
        live.movies=Some((Instant::now(),shared.clone()));
    }
    let _=id;
    Ok(Json(
        json!({"movies":history::decorate(&a,&s,&result),"updated":features::now(),"cached":false}),
    ))
}
// A partial/error page must never become an authoritative deletion snapshot.
fn snapshot_page(c:&Value,start:usize,expected:Option<u64>)->Result<(&[Value],Option<u64>)> {
 let total=c["totalSize"].as_u64();
 if start>0 && expected.is_some() && total!=expected {return Err(upstream());}
 let rows=match c["Metadata"].as_array() {
  Some(rows)=>rows.as_slice(),
  None if total.or_else(||c["size"].as_u64())==Some(0)=>&[],
  None=>return Err(upstream()),
 };
 if c["offset"].as_u64().is_some_and(|offset|offset!=start as u64) ||
    total.is_some_and(|n|start as u64+rows.len() as u64>n || rows.is_empty() && n>start as u64) ||
    total.is_none() && rows.len()>=300 {return Err(upstream());}
 let mut ids=std::collections::HashSet::new();
 if rows.iter().any(|m|m["ratingKey"].as_str().is_none_or(|id|!key_ok(id)||!ids.insert(id))) {return Err(upstream());}
 Ok((rows,total))
}
#[cfg(test)]
mod snapshot_tests {
 use super::*;
 #[test] fn incomplete_changed_and_malformed_pages_do_not_replace_cache() {
  for bad in [json!({}),json!({"totalSize":5}),json!({"totalSize":5,"Metadata":[]}),json!({"totalSize":1,"Metadata":[{}]}),json!({"totalSize":1,"offset":2,"Metadata":[{"ratingKey":"1"}]})] {assert!(snapshot_page(&bad,0,None).is_err());}
  assert!(snapshot_page(&json!({"totalSize":5,"Metadata":[{"ratingKey":"1"}]}),3,Some(6)).is_err());
  assert!(snapshot_page(&json!({"totalSize":2,"Metadata":[{"ratingKey":"1"},{"ratingKey":"1"}]}),0,None).is_err());
  assert!(snapshot_page(&json!({"size":0}),0,None).is_ok());
  assert!(snapshot_page(&json!({"totalSize":1,"Metadata":[{"ratingKey":"1"}]}),0,None).is_ok());
 }
}
fn key_ok(key: &str) -> bool {
    !key.is_empty() && key.len() < 24 && key.chars().all(|c| c.is_ascii_digit())
}
#[derive(Deserialize)]
struct Seen {
    watched: bool,
}
async fn watched(
    State(a): State<App>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(data): Json<Seen>,
) -> Result<Json<Value>> {
    if !key_ok(&key) {
        return Err(Error(StatusCode::BAD_REQUEST, "Ogiltigt film-ID."));
    }
    let (id, s) = authenticated(&a, &h)?;
    let token = s.token.as_deref().unwrap();
    let meta = value(plexreq(
        &a,
        &format!("{}/library/metadata/{key}", a.plex),
        Some(token),
    ))
    .await?;
    if !["movie", "show"].contains(
        &meta["MediaContainer"]["Metadata"][0]["type"]
            .as_str()
            .unwrap_or(""),
    ) {
        return Err(Error(StatusCode::NOT_FOUND, "Filmen är inte tillgänglig."));
    }
    let action = if data.watched {
        "scrobble"
    } else {
        "unscrobble"
    };
    let r = plexreq(&a, &format!("{}/:/{action}", a.plex), Some(token))
        .query(&[
            ("key", key.as_str()),
            ("identifier", "com.plexapp.plugins.library"),
        ])
        .send()
        .await
        .map_err(|_| upstream())?;
    if !r.status().is_success() {
        return Err(upstream());
    }
    let check = value(plexreq(
        &a,
        &format!("{}/library/metadata/{key}", a.plex),
        Some(token),
    ))
    .await?;
    let actual = check["MediaContainer"]["Metadata"][0]["viewCount"]
        .as_u64()
        .unwrap_or(0)
        > 0;
    if actual != data.watched {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "Plex har ännu inte bekräftat ändringen. Uppdatera listan.",
        ));
    }
    if let Some(s) = a.sessions.lock().unwrap().get_mut(&id) {
        if let Some((_, ms)) = &mut s.movies {
            for m in Arc::make_mut(ms) {
                if m["id"].as_str() == Some(&key) {
                    m["watched"] = json!(actual);
                }
            }
        }
    }
    if let Some(v) = features::cached(&a, &s) {
        let mut rows = v["movies"].as_array().cloned().unwrap_or_default();
        for m in &mut rows {
            if m["id"].as_str() == Some(&key) {
                m["watched"] = json!(actual)
            }
        }
        features::persist(&a, &s, &rows)?;
    }
    {
        let mut sessions = a.sessions.lock().unwrap();
        for (other, x) in sessions.iter_mut() {
            if other != &id && x.user_id == s.user_id {
                x.movies = None;
            }
        }
    }
    Ok(Json(json!({"watched":actual})))
}
fn poster_response(h: &HeaderMap, typ: &str, bytes: &[u8]) -> Response {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hash);
    let etag = format!("\"{:x}\"", hash.finish());
    let mut r = if h.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(&etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        ([(header::CONTENT_TYPE, typ)], bytes.to_vec()).into_response()
    };
    r.headers_mut().insert(header::ETAG, etag.parse().unwrap());
    r.headers_mut().insert(
        header::CACHE_CONTROL,
        "private, max-age=0, must-revalidate".parse().unwrap(),
    );
    r.headers_mut()
        .insert(header::VARY, "Cookie".parse().unwrap());
    r
}
async fn poster(State(a): State<App>, h: HeaderMap, Path(key): Path<String>, Query(q): Query<HashMap<String,String>>) -> Result<Response> {
    let (_, s) = authenticated(&a, &h)?;
    cached_poster_size(a, s, h, key, q.get("size").is_some_and(|v| v == "detail")).await
}
async fn cached_poster(a: App, s: Session, h: HeaderMap, key: String) -> Result<Response> {
    cached_poster_size(a, s, h, key, false).await
}
async fn cached_poster_size(a: App, s: Session, h: HeaderMap, key: String, detail: bool) -> Result<Response> {
    if !key_ok(&key) {
        return Err(Error(StatusCode::BAD_REQUEST, "Ogiltigt ID."));
    }
    // Shared image bytes; verify this account’s access before every reuse.
    let permitted = s
        .movies
        .as_ref()
        .is_some_and(|(_, ms)| ms.iter().any(|m| m["id"].as_str() == Some(&key)));
    if !permitted {
        let meta = value(plexreq(
            &a,
            &format!("{}/library/metadata/{key}", a.plex),
            s.token.as_deref(),
        ))
        .await?;
        if !["movie", "show"].contains(
            &meta["MediaContainer"]["Metadata"][0]["type"]
                .as_str()
                .unwrap_or(""),
        ) {
            return Err(Error(StatusCode::NOT_FOUND, "Filmen är inte tillgänglig."));
        }
    }
    let image_dir = a.data.join("posters");
    let version = s
        .movies
        .as_ref()
        .and_then(|(_, ms)| ms.iter().find(|m| m["id"] == key))
        .and_then(|m| m["posterVersion"].as_str())
        .filter(|v| v.len() < 32 && v.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or("1");
    let image_base = format!("shared-{}-{key}-{version}{}", a.machine, if detail { "-detail-v1" } else { "" });
    static LOCKS: std::sync::OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        std::sync::OnceLock::new();
    let image_lock = {
        let mut locks = LOCKS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap();
        locks.retain(|_, v| Arc::strong_count(v) > 1);
        locks
            .entry(image_base.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    };
    let _image_guard = image_lock.lock().await;
    for (ext, typ) in [
        ("jpg", "image/jpeg"),
        ("png", "image/png"),
        ("webp", "image/webp"),
    ] {
        let file = image_dir.join(format!("{image_base}.{ext}"));
        if file
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < Duration::from_secs(604800))
        {
            if let Ok(bytes) = std::fs::read(file) {
                return Ok(poster_response(&h, typ, &bytes));
            }
        }
    }
    static SLOTS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    let _slot = SLOTS
        .get_or_init(|| tokio::sync::Semaphore::new(3))
        .acquire()
        .await
        .map_err(|_| upstream())?;
    let mut r = plexreq(
        &a,
        &format!("{}/photo/:/transcode", a.plex),
        s.token.as_deref(),
    )
    .query(&[
        ("url", format!("/library/metadata/{key}/thumb")),
        ("width", if detail { "1000" } else { "360" }.into()),
        ("height", if detail { "1500" } else { "540" }.into()),
        ("quality", "90".into()),
        ("minSize", "1".into()),
        ("upscale", "0".into()),
    ])
    .send()
    .await
    .map_err(|_| upstream())?;
    if r.status() == StatusCode::NOT_FOUND {
        if let Some(fallback) = movie_info::fallback_poster(&a, &s, &key).await {
            r = fallback;
        }
    }
    if !r.status().is_success() {
        return Err(upstream());
    }
    let typ = r
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    if !["image/jpeg", "image/png", "image/webp"].contains(&typ.as_str()) {
        return Err(upstream());
    }
    let bytes = r.bytes().await.map_err(|_| upstream())?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(upstream());
    }
    if std::fs::create_dir_all(&image_dir).is_ok() {
        let ext = match typ.as_str() {
            "image/png" => "png",
            "image/webp" => "webp",
            _ => "jpg",
        };
        let file = image_dir.join(format!("{image_base}.{ext}"));
        let temp = file.with_extension(format!("{}.tmp", Uuid::new_v4()));
        if std::fs::write(&temp, &bytes).is_ok() {
            let _ = std::fs::rename(temp, file);
        }
    }
    Ok(poster_response(&h, &typ, &bytes))
}
fn build_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (
            env!("CARGO_PKG_VERSION"),
            APP_JS,
            include_str!("../static/style.css"),
            include_str!("../static/index.html"),
            include_str!("../static/sw.js"),
        )
            .hash(&mut h);
        format!("{}-{:x}", env!("CARGO_PKG_VERSION"), h.finish())
    })
}
fn router(a: App) -> Router {
    Router::new()
        .route(
            "/auth/complete",
            get(|| async { Html(include_str!("../static/auth-complete.html")) }),
        )
        .route(
            "/",
            get(|| async {
                Html(include_str!("../static/index.html").replace("__FILMTIME_BUILD__", build_id()))
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    APP_JS,
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../static/style.css"),
                )
            }),
        )
        .route(
            "/manifest.webmanifest",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/manifest+json")],
                    include_str!("../static/manifest.webmanifest"),
                )
            }),
        )
        .route(
            "/sw.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../static/sw.js"),
                )
            }),
        )
        .route(
            "/app-icon.png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("../static/app-icon.png").as_slice(),
                )
            }),
        )
        .route(
            "/select-chevron.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../static/select-chevron.svg"),
                )
            }),
        )
        .route(
            "/api/version",
            get(|| async { Json(json!({"build":build_id()})) }),
        )
        .route("/i18n.js",get(||async{([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],I18N_JS)}))
        .route("/health", get(|| async { Json(json!({"ok":true})) }))
        .route("/api/login", post(login))
        .route("/api/login/poll", post(poll))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me_checked))
        .route(
            "/api/admin",
            get(features::settings_get).post(features::settings_post),
        )
        .route("/api/admin/users/{id}", post(features::user_access))
        .route("/api/admin/diagnostics", get(diagnostics::get))
        .route("/api/admin/integrations",get(installation::get).post(installation::save))
        .route("/api/admin/integrations/test",post(installation::test))
        .route("/api/admin/config",get(installation::system_get).post(installation::system_save))
        .route("/api/admin/ai-test", post(features::ai_test))
        .route("/api/admin/secondary-ai-test", post(ai_profiles::test))
        .route("/api/admin/metadata-health",get(metadata_health::get))
        .route("/api/admin/metadata-repair/{id}",post(metadata_health::repair))
        .route("/api/admin/ai-order", post(ai_profiles::swap))
        .route("/api/theme", get(theme::get_theme).post(theme::save_theme))
        .route("/api/watchlist", get(watchlist::list))
        .route("/api/watchlist/remove/{id}", post(watchlist::remove))
        .route("/api/admin/emails", post(features::emails_post))
        .route("/api/admin/history-sync", post(history::manual_sync))
        .route(
            "/api/admin/library-sync",
            post(library_service::manual_sync),
        )
        .route(
            "/api/watchlist/{key}",
            get(watchlist::get_state).post(watchlist::add),
        )
        .route(
            "/api/descriptions",
            get(popup::descriptions)
                .layer(CompressionLayer::new().quality(tower_http::CompressionLevel::Fastest)),
        )
        .route(
            "/api/description-language",
            get(popup::preference).post(popup::save_preference),
        )
        .route(
            "/api/details/{key}",
            get(popup::details)
                .layer(CompressionLayer::new().quality(tower_http::CompressionLevel::Fastest)),
        )
        .route("/api/trailer/{key}", get(popup::trailer))
        .route(
            "/api/preferences",
            get(preferences::get).post(preferences::save),
        )
        .route("/api/recommend/cancel", post(ai_jobs::cancel))
        .route("/api/recommend/jobs", post(ai_jobs::start))
        .route("/api/recommend/jobs/{id}", get(ai_jobs::status))
        .route("/api/recommend", post(ai_jobs::recommend))
        .route("/api/guide", post(features::guide))
        .route(
            "/api/catalog",
            get(catalog::get)
                .layer(CompressionLayer::new().quality(tower_http::CompressionLevel::Fastest)),
        )
        .route(
            "/api/movies",
            get(movies)
                .layer(CompressionLayer::new().quality(tower_http::CompressionLevel::Fastest)),
        )
        .route("/api/movies/{key}/watched", post(watched))
        .route("/api/poster/{key}", get(poster))
        .layer(middleware::from_fn_with_state(a.clone(), guard))
        .with_state(a)
}
#[tokio::main]
async fn main() {
    let data = std::path::PathBuf::from(std::env::var("DATA_DIR").unwrap_or_else(|_| "/data".into()));
    std::fs::create_dir_all(&data).expect("Writable data directory required");
    if std::env::args().nth(1).as_deref()==Some("setup-code") {
        if data.join("installation.json").exists(){eprintln!("Setup already complete");std::process::exit(1);}
        match std::fs::read_to_string(data.join("setup-code")){Ok(code)=>println!("{}",code.trim()),Err(_)=>{eprintln!("Start the app first");std::process::exit(1);}}return;
    }
    if maintenance::command(&data,&std::env::args().skip(1).collect::<Vec<_>>()){return;}
    let _instance_lock=maintenance::lock(&data).expect("Another Filmtime process is using this data volume");
    let file = data.join("client-id");
    let client = std::fs::read_to_string(&file).unwrap_or_else(|_| {
        let id = Uuid::new_v4().to_string();
        std::fs::write(&file, &id).expect("Writable data directory required");
        id
    });
    let mut stored = installation::load(&data).expect("Installation needs recovery; data preserved");
    if stored.is_none() && std::env::var("PLEX_URL").is_err() && std::env::var("PLEX_MACHINE_ID").is_err() {
        if ["settings.json","history-source.json","movie-info-source.json","series-info-source.json","discovery-source.json"].iter().any(|f|data.join(f).exists()){panic!("Existing configuration requires migration. Restore the original Plex environment; setup is locked.");}
        let hosts=std::env::var("ALLOWED_HOSTS").unwrap_or_else(|_|"localhost:8110,127.0.0.1:8110".into()).split(',').map(|s|s.trim().to_owned()).collect();
        stored=Some(setup::run(data.clone(),client.clone(),hosts).await.expect("Setup failed; existing data preserved"));
    }
    let plex = std::env::var("PLEX_URL").ok().or_else(|| stored.as_ref()?.get("plex")?.get("url")?.as_str().map(str::to_owned)).expect("PLEX_URL required");
    let machine = std::env::var("PLEX_MACHINE_ID").ok().or_else(|| stored.as_ref()?.get("plex")?.get("machine")?.as_str().map(str::to_owned)).expect("PLEX_MACHINE_ID required");
    let hosts: Vec<String> = std::env::var("ALLOWED_HOSTS").ok().map(|s|s.split(',').map(|x|x.trim().to_owned()).collect()).or_else(|| serde_json::from_value(stored.as_ref()?.get("hosts")?.clone()).ok()).expect("ALLOWED_HOSTS required");
    if let Some(ref v)=stored {if v["plex"]["machine"].as_str()!=Some(machine.as_str()){panic!("PLEX_MACHINE_ID differs from the installed server. Explicit migration is required; sessions and cache were not changed.");}}
    let settings = match std::fs::read(data.join("settings.json")) {
        Ok(bytes)=>serde_json::from_slice(&bytes).expect("User settings are invalid; restore configuration before starting"),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>stored.as_ref().and_then(|v|v.get("initialAccess")).and_then(|v|serde_json::from_value(v.clone()).ok()).unwrap_or_default(),
        Err(_)=>panic!("User settings could not be read; refusing to reset access policies"),
    };
    installation::migrate(&data, &plex, &machine, &hosts).expect("Installation migration failed; legacy data preserved");
    let a = Arc::new(Config {
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        plex: plex.trim_end_matches('/').into(),
        machine,
        client,
        hosts,
        sessions: Mutex::new(HashMap::new()),
        logins: Mutex::new(Vec::new()),
        settings: Mutex::new(settings),
        settings_write: tokio::sync::Mutex::new(()),
        data,
        ai_slots: tokio::sync::Semaphore::new(1),
        history: Mutex::new(Value::Null),
        history_sync: tokio::sync::Mutex::new(()),
        library_sync: tokio::sync::Mutex::new(()),
    });
    sessions::restore(&a);
    history::start(a.clone());
    library_service::start(a.clone());
    let background = a.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(900)).await;
            let active: Vec<_> = background
                .sessions
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, s)| s.token.is_some() && s.until > Instant::now())
                .map(|(id, s)| (id.clone(), s.clone()))
                .collect();
            let mut seen = std::collections::HashSet::new();
            for (id, s) in active {
                if seen.insert(s.user_id.clone()) && features::allowed(&background, &s) {
                    let _ = sync_movies(background.clone(), id, s).await;
                }
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8110").await.unwrap();
    println!("Filmkvall listening on 8110");
    axum::serve(listener, router(a)).await.unwrap();
}
#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;
    pub(crate) fn app() -> App {
        Arc::new(Config {
            http: reqwest::Client::new(),
            plex: "http://127.0.0.1:9".into(),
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
            ai_slots: tokio::sync::Semaphore::new(1),
            history: Mutex::new(Value::Null),
            history_sync: tokio::sync::Mutex::new(()),
            library_sync: tokio::sync::Mutex::new(()),
        })
    }
    #[tokio::test]
    async fn private_routes_require_login() {
        for path in [
            "/api/me",
            "/api/movies",
            "/api/catalog",
            "/api/admin/diagnostics",
            "/api/preferences",
            "/api/poster/1",
        ] {
            let r = router(app())
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("host", "filmkvall.vb")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        }
    }
    #[tokio::test]
    async fn rejects_cross_origin_mutation() {
        let r = router(app())
            .oneshot(
                Request::builder()
                    .uri("/api/logout")
                    .method("POST")
                    .header("host", "filmkvall.vb")
                    .header("origin", "http://evil.example")
                    .header("x-filmkvall", "1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
    }
    #[tokio::test]
    async fn rejects_unknown_host() {
        let r = router(app())
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("host", "evil.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }
    #[test]
    fn watched_mapping_and_key_validation() {
        assert_eq!(movie(&json!({"viewCount":2}), "A")["watched"], true);
        assert_eq!(movie(&json!({}), "A")["watched"], false);
        assert!(!key_ok("../../1"));
        assert!(key_ok("123"));
    }
    #[test]
    fn sessions_expire_and_do_not_mix() {
        let a = app();
        for (id, name, expired) in [
            ("a", "Alice", false),
            ("b", "Bob", false),
            ("c", "Expired", true),
        ] {
            a.sessions.lock().unwrap().insert(
                id.into(),
                Session {
                    until: if expired {
                        Instant::now() - Duration::from_secs(1)
                    } else {
                        Instant::now() + Duration::from_secs(60)
                    },
                    pin: None,
                    token: Some(id.into()),
                    name: name.into(),
                    user_id: String::new(),
                    admin: false,
                    movies: None,
                },
            );
        }
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, "filmkvall_session=a".parse().unwrap());
        assert_eq!(authenticated(&a, &h).unwrap().1.name, "Alice");
        h.insert(header::COOKIE, "filmkvall_session=b".parse().unwrap());
        assert_eq!(authenticated(&a, &h).unwrap().1.name, "Bob");
        h.insert(header::COOKIE, "filmkvall_session=c".parse().unwrap());
        assert!(authenticated(&a, &h).is_err());
    }
}
#[cfg(test)]
mod plex_tests;
