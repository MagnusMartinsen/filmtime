use super::*;
fn defaults()->Value{json!({"primary":"#f6ebed","hover":"#b31c2d","selected":"#c91f32"})}
pub async fn get_theme(State(a):State<App>,h:HeaderMap)->Result<Json<Value>> {
 authenticated(&a,&h)?;
 Ok(Json(std::fs::read(a.data.join("theme.json")).ok().and_then(|b|serde_json::from_slice(&b).ok()).unwrap_or_else(defaults)))
}
pub async fn save_theme(State(a):State<App>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>> {
 features::admin(&a,&h)?;let mut clean=defaults();
 for k in ["primary","hover","selected"] {let s=v[k].as_str().ok_or_else(upstream)?;if s.len()!=7||!s.starts_with('#')||!s[1..].bytes().all(|c|c.is_ascii_hexdigit()){return Err(Error(StatusCode::BAD_REQUEST,"Ogiltig färg."));}clean[k]=json!(s);}
 ai::private_write(&a.data.join("theme.json"),&clean)?;Ok(Json(clean))
}
