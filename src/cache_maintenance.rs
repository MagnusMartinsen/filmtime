use super::*;
pub fn prune(a: &App, rows: &[Value]) {
    let mut keep = std::collections::HashSet::new();
    for m in rows {
        if let Some(id) = m["tmdbId"].as_str().filter(|s| key_ok(s)) {
            for lang in ["sv", "en"] {
                keep.insert(format!(
                    "popup-{}-{id}-{lang}.json",
                    if m["kind"] == "show" { "tv" } else { "movie" }
                ));
            }
        }
        if let Some(id) = m["id"].as_str().filter(|s| key_ok(s)) {
            let v = m["posterVersion"]
                .as_str()
                .filter(|s| s.len() < 32 && s.bytes().all(|c| c.is_ascii_digit()))
                .unwrap_or("1");
            for ext in ["jpg", "png", "webp"] {
                keep.insert(format!("shared-{}-{id}-{v}.{ext}", a.machine));
                keep.insert(format!("shared-{}-{id}-{v}-detail-v1.{ext}", a.machine));
            }
        }
    }
    let mut removed = 0;
    let mut bytes = 0;
    for dir in [a.data.clone(), a.data.join("posters")] {
        if let Ok(files) = std::fs::read_dir(dir) {
            for f in files.flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                let ours = (name.starts_with("popup-movie-")
                    || name.starts_with("popup-tv-")
                    || name.starts_with("popup-plex-")
                    || name.starts_with("query-translations-"))
                    && name.ends_with(".json")
                    || name.starts_with(&format!("shared-{}-", a.machine))
                        && [".jpg", ".png", ".webp"].iter().any(|e| name.ends_with(e));
                if !ours || keep.contains(&name) {
                    continue;
                }
                let Ok(meta) = f.metadata() else { continue };
                if meta.is_file()
                    && meta
                        .modified()
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(30 * 86400))
                    && std::fs::remove_file(f.path()).is_ok()
                {
                    removed += 1;
                    bytes += meta.len();
                }
            }
        }
    }
    let _ = ai::private_write(
        &a.data.join("cache-maintenance-status.json"),
        &json!({"updated":features::now(),"removed":removed,"bytes":bytes,"orphanRetentionDays":30}),
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_old_orphans_are_removed() {
        let mut a = crate::tests::app();
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(root.join("posters")).unwrap();
        Arc::get_mut(&mut a).unwrap().data = root.clone();
        for n in [
            "popup-movie-1-sv.json",
            "popup-movie-2-sv.json",
            "settings.json",
        ] {
            let p = root.join(n);
            std::fs::write(&p, "{}").unwrap();
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_times(
                    std::fs::FileTimes::new().set_modified(
                        std::time::SystemTime::now() - Duration::from_secs(31 * 86400),
                    ),
                )
                .unwrap();
        }
        std::fs::write(root.join("popup-movie-3-sv.json"), "{}").unwrap();
        let detail=root.join("posters").join(format!("shared-{}-1-1-detail-v1.jpg",a.machine));
        std::fs::write(&detail,b"poster").unwrap();
        std::fs::File::options().write(true).open(&detail).unwrap().set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::now()-Duration::from_secs(31*86400))).unwrap();
        prune(&a, &[json!({"id":"1","tmdbId":"1","kind":"movie"})]);
        assert!(root.join("popup-movie-1-sv.json").exists());
        assert!(!root.join("popup-movie-2-sv.json").exists());
        assert!(root.join("popup-movie-3-sv.json").exists());
        assert!(root.join("settings.json").exists());
        assert!(detail.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
