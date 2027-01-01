use super::*;
pub async fn enrich(a: &App, catalog: &mut [Value]) {
    let path = a.data.join("sonarr-metadata.json");
    let mut cache = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(json!({}));
    if features::now().saturating_sub(cache["updated"].as_u64().unwrap_or(0)) >= 900 {
        let source = installation::source(a, "series-info-source.json");
        if let Some(c) = source {
            let result = async {
                let url = c["url"].as_str()?;
                let key = c["key"].as_str()?;
                let rows = a
                    .http
                    .get(format!("{}/api/v3/series", url.trim_end_matches('/')))
                    .header("X-Api-Key", key)
                    .send()
                    .await
                    .ok()?
                    .error_for_status()
                    .ok()?
                    .json::<Vec<Value>>()
                    .await
                    .ok()?;
                Some(json!({"updated":features::now(),"series":rows}))
            }
            .await;
            if let Some(v) = result {
                if installation::store_from(a, &c, &path, &v).await.is_err(){return;}
                cache = v;
            } else {
                eprintln!("Series metadata refresh failed; retaining previous cache");
            }
        }
    }
    for m in catalog.iter_mut().filter(|m| m["kind"] == "show") {
        let found = cache["series"].as_array().into_iter().flatten().find(|r| {
            let imdb = m["imdbId"].as_str().filter(|s| !s.is_empty());
            imdb.is_some_and(|id| r["imdbId"] == id)
                || (m["tvdbId"]
                    .as_str()
                    .is_some_and(|id| r["tvdbId"].as_u64().is_some_and(|n| n.to_string() == id))
                    && imdb.is_none_or(|id| {
                        r["imdbId"]
                            .as_str()
                            .is_none_or(|rid| rid.is_empty() || rid == id)
                    }))
        });
        if let Some(r) = found {
            if m["summary"].as_str().is_none_or(|s| s.is_empty()) {
                m["summary"] = r["overview"].clone();
            }
            for (out, field) in [
                ("network", "network"),
                ("seriesStatus", "status"),
                ("releaseDate", "firstAired"),
            ] {
                m[out] = r[field].clone();
            }
            m["language"] = r["originalLanguage"]["name"].clone();
            // Sonarr's unlabelled rating is not assumed to be IMDb. Keep Plex's explicit source.
        }
    }
}
