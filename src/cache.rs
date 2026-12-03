//! Content-addressed local build cache.
//!
//! Objects are stored under `state_dir/cache/objects/<xx>/<fingerprint>.<ext>`
//! together with a sidecar listing the discovered dependencies. Entries are
//! immutable; a hit is restored with an atomic copy.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

/// One cached variant of a step. `entry` is the fingerprint under which the
/// artifact is stored; `hash` identifies the set and contents of the discovered
/// dependencies at the time the artifact was produced.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry {
    pub hash: String,
    pub deps: Vec<String>,
    pub entry: String,
    /// Fingerprints of the extra outputs, in step order.
    #[serde(default)]
    pub extras: Vec<String>,
}

/// Sidecar metadata used to detect corrupted cache objects.
#[derive(Debug, Serialize, Deserialize)]
struct ObjectMeta {
    /// BLAKE3 of the stored bytes.
    hash: String,
    /// Stored length, checked before hashing to fail fast on truncation.
    len: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    entries: Vec<CacheEntry>,
}

#[derive(Debug)]
pub struct Cache {
    root: PathBuf,
    enabled: bool,
}

/// Outcome of [`Cache::gc`].
#[derive(Debug, Default)]
pub struct GcReport {
    /// Total object bytes before eviction.
    pub before: u64,
    /// Total object bytes after eviction.
    pub after: u64,
    /// Number of objects removed.
    pub removed: usize,
    /// Number of index entries dropped with their objects.
    pub pruned: usize,
}

impl Cache {
    /// Cache rooted at `<state_dir>/cache`.
    pub fn new(state_dir: &Path, enabled: bool) -> Self {
        Self::at(&state_dir.join("cache"), enabled)
    }

