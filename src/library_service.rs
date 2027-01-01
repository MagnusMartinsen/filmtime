use super::*;

fn failed() -> Error {
    Error(
        StatusCode::BAD_GATEWAY,
        "Plex-cachen för alla konton kunde inte uppdateras. Tidigare cache behålls.",
    )
}
fn shared_accounts(xml: &str) -> Result<Vec<(String, String, String)>> {
    let doc = roxmltree::Document::parse(xml).map_err(|_| failed())?;
    if doc.root_element().tag_name().name() != "MediaContainer" {
        return Err(failed());
    }
    let mut users = Vec::new();
    for node in doc
        .root_element()
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "SharedServer")
    {
        let uid = node
            .attribute("userID")
            .filter(|s| key_ok(s))
            .ok_or_else(failed)?;
        let token = node
            .attribute("accessToken")
            .filter(|s| !s.is_empty())
            .ok_or_else(failed)?;
        users.push((
            uid.into(),
            node.attribute("username").unwrap_or("Plex-konto").into(),
            token.into(),
        ));
    }
    Ok(users)
}
pub fn summary(a: &App) -> Value {
    std::fs::read(a.data.join("library-service.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|v| v["machine"] == a.machine)
        .unwrap_or(json!({"accounts":[]}))
}
async fn sync(a: &App) -> Result<()> {
    let _guard = a.library_sync.lock().await;
    let c = installation::plex_source(a).ok_or_else(failed)?;
    if c["machine"] != a.machine {
        return Err(failed());
    }
    let token = c["plexToken"].as_str().ok_or_else(failed)?;
    let owner = c["ownerId"]
        .as_str()
        .filter(|s| key_ok(s))
        .ok_or_else(failed)?;
    let xml = a
        .http
        .get(format!(
            "https://plex.tv/api/servers/{}/shared_servers",
            a.machine
        ))
        .header("X-Plex-Token", token)
        .send()
        .await
        .map_err(|_| failed())?
        .error_for_status()
        .map_err(|_| failed())?
        .text()
        .await
        .map_err(|_| failed())?;
    let mut users = shared_accounts(&xml)?;
    let name = a
        .settings
        .lock()
        .unwrap()
        .users
        .get(owner)
        .map(|u| u.name.clone())
        .unwrap_or("Serverägaren".into());
    users.push((owner.into(), name, token.into()));
    let mut accounts = Vec::new();
    for (uid, name, token) in &users {
        let s = Session {
            until: Instant::now() + Duration::from_secs(300),
            pin: None,
            token: Some(token.clone()),
            name: name.clone(),
            user_id: uid.clone(),
            admin: uid == owner,
            movies: None,
        };
        match sync_movies(a.clone(), String::new(), s).await {
            Ok(Json(v)) => {
                let rows = v["movies"].as_array().ok_or_else(failed)?;
                if uid == owner {
                    let warm = Session {
                        until: Instant::now() + Duration::from_secs(86400),
                        pin: None,
                        token: Some(token.clone()),
                        name: name.clone(),
                        user_id: uid.clone(),
                        admin: true,
                        movies: None,
                    };
                    crate::semantic::publish(a,&warm,rows).await;
                    poster_library::start(a.clone(), warm, rows);
                    popup::warm(a.clone(), rows);
                    cache_maintenance::prune(&a, rows);
                }
                accounts.push(json!({"id":uid,"name":name,"count":rows.len(),"watched":rows.iter().filter(|m|m["watched"]==true).count(),"inProgress":rows.iter().filter(|m|m["progress"].as_u64().unwrap_or(0)>0).count(),"updated":features::now(),"error":Value::Null}));
            }
            Err(_) => {
                let mut old = summary(a)["accounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|u| u["id"] == *uid)
                    .cloned()
                    .unwrap_or(json!({"id":uid,"name":name}));
                old["error"] = json!("Plex svarade inte för detta konto; äldre cache behålls.");
                accounts.push(old);
            }
        }
    }
    // Accounts no longer shared with this server must not retain an accessible warm catalog.
    let old = summary(a);
    for u in old["accounts"].as_array().into_iter().flatten() {
        if let Some(uid) = u["id"].as_str().filter(|s| key_ok(s)) {
            if !users.iter().any(|(id, _, _)| id == uid) {
                let revoked:Vec<_>=a.sessions.lock().unwrap().iter().filter(|(_,s)|s.user_id==uid).map(|(id,_)|id.clone()).collect();
                for id in revoked {
                    a.sessions.lock().unwrap().remove(&id);
                    sessions::remove(a,&id);
                }
                let _ = std::fs::remove_file(a.data.join(format!("movies-{uid}.json")));
                let _ = std::fs::remove_file(a.data.join(format!("search-index-{uid}.json")));
                let _ = std::fs::remove_file(a.data.join(format!("plex-metadata-{uid}.json")));
            }
        }
    }
    let v = json!({"machine":a.machine,"updated":features::now(),"accounts":accounts,"error":Value::Null});
    ai::private_write(&a.data.join("library-service.json"), &v)?;
    Ok(())
}
async fn checked_sync(a: &App) -> Result<()> {
    let r = sync(a).await;
    if r.is_err() {
        let mut old = summary(a);
        old["machine"] = json!(a.machine);
        old["error"] = json!("Plex-cachen kunde inte synkas. Tidigare data behålls.");
        old["attemptedAt"] = json!(features::now());
        let _ = ai::private_write(&a.data.join("library-service.json"), &old);
        eprintln!("Plex account cache sync failed; retaining previous cache");
    }
    r
}
pub fn start(a: App) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(30)).await;
        loop {
            if installation::plex_source(&a).is_some() { let _ = checked_sync(&a).await; }
            tokio::time::sleep(installation::interval(&a,"library_seconds")).await;
        }
    });
}
pub async fn manual_sync(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    features::admin(&a, &h)?;
    if a.library_sync.try_lock().is_err() {
        return Err(Error(
            StatusCode::CONFLICT,
            "Plex-cachen synkas redan. Försök igen om en stund.",
        ));
    }
    checked_sync(&a).await?;
    Ok(Json(summary(&a)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sharing_inventory_uses_each_accounts_token_and_rejects_bad_ids() {
        let x = r#"<MediaContainer><SharedServer userID="1" username="A &amp; B" accessToken="token-a"/><SharedServer userID="2" username="C" accessToken="token-b"/></MediaContainer>"#;
        let users = shared_accounts(x).unwrap();
        assert_eq!(users[0], ("1".into(), "A & B".into(), "token-a".into()));
        assert_eq!(users[1].2, "token-b");
        assert!(shared_accounts(r#"<MediaContainer><SharedServer userID="../path" accessToken="x"/></MediaContainer>"#).is_err());
        assert!(shared_accounts("<error/>").is_err());
    }
}
