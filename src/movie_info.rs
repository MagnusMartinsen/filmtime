//! Public film metadata only. Never copy Radarr paths, downloads or account history.
use super::*;

pub fn identity(m: &Value, prefix: &str) -> Option<String> {
    m["Guid"]
        .as_array()?
        .iter()
        .filter_map(|g| g["id"].as_str())
        .find_map(|s| s.strip_prefix(prefix).map(str::to_owned))
}
fn tags(m: &Value, key: &str) -> Vec<String> {
    m[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["tag"].as_str().map(str::to_owned))
        .collect()
}
pub fn details(m: &Value, out: &mut Value) {
    out["imdbId"] = json!(identity(m, "imdb://"));
    out["tvdbId"] = json!(identity(m, "tvdb://"));
    out["tmdbId"] = json!(identity(m, "tmdb://"));
    out["directors"] = json!(tags(m, "Director"));
    out["cast"] = json!(tags(m, "Role"));
    out["writers"] = json!(tags(m, "Writer"));
    out["collections"] = json!(tags(m, "Collection"));
    out["roles"] = json!(
        m["Role"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| json!({"name":r["tag"],"character":r["role"]}))
            .collect::<Vec<_>>()
    );
    out["countries"] = json!(tags(m, "Country"));
    out["originalTitle"] = m["originalTitle"].clone();
    out["contentRating"] = m["contentRating"].clone();
    out["studio"] = m["studio"].clone();
    out["tagline"] = m["tagline"].clone();
    // Plex audienceRating may be Rotten Tomatoes: require its explicit IMDb source.
    if m["audienceRatingImage"]
        .as_str()
        .is_some_and(|s| s.starts_with("imdb://"))
    {
        out["imdbRating"] = m["audienceRating"].clone();
        out["imdbSource"] = json!("Plex / IMDb");
    }
}
fn compact(rows: &[Value]) -> Vec<Value> {
    rows.iter().map(|m|json!({"imdbId":m["imdbId"],"tmdbId":m["tmdbId"].as_u64().map(|n|n.to_string()),"imdbRating":m["ratings"]["imdb"]["value"],"imdbVotes":m["ratings"]["imdb"]["votes"],"trailerId":m["youTubeTrailerId"],"overview":m["overview"],"originalTitle":m["originalTitle"],"keywords":m["keywords"],"language":m["originalLanguage"]["name"],"releaseDate":m["releaseDate"]})).collect()
}
pub fn merge(movies: &mut [Value], rows: &[Value], updated: u64) {
    let imdb: HashMap<&str, &Value> = rows
        .iter()
        .filter_map(|v| {
            v["imdbId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| (s, v))
        })
        .collect();
    let tmdb: HashMap<&str, &Value> = rows
        .iter()
        .filter_map(|v| {
            v["tmdbId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| (s, v))
        })
        .collect();
    for m in movies {
        if m["kind"] == "show" {
            continue;
        }
        let found = m["imdbId"]
            .as_str()
            .and_then(|id| imdb.get(id))
            .or_else(|| m["tmdbId"].as_str().and_then(|id| tmdb.get(id)))
            .copied();
        let Some(r) = found else { continue };
        if m["imdbId"].as_str().is_some_and(|id| {
            r["imdbId"]
                .as_str()
                .is_some_and(|rid| !rid.is_empty() && rid != id)
        }) {
            continue;
        }
        if r["imdbRating"]
            .as_f64()
            .is_some_and(|n| n > 0.0 && n <= 10.0)
        {
            m["imdbRating"] = r["imdbRating"].clone();
            m["imdbVotes"] = r["imdbVotes"].clone();
            m["imdbSource"] = json!("Radarr / IMDb");
            m["imdbUpdated"] = json!(updated);
        }
        if m["imdbId"].is_null() {
            m["imdbId"] = r["imdbId"].clone();
        }
        if let Some(id) = r["trailerId"].as_str().filter(|s| {
            s.len() == 11
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        }) {
            m["trailerUrl"] = json!(format!("https://www.youtube.com/watch?v={id}"));
        }
        if m["summary"].as_str().is_none_or(|s| s.trim().is_empty()) {
            m["summary"] = r["overview"].clone();
        }
        for field in ["keywords", "language", "releaseDate"] {
            m[field] = r[field].clone();
        }
        if m["originalTitle"].is_null() {
            m["originalTitle"] = r["originalTitle"].clone();
        }
    }
}
pub async fn enrich(a: &App, movies: &mut [Value]) {
    let path = a.data.join("movie-info-cache.json");
    let cached = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(json!({}));
    let mut data = cached;
    if !a.data.join("radarr-metadata.json").exists()
        || data["schema"] != 2
        || features::now().saturating_sub(data["updated"].as_u64().unwrap_or(0)) >= 900
    {
        let source = installation::source(a, "movie-info-source.json");
        if let Some(c) = source {
            let fetch = async {
                let url = c["url"].as_str()?;
                let key = c["key"].as_str()?;
                let response = a
                    .http
                    .get(format!("{}/api/v3/movie", url.trim_end_matches('/')))
                    .header("X-Api-Key", key)
                    .send()
                    .await
                    .ok()?
                    .error_for_status()
                    .ok()?;
                let rows = response.json::<Vec<Value>>().await.ok()?;
                installation::store_from(a, &c,
                    &a.data.join("radarr-metadata.json"),
                    &json!({"updated":features::now(),"movies":rows}),
                )
                .await.ok()?;
                Some(json!({"schema":2,"updated":features::now(),"movies":compact(&rows)}))
            }
            .await;
            if let Some(v) = fetch {
                if installation::store_from(a, &c, &path, &v).await.is_err(){return;}
                data = v;
            } else {
                eprintln!("Film metadata refresh failed; retaining previous IMDb cache");
            }
        }
    }
    merge(
        movies,
        data["movies"].as_array().map(Vec::as_slice).unwrap_or(&[]),
        data["updated"].as_u64().unwrap_or(0),
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_identity_and_real_imdb_only() {
        let mut m = json!({"summary":"","imdbId":"tt123","tmdbId":"42"});
        let rows = compact(&[
            json!({"imdbId":"tt123","tmdbId":42,"ratings":{"imdb":{"value":7.6,"votes":12500},"tmdb":{"value":9}},"overview":"A plot","youTubeTrailerId":"abc_DEF-123"}),
        ]);
        merge(std::slice::from_mut(&mut m), &rows, 10);
        assert_eq!(m["imdbRating"], 7.6);
        assert_eq!(m["summary"], "A plot");
        assert_eq!(
            m["trailerUrl"],
            "https://www.youtube.com/watch?v=abc_DEF-123"
        );
        let mut wrong = json!({"imdbId":"tt999","tmdbId":"42"});
        merge(std::slice::from_mut(&mut wrong), &rows, 10);
        assert!(wrong["imdbRating"].is_null());
        let mut out = json!({});
        details(
            &json!({"audienceRating":95,"audienceRatingImage":"rottentomatoes://upright"}),
            &mut out,
        );
        assert!(out["imdbRating"].is_null());
        let rows = compact(&[json!({"imdbId":"tt123","ratings":{"tmdb":{"value":8}}})]);
        let mut blank = json!({"imdbId":"tt123"});
        merge(std::slice::from_mut(&mut blank), &rows, 10);
        assert!(blank["imdbRating"].is_null());
    }
}
// Recover a missing Plex cover from the already connected, identity-matched library.
pub async fn fallback_poster(a: &App, s: &Session, key: &str) -> Option<reqwest::Response> {
    let m = s.movies.as_ref()?.1.iter().find(|m| m["id"] == key)?;
    let (file, source, array) = if m["kind"] == "show" {
        ("sonarr-metadata.json", "series-info-source.json", "series")
    } else {
        ("radarr-metadata.json", "movie-info-source.json", "movies")
    };
    let data: Value = serde_json::from_slice(&std::fs::read(a.data.join(file)).ok()?).ok()?;
    let imdb = m["imdbId"].as_str().filter(|s| !s.is_empty())?;
    let row = data[array]
        .as_array()?
        .iter()
        .find(|r| r["imdbId"] == imdb)?;
    let image = row["images"]
        .as_array()?
        .iter()
        .find(|i| i["coverType"] == "poster")?["url"]
        .as_str()?;
    if !image.starts_with("/MediaCover/") || image.contains("..") || image.contains('\\') {
        return None;
    }
    let c = installation::source(a, source)?;
    a.http
        .get(format!(
            "{}{}",
            c["url"].as_str()?.trim_end_matches('/'),
            image
        ))
        .header("X-Api-Key", c["key"].as_str()?)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()
}