    /// Cache rooted exactly at `root`, for `[build] cache_dir` / `WBUILD_CACHE_DIR`
    /// shared caches that live outside the project's state directory.
    pub fn at(root: &Path, enabled: bool) -> Self {
        Self {
            root: root.to_path_buf(),
            enabled,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    fn entry(&self, fingerprint: &str, ext: &str) -> PathBuf {
        let shard = fingerprint.get(0..2).unwrap_or("00");
        self.root
            .join("objects")
            .join(shard)
            .join(format!("{fingerprint}.{ext}"))
    }

    fn deps_entry(&self, fingerprint: &str) -> PathBuf {
        let shard = fingerprint.get(0..2).unwrap_or("00");
        self.root
            .join("index")
            .join(shard)
            .join(format!("{fingerprint}.json"))
    }

    fn meta_entry(&self, fingerprint: &str, ext: &str) -> PathBuf {
        let shard = fingerprint.get(0..2).unwrap_or("00");
        self.root
            .join("objects")
            .join(shard)
            .join(format!("{fingerprint}.{ext}.meta"))
    }

    fn read_meta(&self, fingerprint: &str, ext: &str) -> Option<ObjectMeta> {
        let text = fs::read_to_string(self.meta_entry(fingerprint, ext)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Remove an object whose bytes no longer match its metadata.
    fn discard(&self, fingerprint: &str, ext: &str) {
        let _ = fs::remove_file(self.entry(fingerprint, ext));
        let _ = fs::remove_file(self.meta_entry(fingerprint, ext));
    }

    /// Look up a cached artifact. Returns `None` when caching is disabled, when
    /// the object is missing, or when its contents fail verification.
    pub fn artifact(&self, fingerprint: &str, ext: &str) -> Option<PathBuf> {
        if !self.enabled {
            return None;
        }
        let path = self.entry(fingerprint, ext);
        if !path.is_file() {
            return None;
        }
        let Some(meta) = self.read_meta(fingerprint, ext) else {
            // Objects written by older versions have no metadata; treat them as
            // a miss so the next build re-creates them with a checksum.
            return None;
        };
        let len = fs::metadata(&path).ok()?.len();
        if len != meta.len {
            self.discard(fingerprint, ext);
            return None;
        }
        match crate::hash::hash_file(&path) {
            Ok(hash) if hash == meta.hash => {
                // Refresh the timestamp `gc` uses for LRU eviction. Best effort:
                // a read-only cache mount still yields valid hits.
                if let Ok(file) = fs::OpenOptions::new().write(true).open(&path) {
                    let _ = file.set_modified(std::time::SystemTime::now());
                }
                Some(path)
            }
            _ => {
                self.discard(fingerprint, ext);
                None
            }
        }
    }

    /// Store an artifact under its fingerprint and record its checksum.
    pub fn store(&self, fingerprint: &str, ext: &str, src: &Path) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let dst = self.entry(fingerprint, ext);
        if dst.is_file() && self.read_meta(fingerprint, ext).is_some() {
            return Ok(());
        }
        crate::util::atomic_copy(src, &dst)
            .with_context(|| format!("cannot store cache entry `{}`", dst.display()))?;
        let hash = crate::hash::hash_file(&dst)
            .with_context(|| format!("cannot checksum cache entry `{}`", dst.display()))?;
        let len = fs::metadata(&dst)?.len();
        let meta = ObjectMeta { hash, len };
        let text = serde_json::to_string(&meta)?;
        crate::util::atomic_write(&self.meta_entry(fingerprint, ext), text.as_bytes())
            .with_context(|| format!("cannot store cache metadata for `{}`", dst.display()))
    }

    /// All cached variants of a step, keyed by its dependency-independent
    /// command fingerprint. The caller validates each variant's `hash`
    /// against the current dependency contents before using it.
    pub fn index(&self, command: &str) -> Vec<CacheEntry> {
        if !self.enabled {
            return Vec::new();
        }
        let Ok(text) = fs::read_to_string(self.deps_entry(command)) else {
            return Vec::new();
        };
        serde_json::from_str::<Index>(&text)
            .map(|index| index.entries)
            .unwrap_or_default()
    }

    /// Insert or replace a cached variant in the command index.
    pub fn upsert(&self, command: &str, entry: CacheEntry) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let path = self.deps_entry(command);
        let mut index = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Index>(&text).ok())
            .unwrap_or_default();
        index.entries.retain(|e| e.hash != entry.hash);
        index.entries.push(entry);
        let text = serde_json::to_string(&index)?;
        crate::util::atomic_write(&path, text.as_bytes())
            .with_context(|| format!("cannot store cache index `{}`", path.display()))
    }

    /// Place the cached object `path` at `dst`, sharing the bytes via a hard
    /// link when possible instead of copying them.
    pub fn materialize(&self, path: &Path, dst: &Path) -> io::Result<()> {
        crate::util::link_or_copy(path, dst)
    }

    /// Evict least-recently-used objects until the cache fits `max_bytes`.
    ///
    /// Index entries that point at evicted objects are pruned as well, so the
    /// next build treats them as plain misses instead of retrying dead links.
    pub fn gc(&self, max_bytes: u64) -> Result<GcReport> {
        let mut objects = self.object_files()?;
        let before: u64 = objects.iter().map(|(_, len, _)| *len).sum();
        if before <= max_bytes {
            return Ok(GcReport {
                before,
                after: before,
                removed: 0,
                pruned: 0,
            });
        }

        objects.sort_by_key(|(_, _, modified)| *modified);
        let mut after = before;
        let mut removed = 0usize;
        for (path, len, _) in objects {
            if after <= max_bytes {
                break;
            }
            if fs::remove_file(&path).is_err() {
                continue;
            }
            let mut meta = path.clone().into_os_string();
            meta.push(".meta");
            let _ = fs::remove_file(PathBuf::from(meta));
            after = after.saturating_sub(len);
            removed += 1;
        }

        let pruned = self.prune_indexes()?;
        Ok(GcReport {
            before,
            after,
            removed,
            pruned,
        })
    }

    fn object_files(&self) -> Result<Vec<(PathBuf, u64, std::time::SystemTime)>> {
        let dir = self.root.join("objects");
        let mut files = Vec::new();
        if !dir.exists() {
            return Ok(files);
        }
        for entry in WalkDir::new(&dir).into_iter().filter_map(|e| e.ok()) {
            if !entry.file_type().is_file() {
                continue;
            }
            if entry.file_name().to_string_lossy().ends_with(".meta") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            files.push((entry.into_path(), meta.len(), modified));
        }
        Ok(files)
    }

    /// Drop index entries whose objects were evicted. Returns the number of
    /// removed entries.
    fn prune_indexes(&self) -> Result<usize> {
        let objects_dir = self.root.join("objects");
        let mut present = std::collections::HashSet::new();
        if objects_dir.exists() {
            for entry in WalkDir::new(&objects_dir).into_iter().filter_map(|e| e.ok()) {
                if !entry.file_type().is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".meta") {
                    continue;
                }
                if let Some((fingerprint, _)) = name.rsplit_once('.') {
                    present.insert(fingerprint.to_string());
                }
            }
        }

        let index_dir = self.root.join("index");
        if !index_dir.exists() {
            return Ok(0);
        }
        let mut pruned = 0usize;
        for entry in WalkDir::new(&index_dir).into_iter().filter_map(|e| e.ok()) {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.into_path();
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(mut index) = serde_json::from_str::<Index>(&text) else {
                continue;
            };
            let kept = index.entries.len();
            index.entries.retain(|e| {
                present.contains(&e.entry) && e.extras.iter().all(|extra| present.contains(extra))
            });
            let lost = kept - index.entries.len();
            if lost == 0 {
                continue;
            }
            pruned += lost;
            if index.entries.is_empty() {
                let _ = fs::remove_file(&path);
            } else {
                let text = serde_json::to_string(&index)?;
                crate::util::atomic_write(&path, text.as_bytes())?;
            }
        }
        Ok(pruned)
    }

