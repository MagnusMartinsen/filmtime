use super::*;
use tokio::io::AsyncWriteExt;
fn parse(bytes: &[u8], ids: &std::collections::HashSet<String>) -> Value {
    let mut ratings = serde_json::Map::new();
    for line in bytes.split(|b| *b == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        let mut columns = line.split('\t');
        let Some(id) = columns.next() else { continue };
        if !ids.contains(id) {
            continue;
        }
        let rating = columns.next().and_then(|v| v.parse::<f64>().ok());
        let votes = columns.next().and_then(|v| v.trim().parse::<u64>().ok());
        if let (Some(value), Some(votes)) = (rating, votes) {
            if value > 0.0 && value <= 10.0 && votes > 0 {
                ratings.insert(id.into(), json!({"value":value,"votes":votes}));
            }
        }
    }
    Value::Object(ratings)
}
pub async fn enrich(a: &App, catalog: &mut [Value]) {
    let path = a.data.join("imdb-series-ratings.json");
    let mut data = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(json!({}));
    if features::now().saturating_sub(data["updated"].as_u64().unwrap_or(0)) >= 604800 {
        let ids: std::collections::HashSet<String> = catalog
            .iter()
            .filter(|m| m["kind"] == "show")
            .filter_map(|m| m["imdbId"].as_str().map(str::to_owned))
            .collect();
        if !ids.is_empty() {
            let result = async {
                let response = a
                    .http
                    .get("https://datasets.imdbws.com/title.ratings.tsv.gz")
                    .send()
                    .await
                    .ok()?
                    .error_for_status()
                    .ok()?;
                if response.content_length().is_some_and(|n| n > 40_000_000) {
                    return None;
                }
                let compressed = response.bytes().await.ok()?;
                if compressed.len() > 40_000_000 {
                    return None;
                }
                let mut child = tokio::process::Command::new("/usr/bin/gzip")
                    .arg("-dc")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .ok()?;
                let mut stdin = child.stdin.take()?;
                let writer = tokio::spawn(async move { stdin.write_all(&compressed).await });
                let output = child.wait_with_output().await.ok()?;
                writer.await.ok()?.ok()?;
                if !output.status.success() {
                    return None;
                }
                let ratings = parse(&output.stdout, &ids);
                if ratings.as_object()?.is_empty() {
                    return None;
                }
                Some(json!({"updated":features::now(),"ratings":ratings}))
            }
            .await;
            if let Some(v) = result {
                let _ = ai::private_write(&path, &v);
                data = v;
            } else {
                eprintln!("IMDb series ratings unavailable; retaining previous cache");
            }
        }
    }
    for m in catalog.iter_mut().filter(|m| m["kind"] == "show") {
        if let Some(r) = m["imdbId"].as_str().and_then(|id| data["ratings"].get(id)) {
            m["imdbRating"] = r["value"].clone();
            m["imdbVotes"] = r["votes"].clone();
            m["imdbSource"] = json!("IMDb official dataset");
            m["imdbUpdated"] = data["updated"].clone();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_ids_and_valid_ratings_only() {
        let ids = ["tt1".to_owned(), "tt2".into()].into_iter().collect();
        let r = parse(
            b"tconst\taverageRating\tnumVotes\ntt1\t8.4\t1234\ntt2\t99\t5\ntt3\t7\t300\n",
            &ids,
        );
        assert_eq!(r["tt1"]["value"], 8.4);
        assert!(r.get("tt2").is_none());
        assert!(r.get("tt3").is_none());
    }
}
