use super::*;

pub const PLAN_SYSTEM:&str=include_str!("plan-system.txt");
pub fn schema()->Value{serde_json::from_str(include_str!("plan-schema.json")).unwrap()}
fn invalid_plan()->Error {Error(StatusCode::BAD_GATEWAY,"AI:n kunde inte tolka sökningen säkert. Försök formulera om den.")}
// Known people and explicit numeric bounds can be resolved without generation.
pub(crate) fn direct_people_query(rows:&[Value],query:&str)->bool {
 let mut q=format!(" {} ",query.to_lowercase().replace(',',"."));let mut found=false;
 for m in rows {for field in ["cast","directors","writers"] {for name in m[field].as_array().into_iter().flatten().filter_map(Value::as_str) {
  let needle=format!(" {} ",name.to_lowercase());
  if name.split_whitespace().count()>1 && q.contains(&needle) {q=q.replace(&needle," ");found=true;}
 }}}
 if !found {return false;}
 let words:Vec<_>=q.split_whitespace().collect();let mut i=0;
 while i<words.len() {
  if words[i]=="imdb" {
   if i+2>=words.len() || ![">",">=","över","over","minst","atleast","<","<=","under","högst"].contains(&words[i+1]) || words[i+2].parse::<f64>().ok().is_none_or(|n|!(0.0..=10.0).contains(&n)){return false;}
   i+=3;
  }else if ["från","from","efter","after","före","before","till","until"].contains(&words[i]) {
   if words.get(i+1).and_then(|n|n.parse::<u64>().ok()).is_none_or(|n|!(1880..=2200).contains(&n)){return false;}
   i+=2;
  }else if ["film","filmer","movie","movies","films","series","tv","serier","show","shows","me","visa","en","ett","a","med","with","starring","featuring","regi","av","director","directed","by","manus","written","and","och","or","eller","utan","without","not","inte"].contains(&words[i]) {i+=1;}else{return false;}
 }
 true
}
fn needs_plan(rows:&[Value],query:&str)->bool {
 let q=format!(" {} ",crate::film_search::normalized(query));
 if query.chars().any(|c|c.is_ascii_digit()){return true;}
 if ["med","with","starring","featuring","regi","director","directed","manus","writer","written","genre","genres","language","sprak","svensk","swedish","english","engelsk","country","land","studio","collection","samling","imdb","rating","betyg","not","inte","utan","without","no","comedy","comedies","komedi","komedier","drama","action","horror","skrack","thriller","animation","animated","animerat","documentary","dokumentar","fantasy","romance","romantik","adventure","aventyr","family","familj","sci fi","science fiction","crime","kriminal"].iter().any(|w|q.contains(&format!(" {w} "))){return true;}
 rows.iter().any(|m|["cast","directors","writers"].iter().any(|field|m[*field].as_array().into_iter().flatten().filter_map(Value::as_str).any(|n|q.contains(&format!(" {} ",crate::film_search::normalized(n))))))
}
pub fn filters(raw:&Value,query:&str)->Result<Value>{
 let object=raw.as_object().ok_or_else(invalid_plan)?;
 let mut clauses=Vec::new();
 let q=crate::film_search::normalized(query);
 for (key,value) in object {
  let (field,op)=match key.as_str(){
   "cast"=>("cast","contains"),"excludeCast"=>("cast","not_contains"),
   "directors"=>("directors","contains"),"excludeDirectors"=>("directors","not_contains"),
   "writers"=>("writers","contains"),"genres"=>("genres","contains"),"excludeGenres"=>("genres","not_contains"),
   "countries"=>("countries","contains"),"language"=>("language","contains"),"studio"=>("studio","contains"),
   "title"=>("title","contains"),"minYear"=>("year","gte"),"maxYear"=>("year","lte"),
   "minRating"=>("imdbRating","gte"),"maxRating"=>("imdbRating","lte"),_=>return Err(invalid_plan())
  };
  let values=if ["year","imdbRating"].contains(&field){
   if !value.is_number(){return Err(invalid_plan());}
   if !query.replace(',',".").contains(&value.to_string()){continue;}
   vec![value.clone()]
  }else if field=="title" {vec![value.clone()]}else{value.as_array().cloned().ok_or_else(invalid_plan)?};
  if values.is_empty(){continue;}
  if ["cast","directors","writers","title"].contains(&field){
   // Ignore invented named entities; all retained names must be in the request.
   let grounded:Vec<_>=values.into_iter().filter(|v|v.as_str().is_some_and(|v|!v.is_empty()&&q.contains(&crate::film_search::normalized(v)))).collect();
   if grounded.is_empty(){return Err(invalid_plan());}
   if !grounded.is_empty(){clauses.push(json!({"field":field,"op":op,"values":grounded}));}
  }else if field=="genres" {
   // A model may suggest a genre for retrieval, but cannot turn inferred mood
   // into a hard filter that removes otherwise suitable titles.
   let grounded:Vec<_>=values.into_iter().filter(|v|v.as_str().is_some_and(|v|genre_explicit(v,query) && (op=="not_contains" || !tone_only_genre(v,query)))).collect();
   if !grounded.is_empty(){clauses.push(json!({"field":field,"op":op,"values":grounded}));}
  }else{clauses.push(json!({"field":field,"op":op,"values":values}));}
 }
 let plan=json!({"where":clauses});
 if !clauses.is_empty(){crate::all_movies::validate(&plan)?;}
 Ok(plan)
}
fn enabled(a:&App)->bool { a.data.join("index-key").exists() }
async fn request(a:&App,path:&str,body:Value)->Result<Value> {
 let key=std::fs::read_to_string(a.data.join("index-key")).map_err(|_|upstream())?;
 let v=a.http.post(format!("http://filmtime-index:8111/{path}")).header("X-Index-Key",key.trim()).timeout(Duration::from_secs(90)).json(&body).send().await.map_err(|_|upstream())?.error_for_status().map_err(|_|upstream())?.json().await.map_err(|_|upstream())?;
 Ok(v)
}
pub async fn publish(a:&App,s:&Session,rows:&[Value]) {
 if !enabled(a) { return; }
 let mut rows:Vec<Value>=rows.iter().map(crate::film_search::metadata).collect();
 crate::film_search::attach(a,s,&mut rows);
 for m in &mut rows { m.as_object_mut().unwrap().remove("_searchText"); }
 let result=request(a,"sync",json!({"movies":rows,"machine":a.machine})).await;
 let _=ai::private_write(&a.data.join("semantic-sync.json"),&json!({"updated":features::now(),"error":result.is_err()}));
}
pub async fn status(a:&App)->Option<Value> {
 if !enabled(a) { return None; }
 request(a,"status",json!({})).await.ok()
}
fn clean(mut rows:Vec<Value>)->Vec<Value> {
 for m in &mut rows { m.as_object_mut().unwrap().remove("_searchText"); }
 rows
}
pub fn guide_genres(index:usize)->&'static [&'static str] {
 match index {1=>&["Comedy"],2=>&["Thriller","Crime"],3=>&["Drama"],4=>&["Science Fiction","Sci-Fi & Fantasy","Fantasy"],5=>&["Action","Adventure","Action & Adventure"],6=>&["Family","Kids"],_=>&[]}
}
pub fn filter_guide(rows:&mut Vec<Value>,genre:usize) {
 let allowed=guide_genres(genre);
 if !allowed.is_empty() { rows.retain(|m| {
  let tagged=m["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|g|allowed.contains(&g));
  // The combined sci-fi/fantasy category also uses precise catalog keywords.
  // This includes e.g. Middle-earth titles whose Plex listing only has Action/Adventure.
  let keywords:Vec<String>=m["keywords"].as_array().into_iter().flatten().filter_map(Value::as_str).map(crate::film_search::normalized).collect();
  tagged || (genre==4 && keywords.iter().any(|k|["magic","wizard","wizards","middle earth","elf","elves","time travel","space travel","space opera","alien invasion","cyberpunk"].contains(&k.as_str())))
 }); }
}
pub async fn rank(a:&App,rows:&mut [Value],query:&str)->bool {
 let ids:Vec<_>=rows.iter().filter_map(|m|m["id"].as_str()).collect();
 let Ok(scores)=request(a,"search",json!({"query":query,"ids":ids,"machine":a.machine})).await else {return false};
 let mut semantic:Vec<_>=rows.iter().filter_map(|m|m["id"].as_str().and_then(|id|scores["scores"][id].as_f64().map(|score|(id.to_owned(),score)))).collect();
 if semantic.len()*100 < rows.len()*90 { semantic.clear(); }
 semantic.sort_by(|x,y|y.1.total_cmp(&x.1));
 let positions:HashMap<_,_>=semantic.iter().enumerate().map(|(i,(id,_))|(id.clone(),i)).collect();
 rows.sort_by_cached_key(|m|std::cmp::Reverse(crate::film_search::score(m,query)));
 let heuristic:HashMap<_,_>=rows.iter().enumerate().filter(|(_,m)|crate::film_search::score(m,query)>0).filter_map(|(i,m)|m["id"].as_str().map(|s|(s.to_owned(),i))).collect();
 let mut bm25:Vec<_>=scores["lexical"].as_object().into_iter().flatten().filter_map(|(id,v)|v.as_f64().filter(|v|*v>0.0).map(|v|(id.clone(),v))).collect();
 bm25.sort_by(|a,b|b.1.total_cmp(&a.1));
 let lexical:HashMap<_,_>=bm25.iter().enumerate().map(|(i,(id,_))|(id.clone(),i)).collect();
 rows.sort_by(|x,y| {
  let value=|m:&Value|{let id=m["id"].as_str().unwrap_or("");lexical.get(id).map(|p|1.0/(60.0+*p as f64)).unwrap_or(0.0)+heuristic.get(id).map(|p|0.5/(60.0+*p as f64)).unwrap_or(0.0)+positions.get(id).map(|p|1.0/(60.0+*p as f64)).unwrap_or(0.0)};
  value(y).total_cmp(&value(x)).then_with(||x["id"].as_str().cmp(&y["id"].as_str()))
 });
 true
}
// Guide is entirely metadata driven: no language model, embedding service or AI slot.
pub fn guide_score(m:&Value,mood:usize)->f64 {
 let genres:Vec<&str>=m["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
 let preferred:&[&str]=match mood {0=>&["Comedy","Family","Kids"],1=>&["Thriller","Mystery","Crime"],2=>&["Drama","Romance","Documentary"],_=>&["Adventure","Fantasy","Science Fiction","Sci-Fi & Fantasy","Action & Adventure"]};
 let tags=crate::film_search::normalized(&format!("{} {}",m["summary"].as_str().unwrap_or(""),m["keywords"]));
 let words:&[&str]=match mood {0=>&["friendship","humor","comedy","vanskap","uplifting","feel good"],1=>&["mystery","investigation","conspiracy","mysterium"],2=>&["family","relationship","grief","identity","familj"],_=>&["journey","quest","space","magic","aventyr"]};
 let genre_score=genres.iter().filter(|g|preferred.contains(g)).count() as f64*4.0;
 let penalty=if mood==0 && genres.contains(&"Horror"){10.0}else{0.0};
 genre_score+words.iter().filter(|w|tags.contains(**w)).count() as f64+m["imdbRating"].as_f64().unwrap_or(5.0)/5.0-penalty
}
pub async fn guide(_a:&App,mut rows:Vec<Value>,genre:usize,mood:usize,wanted:usize)->Result<Json<Value>> {
 filter_guide(&mut rows,genre);
 rows.sort_by(|x,y|guide_score(y,mood).total_cmp(&guide_score(x,mood)).then_with(||x["id"].as_str().cmp(&y["id"].as_str())));
 rows.truncate(wanted);
 Ok(Json(json!({"movies":clean(rows),"reason":"","retrieval":"metadata-guide"})))
}
pub async fn local(a:&App,c:&features::Settings,session:&Session,mut rows:Vec<Value>,query:&str,wanted:usize)->Result<Json<Value>> {
 // Cache query interpretation, never results/permissions: metadata is checked anew.
 type Cache=Mutex<HashMap<String,(Instant,Value)>>;
 static CACHE:std::sync::OnceLock<Cache>=std::sync::OnceLock::new();
 let cache=CACHE.get_or_init(||Mutex::new(HashMap::new()));
 let key=format!("{}|{}|{}|{}|{}",a.machine,session.user_id,c.endpoint,c.model,query);
 let hit=cache.lock().unwrap().get(&key).filter(|(at,_)|at.elapsed()<Duration::from_secs(1800)).map(|(_,v)|v.clone());
 let plan=if direct_people_query(&rows,query) || !needs_plan(&rows,query) {json!({"where":[]})} else if let Some(v)=hit {v} else {
  let messages=json!([{"role":"system","content":PLAN_SYSTEM},{"role":"user","content":query}]);
  let reply=ai::complete(a,c,&messages).await?;
  let raw:Value=serde_json::from_str(reply.trim()).map_err(|_|Error(StatusCode::BAD_GATEWAY,"AI:n gav ett ogiltigt svar. Försök igen."))?;
  let parsed=filters(&raw,query)?;
  let clauses=parsed["where"].as_array().ok_or_else(invalid_plan)?;
  if !clauses.is_empty(){crate::all_movies::validate(&parsed)?;}
  let mut entries=cache.lock().unwrap();entries.retain(|_,(at,_)|at.elapsed()<Duration::from_secs(1800));if entries.len()>=128{entries.clear();}entries.insert(key,(Instant::now(),parsed.clone()));parsed
 };
 rows.retain(|m|crate::all_movies::matches(m,&plan)&&crate::search_constraints::matches(m,query));
 crate::film_search::people_filter(&mut rows,query);
 if !rows.is_empty() && !rank(a,&mut rows,query).await {return Err(Error(StatusCode::SERVICE_UNAVAILABLE,"Sökindexet kunde inte nås. Försök igen snart."));}
 rows.truncate(wanted);
 Ok(Json(json!({"movies":clean(rows),"reason":"Förslag utifrån dina önskemål.","retrieval":"indexed"})))
}
#[cfg(test)]
mod tests {
 use super::*;
 #[test] fn pure_plot_queries_use_multilingual_embeddings_without_generation() {
  let rows=vec![json!({"cast":["Tom Hanks"]})];
  for q in ["A suspenseful story about space travel","En spännande berättelse om rymdresor"] {assert!(!needs_plan(&rows,q));}
  for q in ["starring Unknown Person","Tom Hanks in space","drama but not animated","from 2000","IMDb over 7.5"] {assert!(needs_plan(&rows,q));}
 }
 #[test] fn direct_credit_queries_keep_numeric_operators_and_do_not_swallow_plot_requests() {
  let rows=vec![json!({"cast":["Tom Hanks"]})];
  for q in ["Filmer med Tom Hanks från 2000 IMDb över 6.5 ","Movies with Tom Hanks from 2000 IMDb > 7.5","Tom Hanks"] {assert!(direct_people_query(&rows,q),"{q}");}
  for q in ["Tom Hanks IMDb 8","Tom Hanks in space","starring Unknown Person","Tom Hanks from yesterday","Tom Hanks IMDb > 12"] {assert!(!direct_people_query(&rows,q),"{q}");}
 }
 #[test] fn planner_filters_are_grounded_and_do_not_create_titles() {
  let p=filters(&json!({"cast":["Tom Hanks"],"minYear":2000}),"Filmer med Tom Hanks från 2000").unwrap();
  assert!(crate::all_movies::matches(&json!({"cast":["Tom Hanks"],"year":2001}),&p));
  assert!(!crate::all_movies::matches(&json!({"cast":["Someone Else"],"year":2001}),&p));
  assert!(filters(&json!({"title":"The Departed"}),"Filmer med Tom Hanks").is_err());
  let p=filters(&json!({"excludeCast":["Tom Cruise"],"minRating":7.5}),"without Tom Cruise IMDb over 7.5").unwrap();
  assert!(!crate::all_movies::matches(&json!({"cast":["Tom Cruise"],"imdbRating":8.0}),&p));
  assert_eq!(filters(&json!({}),"En berättelse om rymdskepp").unwrap()["where"],json!([]));
  assert!(filters(&json!({"apiKey":["secret"]}),"anything").is_err());
 }
 #[test] fn guide_uses_precise_keywords_without_inventing_categories_from_plot_words() {
  let mut rows=vec![json!({"id":"1","genres":["Adventure","Action"],"keywords":["middle-earth"]}),json!({"id":"2","genres":["Drama"],"summary":"An ordinary day feels like magic"}),json!({"id":"3","genres":["Comedy"],"keywords":["time travel"]})];
  filter_guide(&mut rows,4);assert_eq!(rows.iter().map(|m|m["id"].as_str().unwrap()).collect::<Vec<_>>(),vec!["1","3"]);
 }
 #[test] fn guide_keeps_only_requested_genres_and_returns_full_count() {
  let mut rows:Vec<_>=(0..12).map(|i|json!({"id":i.to_string(),"kind":"show","genres":[if i<8{"Drama"}else{"Comedy"}]})).collect();
  filter_guide(&mut rows,3);assert_eq!(rows.len(),8);rows.truncate(6);assert_eq!(rows.len(),6);
  assert!(rows.iter().all(|m|m["genres"][0]=="Drama"));
 }
}
#[cfg(test)]
mod benchmark_filters {
 use super::*;
 #[test] fn bilingual_movie_tv_constraint_matrix_120_cases() {
  for kind in ["movie","show"] {for language in ["sv","en"] {for i in 0..30 {
   let year=1990+i;let q=if language=="sv"{format!("med Tom Hanks från {year} IMDb minst 7.5 utan Tom Cruise")}else{format!("with Tom Hanks from {year} IMDb at least 7.5 without Tom Cruise")};
   let plan=filters(&json!({"cast":["Tom Hanks"],"excludeCast":["Tom Cruise"],"minYear":year,"minRating":7.5}),&q).unwrap();
   let good=json!({"id":"1","kind":kind,"year":year,"imdbRating":8.0,"cast":["Tom Hanks"]});
   assert!(crate::all_movies::matches(&good,&plan));
   for field in ["year","imdbRating","cast"] {let mut bad=good.clone();bad[field]=match field{"year"=>json!(year-1),"imdbRating"=>json!(6.0),_=>json!(["Tom Hanks","Tom Cruise"])};assert!(!crate::all_movies::matches(&bad,&plan));}
  }}}
 }
}

