use super::*;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

pub fn cloud(provider: &str) -> bool {
    matches!(provider, "claude" | "openai-cloud")
}
fn keys(a: &App) -> HashMap<String, String> {
    std::fs::read(a.data.join("ai-keys.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
// Credential slots remain stationary; one atomic settings change swaps roles.
pub fn credential_prefix(c:&features::Settings)->&'static str {
    if (c.key_prefix=="secondary:") ^ c.key_slots_swapped {"secondary:"} else {""}
}
pub fn key_status(a: &App) -> Value {
    let k=keys(a);let swapped=a.settings.lock().unwrap().key_slots_swapped;
    let mut result=json!({});
    for provider in ["claude","openai-cloud"] {for secondary in [false,true] {
        let role=if secondary{"secondary:"}else{""};let slot=if secondary ^ swapped{"secondary:"}else{""};
        result[format!("{role}{provider}")]=json!(k.get(&format!("{slot}{provider}")).is_some_and(|s|!s.is_empty()));
    }}
    result
}
pub fn ready(a: &App, c: &features::Settings) -> bool {
    !c.model.is_empty()
        && if cloud(&c.provider) {
            keys(a).get(&format!("{}{}",credential_prefix(c),c.provider)).is_some_and(|s|!s.is_empty())
        } else {
            !c.endpoint.is_empty()
        }
}
pub fn private_write(path: &std::path::Path, value: &Value) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(&serde_json::to_vec(value)?)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
        return Err(Error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Kunde inte spara den privata konfigurationen.",
        ));
    }
    Ok(())
}
pub fn save_key(a: &App, provider: &str, key: &str) -> Result<()> {
    let mut k = keys(a);
    if key.is_empty() {
        k.remove(provider);
    } else {
        k.insert(provider.into(), key.into());
    }
    private_write(&a.data.join("ai-keys.json"), &json!(k))
}
fn api_error() -> Error {
    Error(
        StatusCode::BAD_GATEWAY,
        "AI-tjänsten kunde inte nås. Kontrollera anslutningen under Admin.",
    )
}
async fn connection(
    a: &App,
    c: &features::Settings,
) -> Result<(reqwest::Client, String, Option<String>)> {
    if cloud(&c.provider) {
        let key = keys(a)
            .remove(&format!("{}{}",credential_prefix(c),c.provider))
            .filter(|s| !s.is_empty())
            .ok_or(Error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Lägg till API-nyckeln för vald AI under Admin.",
            ))?;
        let base = if c.provider == "claude" {
            "https://api.anthropic.com/v1"
        } else {
            "https://api.openai.com/v1"
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| api_error())?;
        Ok((http, base.into(), Some(key)))
    } else {
        let (http, _) = features::ai_client(&c.endpoint).await?;
        Ok((http, c.endpoint.trim_end_matches('/').to_owned(), None))
    }
}
fn authorize(
    r: reqwest::RequestBuilder,
    provider: &str,
    key: Option<&str>,
) -> reqwest::RequestBuilder {
    match (provider, key) {
        ("claude", Some(k)) => r.bearer_auth(k).header("anthropic-version", "2026-10-21"),
        ("openai-cloud", Some(k)) => r.bearer_auth(k),
        _ => r,
    }
}
async fn response(r: reqwest::RequestBuilder) -> Result<Value> {
    let r = r.send().await.map_err(|e| if e.is_timeout() {
        Error(StatusCode::GATEWAY_TIMEOUT, "AI-sökningen tog för lång tid. Prova en mer avgränsad fråga.")
    } else { api_error() })?;
    if !r.status().is_success() {
        return Err(match r.status().as_u16() {
            401 | 403 => Error(
                StatusCode::BAD_GATEWAY,
                "AI-tjänsten nekade åtkomst. Kontrollera API-nyckel och behörigheter under Admin.",
            ),
            429 => Error(
                StatusCode::TOO_MANY_REQUESTS,
                "AI-tjänstens gräns är nådd. Kontrollera API-krediter eller försök senare.",
            ),
            _ => Error(
                StatusCode::BAD_GATEWAY,
                "AI-anropet misslyckades. Kontrollera modell och API-inställningar under Admin.",
            ),
        });
    }
    r.json().await.map_err(|_| api_error())
}
pub async fn models(a: &App, c: &features::Settings) -> Result<Vec<String>> {
    let (http, base, key) = connection(a, c).await?;
    let suffix = if c.provider == "ollama" {
        "/api/tags"
    } else {
        "/models"
    };
    let v = response(authorize(
        http.get(format!("{base}{suffix}")),
        &c.provider,
        key.as_deref(),
    ))
    .await?;
    let (field, id) = if c.provider == "ollama" {
        ("models", "name")
    } else {
        ("data", "id")
    };
    Ok(v[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m[id].as_str().map(str::to_owned))
        .collect())
}
fn request_body(c: &features::Settings, m: &Value) -> (&'static str, Value) {
    let task: Value = m[1]["content"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
    let limit = task["limit"].as_u64().unwrap_or(6).clamp(1, 50);
    let allowed: Vec<Value> = task["candidates"].as_array().into_iter().flatten().filter_map(|v| v["id"].as_str().map(|id| json!(id))).collect();
    let id_schema = if allowed.is_empty() { json!({"type":"string"}) } else { json!({"type":"string","enum":allowed}) };
    match c.provider.as_str() {
        "claude" => (
            "/messages",
            json!({"model":c.model,"max_tokens":1400,"system":m[0]["content"],"messages":[m[1]]}),
        ),
        "openai-cloud" => (
            "/responses",
            json!({"model":c.model,"instructions":m[0]["content"],"input":m[1]["content"],"max_output_tokens":2400,"store":false}),
        ),
        "ollama" => (
            "/api/chat",
            json!({"model":c.model,"messages":m,"stream":false,"format":if m[0]["content"].as_str().unwrap_or("").contains("\"ids\"") {json!({"type":"object","properties":{"ids":{"type":"array","maxItems":limit,"items":id_schema},"reason":{"type":"string","maxLength":180},"search":{"type":"string","maxLength":1000}},"required":["ids","reason"],"additionalProperties":false})} else if m[0]["content"].as_str().unwrap_or("").starts_with("Interpret a bilingual movie/TV request.") {json!({"type":"object","properties":{"filters":crate::semantic::schema(),"queries":{"type":"array","maxItems":2,"items":{"type":"string"}},"wish":{"type":"string"}},"required":["filters","queries","wish"],"additionalProperties":false})} else if m[0]["content"]==crate::semantic::PLAN_SYSTEM {crate::semantic::schema()} else {json!("json")},"think":false,"keep_alive":"20m","options":{"num_ctx":if m[0]["content"]==crate::semantic::PLAN_SYSTEM{2048}else{8192},"num_predict":(limit*12+180).max(512),"temperature":if m[0]["content"]==crate::semantic::PLAN_SYSTEM{0.0}else{0.2}}}),
        ),
        _ => (
            "/chat/completions",
            json!({"model":c.model,"messages":m,"temperature":0.4,"max_tokens":700}),
        ),
    }
}
fn extract(provider: &str, v: &Value) -> String {
    match provider {
        "claude" => v["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| x["type"] == "text")
            .filter_map(|x| x["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        "openai-cloud" => v["output"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| x["type"] == "message")
            .flat_map(|x| x["content"].as_array().into_iter().flatten())
            .filter(|x| x["type"] == "output_text")
            .filter_map(|x| x["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        "ollama" => v["message"]["content"].as_str().unwrap_or("").into(),
        _ => v["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .into(),
    }
}
async fn complete_once(a: &App, c: &features::Settings, m: &Value) -> Result<String> {
    let (http, base, key) = connection(a, c).await?;
    let (suffix, body) = request_body(c, m);
    let v = response(
        authorize(
            http.post(format!("{base}{suffix}")),
            &c.provider,
            key.as_deref(),
        )
        .json(&body)
        .timeout(Duration::from_secs(if c.provider == "ollama" { 540 } else { 90 })),
    )
    .await?;
    crate::diagnostics::ai_usage(&v);
    Ok(extract(&c.provider, &v))
}
pub async fn complete(a: &App, c: &features::Settings, m: &Value) -> Result<String> {
    if !c.fallback { return complete_once(a,c,m).await; }
    // Bound the entire primary+secondary attempt to the existing 90-second budget.
    let first = tokio::time::timeout(Duration::from_secs(60), complete_once(a,c,m)).await;
    match first {
        Ok(Ok(text)) => Ok(text),
        failure => {
            let Some(other) = crate::ai_profiles::secondary(c).filter(|s| ready(a,s)) else {
                return failure.unwrap_or_else(|_| Err(api_error()));
            };
            tokio::time::timeout(Duration::from_secs(30), complete_once(a,&other,m)).await.unwrap_or_else(|_| Err(api_error()))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_schema_bounds_ids_and_explanation_before_generation() {
        let c = features::Settings {provider:"ollama".into(), ..Default::default()};
        let m = json!([{"role":"system","content":"Return JSON with \"ids\""},{"role":"user","content":json!({"limit":3,"candidates":[{"id":"42"},{"id":"73"}]}).to_string()}]);
        let (_, b) = request_body(&c, &m);
        assert_eq!(b["format"]["properties"]["ids"]["maxItems"],3);
        assert_eq!(b["format"]["properties"]["ids"]["items"]["enum"],json!(["42","73"]));
        assert_eq!(b["format"]["properties"]["reason"]["maxLength"],180);
    }
    #[test]
    fn cloud_contracts_and_multiblock_parsing() {
        let mut c = features::Settings {
            provider: "claude".into(),
            model: "selected-model".into(),
            ..Default::default()
        };
        let m = json!([{"role":"system","content":"rules"},{"role":"user","content":"wish"}]);
        let (path, b) = request_body(&c, &m);
        assert_eq!(path, "/messages");
        assert_eq!(b["system"], "rules");
        assert_eq!(b["messages"].as_array().unwrap().len(), 1);
        assert!(b.get("temperature").is_none());
        assert_eq!(
            extract(
                "claude",
                &json!({"content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"ok"}]})
            ),
            "ok"
        );
        c.provider = "ollama".into();
        let (path, b) = request_body(&c, &m);
        assert_eq!(path, "/api/chat");
        assert_eq!(b["think"], false);
        assert_eq!(b["options"]["num_ctx"], 8192);
        assert_eq!(b["options"]["num_predict"], 512);
        c.provider = "openai-cloud".into();
        let (path, b) = request_body(&c, &m);
        assert_eq!(path, "/responses");
        assert_eq!(b["store"], false);
        assert_eq!(b["input"], "wish");
        assert_eq!(
            extract(
                "openai-cloud",
                &json!({"output":[{"type":"reasoning"},{"type":"message","content":[{"type":"output_text","text":"ok"}]}]})
            ),
            "ok"
        );
    }
    #[tokio::test]
    async fn cloud_keys_are_isolated_private_and_cannot_use_custom_endpoint() {
        use std::os::unix::fs::PermissionsExt;
        let mut a = crate::tests::app();
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        Arc::get_mut(&mut a).unwrap().data = dir.clone();
        save_key(&a, "claude", "test-claude-secret").unwrap();
        save_key(&a, "openai-cloud", "test-openai-secret").unwrap();
        let c = features::Settings {
            provider: "claude".into(),
            endpoint: "http://127.0.0.1/steal".into(),
            model: "m".into(),
            ..Default::default()
        };
        let (_, base, key) = connection(&a, &c).await.unwrap();
        assert_eq!(base, "https://api.anthropic.com/v1");
        assert_eq!(key.unwrap(), "test-claude-secret");
        assert!(!key_status(&a).to_string().contains("secret"));
        assert_eq!(
            std::fs::metadata(dir.join("ai-keys.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        save_key(&a, "claude", "").unwrap();
        assert!(!ready(&a, &c));
        assert_eq!(key_status(&a)["openai-cloud"], true);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod hermes_tests {
 use super::*;
 #[tokio::test]
 async fn hermes_models_and_generation_use_local_openai_protocol() {
  let router=Router::new()
   .route("/v1/models",get(||async{Json(json!({"data":[{"id":"local-hermes"}]}))}))
   .route("/v1/chat/completions",post(|Json(v):Json<Value>|async move {
    assert_eq!(v["model"],"local-hermes");assert!(v["messages"].is_array());
    Json(json!({"choices":[{"message":{"content":"{\"ids\":[\"1\"]}"}}]}))
   }));
  let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let endpoint=format!("http://{}/v1/",listener.local_addr().unwrap());
  let server=tokio::spawn(async move{axum::serve(listener,router).await.unwrap()});
  let a=crate::tests::app();let mut c=features::Settings::default();c.provider="hermes".into();c.endpoint=endpoint;c.model="local-hermes".into();
  assert_eq!(models(&a,&c).await.unwrap(),vec!["local-hermes"]);
  assert_eq!(complete(&a,&c,&json!([{"role":"system","content":"test"},{"role":"user","content":"test"}])).await.unwrap(),"{\"ids\":[\"1\"]}");
  server.abort();
 }
}
