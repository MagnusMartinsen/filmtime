//! Bounded parsed-JSON cache; file identity invalidates atomic replacements.
use super::*;
use std::{
    path::{Path as FilePath, PathBuf},
    time::SystemTime,
};
struct Entry {
    stamp: (SystemTime, u64),
    value: Arc<Value>,
    touched: Instant,
    bytes: u64,
}
#[derive(Default)]
struct Cache {
    entries: HashMap<PathBuf, Entry>,
    bytes: u64,
}
#[cfg(test)]
impl Cache {
    fn load(&mut self, path: &FilePath, budget: u64) -> Option<Arc<Value>> {
        let meta = std::fs::metadata(path).ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        if let Some(e) = self.entries.get_mut(path) {
            if e.stamp == stamp {
                e.touched = Instant::now();
                return Some(e.value.clone());
            }
        }
        if let Some(old) = self.entries.remove(path) {
            self.bytes -= old.bytes;
        }
        let bytes = std::fs::read(path).ok()?;
        let value = Arc::new(serde_json::from_slice::<Value>(&bytes).ok()?);
        let cost = bytes.len() as u64;
        if cost <= budget {
            while self.bytes + cost > budget {
                let key = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.touched)
                    .map(|(k, _)| k.clone())?;
                if let Some(e) = self.entries.remove(&key) {
                    self.bytes -= e.bytes;
                }
            }
            self.entries.insert(
                path.to_owned(),
                Entry {
                    stamp,
                    value: value.clone(),
                    touched: Instant::now(),
                    bytes: cost,
                },
            );
            self.bytes += cost;
        }
        Some(value)
    }
}
pub fn read(path: &FilePath) -> Option<Arc<Value>> {
    static CACHE: std::sync::OnceLock<Mutex<Cache>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Cache::default()));
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.modified().ok()?, meta.len());
    {
        let mut c = cache.lock().unwrap();
        if let Some(e) = c.entries.get_mut(path) {
            if e.stamp == stamp {
                e.touched = Instant::now();
                return Some(e.value.clone());
            }
        }
    }
    // Disk I/O and parsing never hold the shared cache mutex.
    let bytes = std::fs::read(path).ok()?;
    let value = Arc::new(serde_json::from_slice::<Value>(&bytes).ok()?);
    let cost = bytes.len() as u64;
    let mut c = cache.lock().unwrap();
    if let Some(old) = c.entries.remove(path) {
        c.bytes -= old.bytes;
    }
    if cost <= 4 * 1024 * 1024 {
        while c.bytes + cost > 4 * 1024 * 1024 {
            let key = c
                .entries
                .iter()
                .min_by_key(|(_, e)| e.touched)
                .map(|(k, _)| k.clone())?;
            if let Some(e) = c.entries.remove(&key) {
                c.bytes -= e.bytes;
            }
        }
        c.entries.insert(
            path.to_owned(),
            Entry {
                stamp,
                value: value.clone(),
                touched: Instant::now(),
                bytes: cost,
            },
        );
        c.bytes += cost;
    }
    Some(value)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_and_budget() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let a = dir.join("a");
        let b = dir.join("b");
        std::fs::write(&a, "{\"v\":1}").unwrap();
        let mut c = Cache::default();
        let first = c.load(&a, 12).unwrap();
        assert!(Arc::ptr_eq(&first, &c.load(&a, 12).unwrap()));
        std::fs::write(&b, "{\"v\":22}").unwrap();
        std::fs::rename(&b, &a).unwrap();
        assert_eq!(c.load(&a, 12).unwrap()["v"], 22);
        std::fs::write(&b, "{\"v\":3}").unwrap();
        c.load(&b, 12);
        assert!(c.bytes <= 12);
        assert_eq!(c.entries.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