// Descriptions such as "a fantasy world" and "a romantic story" are
// semantic wishes, not requirements that Plex supplied a particular tag.
// A direct category name, "only", or explicit genre/category wording is strict.
// Negative genres stay strict independently; reranking always sees the full wish.
fn tone_only_genre(genre:&str,query:&str)->bool {
 let normalized=crate::film_search::normalized(query);
 let q=format!(" {normalized} ");
 if normalized==crate::film_search::normalized(genre) || (normalized.split_whitespace().count()==1 && genre_explicit(genre,query)) {return false;}
 !["genre","genres","genren","genrer","kategori","kategorin","category","only","endast","bara"]
  .iter().any(|word|q.contains(&format!(" {word} ")))
}
fn genre_explicit(genre:&str,query:&str)->bool {
 let q=format!(" {} ",crate::film_search::normalized(query));
 let g=crate::film_search::normalized(genre);
 let synonyms:&[&str]=match g.as_str(){
  "comedy"=>&["comedy","comedies","komedi","komedier"],
  "horror"=>&["horror","skrack","skrackfilm","skrackfilmer"],
  "science fiction"|"sci fi"=>&["science fiction","sci fi","scifi"],
  "adventure"=>&["adventure","aventyr","aventyrsfilm"],
  "animation"=>&["animation","animated","animerat","animerad","tecknat"],
  "romance"=>&["romance","romantik","romantisk","romantic"],
  "documentary"=>&["documentary","documentaries","dokumentar","dokumentarer"],
  "crime"=>&["crime","kriminal","kriminalfilm"],
  "family"=>&["family","familjefilm","familjeserie"],
  "war"=>&["war","krigsfilm","krigsfilmer","krig"],
  _=>&[],
 };
 q.contains(&format!(" {g} "))||synonyms.iter().any(|s|q.contains(&format!(" {s} ")))
}
#[cfg(test)] mod genre_grounding_tests {
 use super::*;
 #[test] fn romantic_tone_is_not_a_required_plex_tag_but_explicit_genres_and_exclusions_remain(){
  for query in ["A romantic story about time travel","En romantisk berättelse om tidsresor"] {
   let plan=filters(&json!({"genres":["Romance"]}),query).unwrap();
   assert!(crate::all_movies::matches(&json!({"genres":["Comedy","Drama"]}),&plan));
  }
  for query in ["A fellowship in a fantasy world","En resa genom en fantasivärld"] {
   let plan=filters(&json!({"genres":["Fantasy"]}),query).unwrap();
   assert!(crate::all_movies::matches(&json!({"genres":["Adventure","Action"]}),&plan));
  }
  for query in ["Comedy","Komedi"] {
   let plan=filters(&json!({"genres":["Comedy"]}),query).unwrap();
   assert!(!crate::all_movies::matches(&json!({"genres":["Drama"]}),&plan));
  }
  let strict=filters(&json!({"genres":["Fantasy"]}),"Only fantasy movies").unwrap();
  assert!(!crate::all_movies::matches(&json!({"genres":["Action"]}),&strict));
  let explicit=filters(&json!({"genres":["Romance"]}),"Movies in the romance genre").unwrap();
  assert!(!crate::all_movies::matches(&json!({"genres":["Drama"]}),&explicit));
  let exclude=filters(&json!({"excludeGenres":["Romance"]}),"Nothing romantic").unwrap();
  assert!(!crate::all_movies::matches(&json!({"genres":["Romance"]}),&exclude));
 }
 #[test] fn model_inferred_genres_cannot_narrow_plot_requests(){
  let p=filters(&json!({"genres":["Action","Thriller"],"excludeGenres":["Comedy"]}),"En spännande serie om spioner och lojalitetskonflikter, inte en komedi").unwrap();
  assert_eq!(p["where"].as_array().unwrap().len(),1);assert_eq!(p["where"][0]["op"],"not_contains");
  assert!(crate::all_movies::matches(&json!({"genres":["Drama","Crime"]}),&p));
  assert!(!crate::all_movies::matches(&json!({"genres":["Comedy"]}),&p));
  let p=filters(&json!({"genres":["Thriller"]}),"Only thriller series").unwrap();assert_eq!(p["where"].as_array().unwrap().len(),1);
 }
}
