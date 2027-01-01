use super::*;
use std::path::Path as FilePath;
pub fn lock(dir:&FilePath)->std::io::Result<std::fs::File>{
 use std::os::unix::fs::OpenOptionsExt;
 let f=std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(dir.join(".instance.lock"))?;
 f.try_lock().map_err(std::io::Error::other)?;Ok(f)
}
pub fn command(dir:&FilePath,args:&[String])->bool{
 if args.first().map(String::as_str)==Some("check-config") {
  match installation::load(dir){Ok(Some(_))=>println!("Configuration is valid."),Ok(None)=>{eprintln!("Setup is not complete.");std::process::exit(1);},Err(_)=>{eprintln!("Configuration requires recovery. No data changed.");std::process::exit(1);}}return true;
 }
 if args.first().map(String::as_str)!=Some("restore-config"){return false;}
 let _lock=lock(dir).unwrap_or_else(|_|{eprintln!("Stop Filmtime before restoring configuration.");std::process::exit(1)});
 let result=(||->Result<()> {
  let input=args.get(1).ok_or(Error(StatusCode::BAD_REQUEST,"Provide the absolute path to the saved installation.json."))?;
  if !FilePath::new(input).is_absolute(){return Err(Error(StatusCode::BAD_REQUEST,"Use an absolute input path."));}
  let bytes=std::fs::read(input).map_err(|_|upstream())?;let v:Value=serde_json::from_slice(&bytes).map_err(|_|upstream())?;
  installation::validate(&v)?;
  if let Ok(Some(current))=installation::load(dir){if current["plex"]["machine"]!=v["plex"]["machine"]{return Err(Error(StatusCode::CONFLICT,"Restoring another Plex server requires a separate data volume."));}}
  ai::private_write(&dir.join("installation.json"),&v)?;Ok(())
 })();
 match result{Ok(())=>println!("Configuration restored atomically. Start Filmtime to verify connections."),Err(_)=>{eprintln!("Restore failed. Existing data was not changed; verify input schema and server identity.");std::process::exit(1);}}true
}
#[cfg(test)]mod tests{
 use super::*;
 #[test]fn a_second_instance_cannot_lock_the_same_data_volume(){let p=std::env::temp_dir().join(Uuid::new_v4().to_string());std::fs::create_dir(&p).unwrap();let first=lock(&p).unwrap();assert!(lock(&p).is_err());drop(first);assert!(lock(&p).is_ok());std::fs::remove_dir_all(p).unwrap();}
}