    pub fn clear(&self) -> io::Result<()> {
        if self.root.exists() {
            fs::remove_dir_all(&self.root)?;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_restores_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path(), true);
        let src = dir.path().join("a.o");
        fs::write(&src, b"object").unwrap();
        cache.store("abcdef1234", "o", &src).unwrap();
        let hit = cache.artifact("abcdef1234", "o").unwrap();
        assert_eq!(fs::read(hit).unwrap(), b"object");
        assert!(cache.artifact("ffff", "o").is_none());
    }

    #[test]
    fn disabled_cache_never_hits() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path(), false);
        let src = dir.path().join("a.o");
        fs::write(&src, b"object").unwrap();
        cache.store("abcdef", "o", &src).unwrap();
        assert!(cache.artifact("abcdef", "o").is_none());
    }

    #[test]
    fn corrupted_objects_are_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path(), true);
        let src = dir.path().join("a.o");
        fs::write(&src, b"object").unwrap();
        cache.store("abcdef1234", "o", &src).unwrap();
        assert!(cache.artifact("abcdef1234", "o").is_some());

        // Same length, different bytes: only the checksum can catch this.
        fs::write(cache.entry("abcdef1234", "o"), b"0bject").unwrap();
        assert!(cache.artifact("abcdef1234", "o").is_none());
        assert!(!cache.entry("abcdef1234", "o").exists());
        assert!(!cache.meta_entry("abcdef1234", "o").exists());

        // Objects without metadata are treated as misses instead of trusted.
        cache.store("abcdef1234", "o", &src).unwrap();
        fs::remove_file(cache.meta_entry("abcdef1234", "o")).unwrap();
        assert!(cache.artifact("abcdef1234", "o").is_none());
    }

    #[test]
    fn index_tracks_dependency_variants() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path(), true);
        let first = CacheEntry {
            hash: "h1".into(),
            deps: vec!["a.h".into()],
            entry: "aaaa1111".into(),
            extras: Vec::new(),
        };
        cache.upsert("command", first.clone()).unwrap();
        assert_eq!(cache.index("command").len(), 1);
        let second = CacheEntry {
            hash: "h2".into(),
            deps: vec!["a.h".into(), "b.h".into()],
            entry: "bbbb2222".into(),
            extras: Vec::new(),
        };
        cache.upsert("command", second).unwrap();
        assert_eq!(cache.index("command").len(), 2);
        // Re-inserting the same dependency hash replaces that variant.
        cache.upsert("command", first).unwrap();
        assert_eq!(cache.index("command").len(), 2);
    }

    fn age_file(path: &Path, seconds: u64) {
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
        file.set_modified(when).unwrap();
    }

    #[test]
    fn gc_evicts_oldest_objects_and_prunes_their_index_entries() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path(), true);

        for (fingerprint, bytes, age) in [
            ("aaaa", b"aaaa" as &[u8], 300u64),
            ("bbbb", b"bbbbbbbb" as &[u8], 200),
            ("cccc", b"cccccccccc" as &[u8], 100),
        ] {
            let src = dir.path().join(format!("{fingerprint}.o"));
            fs::write(&src, bytes).unwrap();
            cache.store(fingerprint, "o", &src).unwrap();
            age_file(&cache.entry(fingerprint, "o"), age);
            cache
                .upsert(
                    "command",
                    CacheEntry {
                        hash: "h".into(),
                        deps: Vec::new(),
                        entry: fingerprint.into(),
                        extras: Vec::new(),
                    },
                )
                .unwrap();
        }

        // 4 + 8 + 10 bytes on disk; keeping 10 drops the two oldest objects.
        let report = cache.gc(10).unwrap();
        assert_eq!(report.before, 22);
        assert_eq!(report.after, 10);
        assert_eq!(report.removed, 2);
        assert_eq!(report.pruned, 2);
        assert!(cache.artifact("aaaa", "o").is_none());
        assert!(cache.artifact("bbbb", "o").is_none());
        assert!(cache.artifact("cccc", "o").is_some());
        let entries = cache.index("command");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry, "cccc");
    }

    #[test]
    fn gc_leaves_a_cache_under_budget_alone() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path(), true);
        let src = dir.path().join("a.o");
        fs::write(&src, b"object").unwrap();
        cache.store("abcdef", "o", &src).unwrap();

        let report = cache.gc(1024).unwrap();
        assert_eq!(report.removed, 0);
        assert_eq!(report.after, report.before);
        assert!(cache.artifact("abcdef", "o").is_some());
    }

    #[cfg(unix)]
    #[test]
    fn materialize_shares_bytes_with_a_hard_link() {
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path(), true);
        let src = dir.path().join("a.o");
        fs::write(&src, b"object").unwrap();
        cache.store("abcdef", "o", &src).unwrap();
        let cached = cache.artifact("abcdef", "o").unwrap();

        let dst = dir.path().join("out/a.o");
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        cache.materialize(&cached, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"object");
        assert_eq!(
            fs::metadata(&cached).unwrap().ino(),
            fs::metadata(&dst).unwrap().ino(),
            "restore should hard link instead of copying"
        );
    }
}
