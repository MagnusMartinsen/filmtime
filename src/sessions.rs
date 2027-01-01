use super::*;
pub const LIFETIME: u64 = 90 * 86400;
fn path(a: &App, id: &str) -> Option<std::path::PathBuf> {
    Uuid::parse_str(id).ok()?;
    Some(a.data.join("sessions").join(format!("{id}.json")))
}
pub fn persist(a: &App, id: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = a.data.join("sessions");
    std::fs::create_dir_all(&dir).map_err(|_| upstream())?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|_| upstream())?;
    let s = a
        .sessions
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .ok_or_else(unauth)?;
    let expires = features::now() + s.until.saturating_duration_since(Instant::now()).as_secs();
    ai::private_write(
        &path(a, id).ok_or_else(unauth)?,
        &json!({"machine":a.machine,"expires":expires,"token":s.token,"name":s.name,"userId":s.user_id,"admin":s.admin}),
    )
}
pub fn remove(a: &App, id: &str) {
    if let Some(p) = path(a, id) {
        let _ = std::fs::remove_file(p);
    }
}
pub fn restore(a: &App) {
    let Ok(files) = std::fs::read_dir(a.data.join("sessions")) else {
        return;
    };
    for f in files.flatten() {
        let p = f.path();
        let Some(id) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path(a, id).is_none() {
            continue;
        }
        let v = std::fs::read(&p)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or(Value::Null);
        let left = v["expires"]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(features::now());
        if left == 0
            || left > LIFETIME
            || v["machine"] != a.machine
            || v["token"].as_str().is_none()
        {
            let _ = std::fs::remove_file(&p);
            continue;
        }
        let s = Session {
            until: Instant::now() + Duration::from_secs(left),
            pin: None,
            token: v["token"].as_str().map(str::to_owned),
            name: v["name"].as_str().unwrap_or("").into(),
            user_id: v["userId"].as_str().unwrap_or("").into(),
            admin: v["admin"] == true,
            movies: None,
        };
        if features::allowed(a, &s) {
            a.sessions.lock().unwrap().insert(id.into(), s);
        } else {
            let _ = std::fs::remove_file(&p);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_logout_and_expiry() {
        let mut a = crate::tests::app();
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        Arc::get_mut(&mut a).unwrap().data = dir.clone();
        let id = Uuid::new_v4().to_string();
        a.sessions.lock().unwrap().insert(
            id.clone(),
            Session {
                until: Instant::now() + Duration::from_secs(600),
                pin: None,
                token: Some("test-token".into()),
                name: "A".into(),
                user_id: "1".into(),
                admin: false,
                movies: None,
            },
        );
        persist(&a, &id).unwrap();
        save_account_token(&a, &id, "own-account-token").unwrap();
        a.sessions.lock().unwrap().clear();
        restore(&a);
        let saved: Value =
            serde_json::from_slice(&std::fs::read(path(&a, &id).unwrap()).unwrap()).unwrap();
        assert_eq!(saved["accountToken"], "own-account-token");
        assert_eq!(
            a.sessions.lock().unwrap()[&id].token.as_deref(),
            Some("test-token")
        );
        remove(&a, &id);
        a.sessions.lock().unwrap().clear();
        restore(&a);
        assert!(a.sessions.lock().unwrap().is_empty());
        ai::private_write(
            &path(&a, &id).unwrap(),
            &json!({"machine":"test","expires":1,"token":"expired"}),
        )
        .unwrap();
        restore(&a);
        assert!(a.sessions.lock().unwrap().is_empty());
        assert!(!path(&a, &id).unwrap().exists());
        assert!(path(&a, "../escape").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn allowlist_is_required_and_revocation_is_immediate() {
        let a = crate::tests::app();
        let s = Session {
            until: Instant::now(),
            pin: None,
            token: None,
            name: "A".into(),
            user_id: "1".into(),
            admin: false,
            movies: None,
        };
        {
            let mut c = a.settings.lock().unwrap();
            c.email_only = true;
            c.emails.insert("1".into(), "a@example.com".into());
        }
        assert!(!features::allowed(&a, &s));
        a.settings
            .lock()
            .unwrap()
            .allowed_emails
            .push("a@example.com".into());
        assert!(features::allowed(&a, &s));
        a.settings.lock().unwrap().allowed_emails.clear();
        assert!(!features::allowed(&a, &s));
        let mut owner = s;
        owner.admin = true;
        assert!(features::allowed(&a, &owner));
    }
}

pub fn save_account_token(a: &App, id: &str, token: &str) -> Result<()> {
    let p = path(a, id).ok_or_else(unauth)?;
    let mut v: Value = serde_json::from_slice(&std::fs::read(&p).map_err(|_| upstream())?)
        .map_err(|_| upstream())?;
    v["accountToken"] = json!(token);
    ai::private_write(&p, &v)
}
