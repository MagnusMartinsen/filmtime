use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
static REQUESTS: AtomicU64 = AtomicU64::new(0);
static FAILURES: AtomicU64 = AtomicU64::new(0);
static MS: AtomicU64 = AtomicU64::new(0);
static SLOW: AtomicU64 = AtomicU64::new(0);
pub fn record(elapsed: u64, status: u16) {
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    MS.fetch_add(elapsed, Ordering::Relaxed);
    if status >= 500 {
        FAILURES.fetch_add(1, Ordering::Relaxed);
    }
    if elapsed > 1000 {
        SLOW.fetch_add(1, Ordering::Relaxed);
    }
}
pub async fn get(State(a): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    features::admin(&a, &h)?;
    let mut jobs = json!({});
    for name in [
        "description-cache-status",
        "poster-library-status",
        "poster-popup-status",
        "cache-maintenance-status",
        "library-service",
    ] {
        if let Some(v) = json_cache::read(&a.data.join(format!("{name}.json"))) {
            let mut safe = json!({});
            for k in [
                "updated",
                "attemptedAt",
                "total",
                "cached",
                "failed",
                "missing",
                "running",
                "removed",
                "bytes",
            ] {
                if let Some(value) = v.get(k) {
                    safe[k] = value.clone()
                }
            }
            safe["hasError"] = json!(v["error"].is_string());
            jobs[name] = safe;
        }
    }
    if let Some(v)=crate::semantic::status(&a).await {
        jobs["semantic-index"]=json!({"total":v["chunks"],"cached":v["indexed"],"running":v["indexed"]!=v["chunks"],"hasError":v["state"]["worker"]["error"]==true || json_cache::read(&a.data.join("semantic-sync.json")).is_some_and(|s|s["error"]==true),"updated":v["state"]["sync"]["updated"],"documents":v["documents"]});
    } else if a.data.join("index-key").exists() {jobs["semantic-index"]=json!({"hasError":true});}
    let count = REQUESTS.load(Ordering::Relaxed);
    Ok(Json(
        json!({"aiCalls":AI_CALLS.load(Ordering::Relaxed),"aiTokens":AI_TOKENS.load(Ordering::Relaxed),"requests":count,"serverErrors":FAILURES.load(Ordering::Relaxed),"slowRequests":SLOW.load(Ordering::Relaxed),"meanMs":MS.load(Ordering::Relaxed)/count.max(1),"jobs":jobs}),
    ))
}
static AI_CALLS: AtomicU64 = AtomicU64::new(0);
static AI_TOKENS: AtomicU64 = AtomicU64::new(0);
pub fn ai_usage(v: &Value) {
    AI_CALLS.fetch_add(1, Ordering::Relaxed);
    let usage = &v["usage"];
    let tokens = usage["total_tokens"].as_u64().unwrap_or_else(|| {
        usage["input_tokens"].as_u64().unwrap_or(0) + usage["output_tokens"].as_u64().unwrap_or(0)
    });
    AI_TOKENS.fetch_add(tokens, Ordering::Relaxed);
}
