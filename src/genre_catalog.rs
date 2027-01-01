//! Small shared genre lookup from already cached integration metadata.
//! No user history, paths, credentials, or full upstream records are retained.
use super::*;
use std::{path::PathBuf,time::SystemTime};
type Index=HashMap<String,Vec<String>>;
type Entry=((SystemTime,u64),Arc<Index>);
fn lookup(path:PathBuf,array:&str)->Option<Arc<Index>> {
 static CACHE:std::sync::OnceLock<Mutex<HashMap<PathBuf,Entry>>>=std::sync::OnceLock::new();
 let cache=CACHE.get_or_init(||Mutex::new(HashMap::new()));
 let stat=std::fs::metadata(&path).ok()?;let stamp=(stat.modified().ok()?,stat.len());
 if let Some((old,index))=cache.lock().unwrap().get(&path) {if *old==stamp{return Some(index.clone());}}
 let data:Value=serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
 let mut index=Index::new();
 for row in data[array].as_array().into_iter().flatten() {
  let Some(id)=row["imdbId"].as_str().filter(|s|s.strip_prefix("tt").is_some_and(|s|!s.is_empty()&&s.bytes().all(|c|c.is_ascii_digit()))) else {continue};
  let genres:Vec<String>=row["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s|!s.is_empty()&&s.len()<100).take(30).map(str::to_owned).collect();
  if !genres.is_empty(){index.insert(id.into(),genres);}
 }
 let index=Arc::new(index);let mut cached=cache.lock().unwrap();
 if cached.len()>=4 {cached.clear();}
 cached.insert(path,(stamp,index.clone()));Some(index)
}
fn apply(m:&mut Value,index:&Index) {
 let Some(extra)=m["imdbId"].as_str().and_then(|id|index.get(id)) else{return};
 let mut genres:Vec<String>=m["genres"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
 for genre in extra {if !genres.iter().any(|g|g.eq_ignore_ascii_case(genre)){genres.push(genre.clone());}}
 m["genres"]=json!(genres);
}
pub fn enrich(a:&App,rows:&mut [Value]) {
 let films=installation::source(a,"movie-info-source.json").and_then(|_|lookup(a.data.join("radarr-metadata.json"),"movies"));
 let shows=installation::source(a,"series-info-source.json").and_then(|_|lookup(a.data.join("sonarr-metadata.json"),"series"));
 for m in rows {if let Some(index)=if m["kind"]=="show" {shows.as_ref()} else {films.as_ref()} {apply(m,index);}}
}
#[cfg(test)] mod tests {
 use super::*;
 #[test] fn exact_identity_union_and_atomic_cache_refresh_for_both_media_types(){
  let dir=std::env::temp_dir().join(Uuid::new_v4().to_string());std::fs::create_dir(&dir).unwrap();
  for array in ["movies","series"] {
   let path=dir.join(format!("{array}.json"));
   ai::private_write(&path,&json!({array:[{"imdbId":"tt123","genres":["Fantasy","Action"],"path":"private","token":"private"}]})).unwrap();
   let index=lookup(path.clone(),array).unwrap();let mut m=json!({"imdbId":"tt123","genres":["Adventure","Action"]});apply(&mut m,&index);
   assert_eq!(m["genres"],json!(["Adventure","Action","Fantasy"]));assert!(m.get("token").is_none());assert!(m.get("path").is_none());
   let mut other=json!({"imdbId":"tt999","genres":["Drama"]});apply(&mut other,&index);assert_eq!(other["genres"],json!(["Drama"]));
   ai::private_write(&path,&json!({array:[{"imdbId":"tt123","genres":["Romance","Comedy"]}]})).unwrap();
   assert_eq!(lookup(path,array).unwrap()["tt123"],vec!["Romance","Comedy"]);
  }
  std::fs::remove_dir_all(dir).unwrap();
 }
}
