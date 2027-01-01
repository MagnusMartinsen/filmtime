use super::*;
pub(crate) fn fresh(a: &App, m: &Value, detail: bool) -> bool {
    let Some(key) = m["id"].as_str().filter(|s| key_ok(s)) else {
        return false;
    };
    let version = m["posterVersion"]
        .as_str()
        .filter(|v| v.len() < 32 && v.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or("1");
    ["jpg", "png", "webp"].iter().any(|ext| {
        a.data
            .join("posters")
            .join(format!("shared-{}-{key}-{version}{}.{ext}", a.machine, if detail { "-detail-v1" } else { "" }))
            .metadata()
            .ok()
            .is_some_and(|meta| {
                meta.len() > 0
                    && meta
                        .modified()
                        .ok()
                        .and_then(|at| at.elapsed().ok())
                        .is_some_and(|age| age < Duration::from_secs(604800))
            })
    })
}
pub fn start(a: App, s: Session, rows: &[Value]) {
    // Only the owner schedules the complete library. Keep an existing job running.
    if !s.admin {
        return;
    }
    static JOB: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    let Ok(permit) = JOB
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
        .try_acquire_owned()
    else {
        return;
    };
    let mut covers:Vec<Value>=rows.iter().filter(|m|m["id"].as_str().is_some_and(key_ok)).map(|m|json!({"id":m["id"],"imdbId":m["imdbId"],"kind":m["kind"],"posterVersion":m["posterVersion"],"popularRank":m["popularRank"]})).collect();
    covers.sort_by_key(|m| m["popularRank"].as_u64().unwrap_or(u64::MAX));
    let total = covers.len();
    let mut warm = s;
    warm.movies = Some((Instant::now(), Arc::new(covers.clone())));
    tokio::spawn(async move {
        let _permit = permit;
        // Both variants share one worker and at most two concurrent requests.
        for detail in [false, true] {
            let mut completed = covers.iter().filter(|m| fresh(&a, m, detail)).count();
            let pending: Vec<_> = covers.iter().filter(|m| !fresh(&a, m, detail)).cloned().collect();
            let mut failed = Vec::new();
            let path = a.data.join(if detail { "poster-popup-status.json" } else { "poster-library-status.json" });
            let save = |done: usize, failures: &[String], running: bool| {
                let _ = ai::private_write(&path, &json!({"updated":features::now(),"total":total,"cached":done,"failed":failures.len(),"failedIds":failures,"running":running}));
            };
            save(completed, &failed, !pending.is_empty());
            for (index, chunk) in pending.chunks(2).enumerate() {
                let mut jobs = tokio::task::JoinSet::new();
                for m in chunk {
                    let app = a.clone();
                    let session = warm.clone();
                    let movie = m.clone();
                    jobs.spawn(async move {
                        let key = movie["id"].as_str().unwrap().to_owned();
                        let result = cached_poster_size(app.clone(), session, HeaderMap::new(), key.clone(), detail).await;
                        (key, result.is_ok() && fresh(&app, &movie, detail))
                    });
                }
                while let Some(r) = jobs.join_next().await {
                    match r {
                        Ok((_, true)) => completed += 1,
                        Ok((key, false)) => failed.push(key),
                        Err(_) => failed.push("worker-error".into()),
                    }
                }
                if index % 16 == 0 { save(completed, &failed, true); }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            save(completed, &failed, false);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn freshness_requires_matching_size_version_and_nonempty_recent_file() {
        let mut a = crate::tests::app();
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(root.join("posters")).unwrap();
        Arc::get_mut(&mut a).unwrap().data = root.clone();
        let m = json!({"id":"123","posterVersion":"9"});
        let small=root.join("posters").join(format!("shared-{}-123-9.jpg",a.machine));
        let large=root.join("posters").join(format!("shared-{}-123-9-detail-v1.jpg",a.machine));
        std::fs::write(&small,b"small").unwrap();
        assert!(fresh(&a,&m,false)); assert!(!fresh(&a,&m,true));
        std::fs::write(&large,b"").unwrap(); assert!(!fresh(&a,&m,true));
        std::fs::write(&large,b"large").unwrap(); assert!(fresh(&a,&m,true));
        assert!(!fresh(&a,&json!({"id":"123","posterVersion":"10"}),true));
        std::fs::File::options().write(true).open(&large).unwrap().set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::now()-Duration::from_secs(8*86400))).unwrap();
        assert!(!fresh(&a,&m,true)); assert!(fresh(&a,&m,false));
        std::fs::remove_dir_all(root).unwrap();
    }
}
