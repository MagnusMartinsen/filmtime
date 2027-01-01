use super::*;
fn path(a: &App, s: &Session) -> std::path::PathBuf {
    a.data
        .join(format!("recommendation-preferences-{}.json", s.user_id))
}
pub async fn get(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let (_, s) = authenticated(&a, &h)?;
    Ok(Json(
        json_cache::read(&path(&a, &s))
            .map(|v| (*v).clone())
            .unwrap_or(json!({})),
    ))
}
pub async fn save(State(a): State<App>, h: HeaderMap, Json(v): Json<Value>) -> Result<Json<Value>> {
    let (_, s) = authenticated(&a, &h)?;
    let patch = v.get("changes");
    let entries = patch.unwrap_or(&v).as_object().ok_or(Error(StatusCode::BAD_REQUEST,"Ogiltiga förslagspreferenser."))?;
    if entries.len()>5000 || entries.iter().any(|(id,v)|!key_ok(id)||(!v.is_object()&&!(patch.is_some()&&v.is_null()))) {
        return Err(Error(StatusCode::BAD_REQUEST,"För många eller ogiltiga preferenser."));
    }
    let _guard = a.settings_write.lock().await;
    let mut out = if patch.is_some() {json_cache::read(&path(&a,&s)).map(|v|(*v).clone()).unwrap_or(json!({}))} else {json!({})};
    for (id,v) in entries {
        if v.is_null() {out.as_object_mut().unwrap().remove(id);continue;}
        out[id]=json!({"hidden":v["hidden"]==true,"at":v["at"].as_u64().unwrap_or(0),"sentiment":match v["sentiment"].as_str(){Some("like")=>"like",Some("dislike")=>"dislike",_=>""},"snoozedUntil":v["snoozedUntil"].as_u64().unwrap_or(0).min((features::now()+7*86400)*1000)});
    }
    if out.as_object().unwrap().len()>5000 {return Err(Error(StatusCode::BAD_REQUEST,"För många eller ogiltiga preferenser."));}
    ai::private_write(&path(&a, &s), &out)?;
    Ok(Json(out))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn preferences_are_separate_per_account() {
        let mut a = crate::tests::app();
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        Arc::get_mut(&mut a).unwrap().data = dir.clone();
        for id in ["1", "2"] {
            a.sessions.lock().unwrap().insert(
                id.into(),
                Session {
                    until: Instant::now() + Duration::from_secs(60),
                    pin: None,
                    token: Some("test".into()),
                    name: id.into(),
                    user_id: id.into(),
                    admin: true,
                    movies: None,
                },
            );
        }
        let header = |id: &str| {
            let mut h = HeaderMap::new();
            h.insert(
                header::COOKIE,
                format!("filmkvall_session={id}").parse().unwrap(),
            );
            h
        };
        let _ = save(
            State(a.clone()),
            header("1"),
            Json(json!({"9":{"hidden":true,"at":123,"sentiment":"dislike","snoozedUntil":99999999999999u64,"secret":"discard"}})),
        )
        .await
        .unwrap();
        assert_eq!(
            get(State(a.clone()), header("1")).await.unwrap().0["9"]["hidden"],
            true
        );
        let saved=get(State(a.clone()),header("1")).await.unwrap().0;
        assert_eq!(saved["9"]["sentiment"],"dislike");assert!(saved["9"].get("secret").is_none());assert!(saved["9"]["snoozedUntil"].as_u64().unwrap()<99999999999999);
        assert!(
            get(State(a.clone()), header("2"))
                .await
                .unwrap()
                .0
                .get("9")
                .is_none()
        );
        assert!(
            save(State(a.clone()), header("1"), Json(json!({"../bad":{}})))
                .await
                .is_err()
        );
        save(State(a.clone()),header("1"),Json(json!({"changes":{"10":{"sentiment":"like"}}}))).await.unwrap();
        let merged=get(State(a.clone()),header("1")).await.unwrap().0;
        assert_eq!(merged["9"]["hidden"],true);assert_eq!(merged["10"]["sentiment"],"like");
        save(State(a.clone()),header("1"),Json(json!({"changes":{"9":null}}))).await.unwrap();
        let merged=get(State(a.clone()),header("1")).await.unwrap().0;
        assert!(merged.get("9").is_none());assert_eq!(merged["10"]["sentiment"],"like");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
