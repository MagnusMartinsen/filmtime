use super::*;
fn apply(rows: &mut [Value], data: &Value) {
    for m in rows {
        let key = format!(
            "{}:{}",
            if m["kind"] == "show" { "tv" } else { "movie" },
            m["tmdbId"].as_str().unwrap_or("")
        );
        if let Some(rank) = data["ranks"].get(&key) {
            m["popularRank"] = rank.clone();
            m["popularUpdated"] = data["updated"].clone();
        }
    }
}
pub async fn enrich(a: &App, rows: &mut [Value]) {
    let path = a.data.join("discovery-cache.json");
    let mut data = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(json!({}));
    if features::now().saturating_sub(data["updated"].as_u64().unwrap_or(0)) >= 21600 {
        if let Some(c) = installation::source(a, "discovery-source.json")
        {
            let result = async {
                let mut ranks = serde_json::Map::new();
                let url = c["url"].as_str()?;
                let key = c["key"].as_str()?;
                for (route, base) in [("trending", 0), ("movies", 1000), ("tv", 1000)] {
                    for page in 1..=5 {
                        let v = a
                            .http
                            .get(format!("{url}/api/v1/discover/{route}"))
                            .header("X-Api-Key", key)
                            .query(&[("page", page)])
                            .send()
                            .await
                            .ok()?
                            .error_for_status()
                            .ok()?
                            .json::<Value>()
                            .await
                            .ok()?;
                        for (i, m) in v["results"].as_array()?.iter().enumerate() {
                            let kind = m["mediaType"].as_str()?;
                            if !["movie", "tv"].contains(&kind) {
                                continue;
                            }
                            let id = m["id"].as_u64()?;
                            ranks
                                .entry(format!("{kind}:{id}"))
                                .or_insert(json!(base + (page - 1) * 20 + i as u32));
                        }
                    }
                }
                Some(json!({"updated":features::now(),"ranks":ranks,"source":"TMDB via Seerr"}))
            }
            .await;
            if let Some(v) = result {
                if installation::store_from(a, &c, &path, &v).await.is_err(){return;}
                data = v;
            } else {
                eprintln!("Popularity refresh failed; retaining previous snapshot");
            }
        }
    }
    // Never describe old data as current trends.
    if features::now().saturating_sub(data["updated"].as_u64().unwrap_or(0)) < 172800 {
        apply(rows, &data)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn type_and_id_are_required() {
        let mut rows = vec![
            json!({"kind":"movie","tmdbId":"1"}),
            json!({"kind":"show","tmdbId":"1"}),
        ];
        apply(&mut rows, &json!({"updated":1,"ranks":{"tv:1":3}}));
        assert!(rows[0]["popularRank"].is_null());
        assert_eq!(rows[1]["popularRank"], 3);
    }
}
