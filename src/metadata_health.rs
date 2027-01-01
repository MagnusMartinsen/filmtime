use super::*;
fn issues(a:&App,m:&Value)->Vec<&'static str>{
 let mut out=Vec::new();
 if m["summary"].as_str().is_none_or(|s|s.trim().is_empty()){out.push("summary");}
 if m["imdbRating"].as_f64().is_none_or(|v|v<=0.0){out.push("rating");}
 if m["genres"].as_array().is_none_or(|v|v.is_empty()){out.push("genres");}
 if m["cast"].as_array().is_none_or(|v|v.is_empty()){out.push("cast");}
 if !crate::poster_library::fresh(a,m,false){out.push("poster");}
 if !crate::poster_library::fresh(a,m,true){out.push("detailPoster");}
 if let Some(id)=m["tmdbId"].as_str().filter(|s|key_ok(s)) {
  for (lang,code) in [("sv","sv"),("en","en")] {
   let file=a.data.join(format!("popup-{}-{id}-{lang}.json",if m["kind"]=="show"{"tv"}else{"movie"}));
   if json_cache::read(&file).is_none_or(|v|v["overview"].as_str().is_none_or(|s|s.trim().is_empty())){out.push(code);}
  }
 }else{out.push("tmdb");}
 out
}
pub async fn get(State(a):State<App>,Query(q):Query<HashMap<String,String>>,h:HeaderMap)->Result<Json<Value>> {
 features::admin(&a,&h)?;
 let kind=q.get("kind").cloned().unwrap_or("movie".into());if !["movie","show"].contains(&kind.as_str()){return Err(Error(StatusCode::BAD_REQUEST,"Ogiltig bibliotekstyp."));}
 let page=q.get("page").and_then(|s|s.parse::<usize>().ok()).unwrap_or(0).min(2000);
 let data=movies(State(a.clone()),Query(HashMap::new()),h).await?.0;
 tokio::task::spawn_blocking(move||{
  let mut entries=Vec::new();let mut total=0;
  for m in data["movies"].as_array().into_iter().flatten().filter(|m|m["kind"]==kind){total+=1;let missing=issues(&a,m);if !missing.is_empty(){entries.push(json!({"id":m["id"],"title":m["title"],"year":m["year"],"issues":missing}));}}
  entries.sort_by(|a,b|a["title"].as_str().cmp(&b["title"].as_str()));let affected=entries.len();
  Json(json!({"kind":kind,"total":total,"affected":affected,"page":page,"rows":entries.into_iter().skip(page*50).take(50).collect::<Vec<_>>()}))
 }).await.map_err(|_|upstream())
}
pub async fn repair(State(a):State<App>,Path(key):Path<String>,h:HeaderMap)->Result<Json<Value>> {
 features::admin(&a,&h)?;
 if !key_ok(&key){return Err(Error(StatusCode::BAD_REQUEST,"Ogiltig titel."));}
 static SLOT:tokio::sync::Semaphore=tokio::sync::Semaphore::const_new(1);
 let _permit=SLOT.try_acquire().map_err(|_|Error(StatusCode::TOO_MANY_REQUESTS,"En cacheuppdatering pågår redan."))?;
 let data=movies(State(a.clone()),Query(HashMap::new()),h.clone()).await?.0;
 let m=data["movies"].as_array().into_iter().flatten().find(|m|m["id"]==key).cloned().ok_or(Error(StatusCode::NOT_FOUND,"Titeln finns inte i ditt bibliotek."))?;
 let (_,s)=authenticated(&a,&h)?;let mut result=json!({"id":key,"sv":false,"en":false});
 if let Some(id)=m["tmdbId"].as_str().filter(|id|key_ok(id)) {
  for lang in ["sv","en"] {let d=crate::popup::refresh_description(&a,if m["kind"]=="show"{"tv"}else{"movie"},id,lang,true).await;result[lang]=json!(d["_repairSucceeded"]==true&&d["overview"].as_str().is_some_and(|s|!s.trim().is_empty()));}
 }
 for (detail,field) in [(false,"poster"),(true,"detailPoster")] {
  let ok=cached_poster_size(a.clone(),s.clone(),HeaderMap::new(),key.clone(),detail).await.is_ok()&&crate::poster_library::fresh(&a,&m,detail);
  result[field]=json!(ok);
 }
 result["remaining"]=json!(issues(&a,&m));Ok(Json(result))
}
#[cfg(test)] mod tests {
 use super::*;
 #[tokio::test] async fn admin_required_for_audit_and_repair(){let a=crate::tests::app();assert!(get(State(a.clone()),Query(HashMap::new()),HeaderMap::new()).await.is_err());assert!(repair(State(a),Path("1".into()),HeaderMap::new()).await.is_err());}
 #[test] fn missing_fields_are_explicit(){let a=crate::tests::app();let found=issues(&a,&json!({"id":"missing-test","kind":"show"}));for k in ["summary","rating","genres","cast","poster","detailPoster","tmdb"]{assert!(found.contains(&k));}}
}
