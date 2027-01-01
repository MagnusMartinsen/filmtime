use super::*;
// Keep the full authorized metadata on the server; cards do not need raw credits/history.
pub(super) fn compact(m: &Value) -> Value {
    let mut out = json!({});
    for k in [
        "id",
        "title",
        "originalTitle",
        "year",
        "summary",
        "minutes",
        "genres",
        "cast",
        "directors",
        "writers",
        "keywords",
        "watched",
        "progress",
        "kind",
        "seasons",
        "episodes",
        "episodesWatched",
        "imdbRating",
        "imdbVotes",
        "imdbId",
        "tmdbId",
        "trailerUrl",
        "posterVersion",
        "popularRank",
    ] {
        if let Some(v) = m.get(k) {
            out[k] = v.clone()
        }
    }
    out
}
pub(super) fn card(m: &Value) -> Value {
    let mut out = json!({});
    for key in ["id","title","originalTitle","year","minutes","genres","watched","progress","kind","seasons","episodes","episodesWatched","imdbRating","imdbVotes","imdbId","tmdbId","posterVersion","popularRank"] {
        if let Some(value)=m.get(key) {out[key]=value.clone();}
    }
    out
}
pub async fn get(
    State(a): State<App>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Result<Json<Value>> {
    let (_, session) = authenticated(&a, &h)?;
    let cached = session
        .movies
        .as_ref()
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(900) && !q.contains_key("refresh"))
        .map(|(_, rows)| rows.clone());
    let data;
    let source = if let Some(ref rows) = cached {
        rows.as_slice()
    } else {
        data = movies(State(a.clone()), Query(q.clone()), h).await?.0;
        data["movies"].as_array().map(Vec::as_slice).unwrap_or(&[])
    };
    let mut rows: Vec<&Value> = source.iter().collect();
    if q.contains_key("preview") {
        rows.sort_by_key(|m| m["popularRank"].as_u64().unwrap_or(u64::MAX));
        let films = rows
            .iter()
            .filter(|m| m["kind"] != "show")
            .take(32)
            .copied();
        let shows = rows
            .iter()
            .filter(|m| m["kind"] == "show")
            .take(32)
            .copied();
        rows = films.chain(shows).collect();
    }
    let mut result:Vec<Value>=rows.into_iter().map(|m| if q.contains_key("cards") {card(m)} else {compact(m)}).collect();
    crate::genre_catalog::enrich(&a,&mut result);
    Ok(Json(json!({"movies":result})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_preserves_search_but_excludes_private_data() {
        let m = json!({"id":"1","cast":["A"],"summary":"plot","token":"secret","path":"private","history":{"user":"private"}});
        let c = compact(&m);
        assert_eq!(c["cast"], m["cast"]);
        assert_eq!(c["summary"], m["summary"]);
        let lean=card(&m);
        assert!(lean.get("summary").is_none());assert!(lean.get("cast").is_none());assert_eq!(lean["id"],"1");
        assert!(c.get("token").is_none());
        assert!(c.get("history").is_none());
    }
}
