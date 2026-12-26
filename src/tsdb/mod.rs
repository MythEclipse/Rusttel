pub mod block;
pub mod chunk;
pub mod head;
pub mod index;
pub mod labels;
pub mod wal;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use block::{BlockMeta, LoadedBlock, load_block, write_block};
use head::Head;
use labels::{LabelSet, Matcher, canonicalize, fingerprint};
use wal::Wal;

/// Local-disk metrics TSDB: in-memory head + WAL, immutable 2h-style blocks,
/// compaction and retention.
pub struct Tsdb {
    root: PathBuf,
    tenant: String,
    head: Mutex<Head>,
    wal: Mutex<Wal>,
    blocks: RwLock<Vec<LoadedBlock>>,
    use_wal: bool,
}

impl Tsdb {
    pub fn open(root: impl AsRef<Path>, tenant: &str) -> Result<Self, String> {
        Self::open_with_options(root, tenant, true)
    }

    pub fn open_with_options(root: impl AsRef<Path>, tenant: &str, use_wal: bool) -> Result<Self, String> {
        let root = root.as_ref().to_path_buf();
        let blocks_root = root.join("blocks");
        fs::create_dir_all(&blocks_root).map_err(|error| error.to_string())?;

        let mut head = Head::new();
        if use_wal {
            for (_, (labels, mut samples)) in wal::replay_into_head(&root.join("wal"))? {
                samples.sort_by_key(|(ts, _)| *ts);
                head.append(labels, &samples);
            }
        }

        let wal = Wal::open(&root.join("wal"))?;
        let mut seen_ulids = std::collections::HashSet::new();
        let mut blocks = Vec::new();
        for dir in [blocks_root.clone(), root.join("cache").join("blocks")] {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries {
                let entry = entry.map_err(|error| error.to_string())?;
                let path = entry.path();
                if path.is_dir()
                    && let Ok(block) = load_block(&path)
                    && seen_ulids.insert(block.meta.ulid.clone())
                {
                    blocks.push(block);
                }
            }
        }
        blocks.sort_by_key(|block| block.meta.min_time);

        Ok(Self {
            root,
            tenant: tenant.to_string(),
            head: Mutex::new(head),
            wal: Mutex::new(wal),
            blocks: RwLock::new(blocks),
            use_wal,
        })
    }

    pub fn tenant(&self) -> &str {
        &self.tenant
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn append(&self, labels: LabelSet, samples: &[(i64, f64)]) -> Result<u64, String> {
        if samples.is_empty() {
            return Ok(0);
        }
        let labels = canonicalize(labels);
        let fp = fingerprint(&labels);
        let mut head = self.head.lock().map_err(|_| "head lock poisoned".to_string())?;
        if self.use_wal {
            let mut wal = self.wal.lock().map_err(|_| "wal lock poisoned".to_string())?;
            if !head.contains(fp) {
                wal.append_series(fp, &labels)?;
            }
            wal.append_samples(fp, samples)?;
        }
        head.append(labels, samples);
        Ok(fp)
    }

    /// Cut the head into an immutable block. If writing or loading fails, the
    /// in-memory head is left intact so data is never lost on transient errors.
    pub fn flush(&self) -> Result<Option<BlockMeta>, String> {
        let mut head = self.head.lock().map_err(|_| "head lock poisoned".to_string())?;
        let series = head.snapshot();
        if series.is_empty() {
            return Ok(None);
        }
        let blocks_root = self.root.join("blocks");
        let meta = write_block(&blocks_root, &self.tenant, &series)?;
        let block = load_block(&blocks_root.join(&meta.ulid))?;
        {
            let mut blocks = self.blocks.write().map_err(|_| "blocks lock poisoned".to_string())?;
            blocks.push(block);
            blocks.sort_by_key(|block| block.meta.min_time);
        }
        head.clear();
        if self.use_wal {
            let mut wal = self.wal.lock().map_err(|_| "wal lock poisoned".to_string())?;
            wal.reset()?;
        }
        Ok(Some(meta))
    }

    /// Query samples across head and blocks, merged per series.
    #[allow(clippy::type_complexity)]
    pub fn query(
        &self,
        matchers: &[Matcher],
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<(LabelSet, Vec<(i64, f64)>)>, String> {
        let mut merged: BTreeMap<LabelSet, Vec<(i64, f64)>> = BTreeMap::new();
        {
            let head = self.head.lock().map_err(|_| "head lock poisoned".to_string())?;
            for (labels, samples) in head.query(matchers, start_ms, end_ms) {
                merged.entry(labels).or_default().extend(samples);
            }
        }
        {
            let blocks = self.blocks.read().map_err(|_| "blocks lock poisoned".to_string())?;
            for block in blocks.iter() {
                for (labels, samples) in block.query(matchers, start_ms, end_ms)? {
                    merged.entry(labels).or_default().extend(samples);
                }
            }
        }
        Ok(merged
            .into_iter()
            .map(|(labels, mut samples)| {
                samples.sort_by_key(|(ts, _)| *ts);
                samples.dedup_by_key(|(ts, _)| *ts);
                (labels, samples)
            })
            .collect())
    }

    pub fn series(&self, matchers: &[Matcher], start_ms: i64, end_ms: i64) -> Vec<LabelSet> {
        let mut all: BTreeMap<LabelSet, ()> = BTreeMap::new();
        if let Ok(head) = self.head.lock() {
            for labels in head.labels_matching(matchers) {
                all.insert(labels, ());
            }
        }
        if let Ok(blocks) = self.blocks.read() {
            for block in blocks.iter() {
                if block.meta.max_time < start_ms || block.meta.min_time > end_ms {
                    continue;
                }
                for labels in block.labels_matching(matchers) {
                    all.insert(labels, ());
                }
            }
        }
        all.into_keys().collect()
    }

    pub fn label_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        if let Ok(head) = self.head.lock() {
            names.extend(head.label_names());
        }
        if let Ok(blocks) = self.blocks.read() {
            for block in blocks.iter() {
                names.extend(block.label_names());
            }
        }
        names.sort();
        names.dedup();
        names
    }

    pub fn label_values(&self, name: &str) -> Vec<String> {
        let mut values: Vec<String> = Vec::new();
        if let Ok(head) = self.head.lock() {
            values.extend(head.label_values(name));
        }
        if let Ok(blocks) = self.blocks.read() {
            for block in blocks.iter() {
                values.extend(block.label_values(name));
            }
        }
        values.sort();
        values.dedup();
        values
    }

    pub fn blocks_meta(&self) -> Vec<BlockMeta> {
        self.blocks
            .read()
            .map(|blocks| blocks.iter().map(|block| block.meta.clone()).collect())
            .unwrap_or_default()
    }

    pub fn local_blocks_meta(&self) -> Vec<BlockMeta> {
        let blocks_root = self.root.join("blocks");
        self.blocks
            .read()
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|block| block.dir.starts_with(&blocks_root))
                    .map(|block| block.meta.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn block_dir(&self, ulid: &str) -> PathBuf {
        self.root.join("blocks").join(ulid)
    }

    pub fn cache_block_dir(&self, ulid: &str) -> PathBuf {
        self.root.join("cache").join("blocks").join(ulid)
    }

    /// Remove a block from the local hot directory (used after verified S3 upload).
    pub fn remove_local_block(&self, ulid: &str) -> Result<bool, String> {
        let mut blocks = self.blocks.write().map_err(|_| "blocks lock poisoned".to_string())?;
        let blocks_root = self.root.join("blocks");
        let before = blocks.len();
        blocks.retain(|block| !(block.dir.starts_with(&blocks_root) && block.meta.ulid == ulid));
        let removed = blocks.len() < before;
        let dir = blocks_root.join(ulid);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
        }
        Ok(removed)
    }

    /// Reload blocks only when the set of block ULIDs on disk changed.
    pub fn sync_blocks(&self) -> Result<(), String> {
        let on_disk: BTreeSet<String> = self
            .block_dirs()
            .into_iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
            .collect();
        let loaded: BTreeSet<String> = self
            .blocks
            .read()
            .map_err(|_| "blocks lock poisoned".to_string())?
            .iter()
            .map(|block| block.meta.ulid.clone())
            .collect();
        if on_disk == loaded {
            return Ok(());
        }
        self.reload_blocks()
    }

    fn block_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        for root in [self.root.join("blocks"), self.root.join("cache").join("blocks")] {
            let Ok(entries) = fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                }
            }
        }
        dirs
    }

    /// Rescan local and cache block directories, deduplicating by block ULID
    /// (local `blocks/` takes precedence over `cache/blocks/`).
    pub fn reload_blocks(&self) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        let mut loaded = Vec::new();
        for dir in [self.root.join("blocks"), self.root.join("cache").join("blocks")] {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            for entry in entries {
                let entry = entry.map_err(|error| error.to_string())?;
                let path = entry.path();
                if path.is_dir()
                    && let Ok(block) = load_block(&path)
                    && seen.insert(block.meta.ulid.clone())
                {
                    loaded.push(block);
                }
            }
        }
        loaded.sort_by_key(|block| block.meta.min_time);
        let mut blocks = self.blocks.write().map_err(|_| "blocks lock poisoned".to_string())?;
        *blocks = loaded;
        Ok(())
    }

    /// Merge local blocks into a single block. Cache blocks downloaded from S3
    /// are left untouched so they are never deleted by local compaction.
    pub fn compact(&self) -> Result<Option<BlockMeta>, String> {
        let mut blocks = self.blocks.write().map_err(|_| "blocks lock poisoned".to_string())?;
        let blocks_root = self.root.join("blocks");
        let local_indices: Vec<usize> = blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.dir.starts_with(&blocks_root))
            .map(|(idx, _)| idx)
            .collect();
        if local_indices.len() < 2 {
            return Ok(None);
        }
        let mut merged: BTreeMap<LabelSet, Vec<(i64, f64)>> = BTreeMap::new();
        let mut old_dirs = Vec::with_capacity(local_indices.len());
        for &idx in &local_indices {
            let block = &blocks[idx];
            old_dirs.push(block.dir.clone());
            for (labels, samples) in block.all_samples()? {
                merged.entry(labels).or_default().extend(samples);
            }
        }
        let series: Vec<(LabelSet, Vec<(i64, f64)>)> = merged
            .into_iter()
            .map(|(labels, mut samples)| {
                samples.sort_by_key(|(ts, _)| *ts);
                samples.dedup_by_key(|(ts, _)| *ts);
                (labels, samples)
            })
            .collect();
        let meta = write_block(&blocks_root, &self.tenant, &series)?;
        let new_block = load_block(&blocks_root.join(&meta.ulid))?;
        for old_dir in &old_dirs {
            let _ = fs::remove_dir_all(old_dir);
        }
        let mut remaining: Vec<_> = blocks
            .drain(..)
            .filter(|block| !block.dir.starts_with(&blocks_root))
            .collect();
        remaining.push(new_block);
        remaining.sort_by_key(|block| block.meta.min_time);
        *blocks = remaining;
        Ok(Some(meta))
    }

    /// Delete blocks whose newest sample is older than `cutoff_ms`.
    pub fn retain(&self, cutoff_ms: i64) -> Result<usize, String> {
        let mut blocks = self.blocks.write().map_err(|_| "blocks lock poisoned".to_string())?;
        let mut removed = 0;
        blocks.retain(|block| {
            if block.meta.max_time < cutoff_ms {
                let _ = fs::remove_dir_all(&block.dir);
                removed += 1;
                false
            } else {
                true
            }
        });
        Ok(removed)
    }

    pub fn head_stats(&self) -> (usize, usize) {
        match self.head.lock() {
            Ok(head) => (head.series_count(), head.sample_count()),
            Err(_) => (0, 0),
        }
    }
}

fn registry() -> &'static Mutex<HashMap<String, Arc<Tsdb>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<Tsdb>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Root directory for telemetry storage (override with TELEMETRY_DIR).
pub fn data_root() -> PathBuf {
    std::env::var("TELEMETRY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("storage/app/telemetry"))
}

/// Shared TSDB for a tenant, opened lazily from the storage root.
pub fn for_tenant(tenant: &str) -> Result<Arc<Tsdb>, String> {
    let mut map = registry().lock().map_err(|_| "tsdb registry poisoned".to_string())?;
    if let Some(tsdb) = map.get(tenant) {
        return Ok(Arc::clone(tsdb));
    }
    let mode = std::env::var("TELEMETRY_STORAGE").unwrap_or_else(|_| "local".to_string());
    let (root, use_wal) = if mode == "s3-only" {
        let scratch = std::env::var("S3_ONLY_SCRATCH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("rusttel-s3-only"));
        (scratch.join(tenant).join("metrics"), false)
    } else {
        (data_root().join("tenants").join(tenant).join("metrics"), true)
    };
    let tsdb = Arc::new(Tsdb::open_with_options(&root, tenant, use_wal)?);
    map.insert(tenant.to_string(), Arc::clone(&tsdb));
    Ok(tsdb)
}

/// Every tenant known to this process or present under the data root.
pub fn known_tenants() -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    if let Ok(map) = registry().lock() {
        names.extend(map.keys().cloned());
    }
    if let Ok(entries) = fs::read_dir(data_root().join("tenants")) {
        for entry in entries.flatten() {
            if entry.path().is_dir()
                && let Some(name) = entry.file_name().to_str()
            {
                names.insert(name.to_string());
            }
        }
    }
    names.into_iter().collect()
}

/// Drop the cached TSDB handles (used by tests after changing TELEMETRY_DIR).
pub fn reset_registry() {
    if let Ok(mut map) = registry().lock() {
        map.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusttel-tsdb-{}", ulid::Ulid::generate()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn labels(name: &str, job: &str) -> LabelSet {
        vec![
            ("__name__".to_string(), name.to_string()),
            ("job".to_string(), job.to_string()),
        ]
    }

    #[test]
    fn append_query_flush_compact_retain() {
        let dir = tempdir();
        let tsdb = Tsdb::open(&dir, "t").unwrap();
        tsdb.append(labels("up", "api"), &[(1000, 1.0), (2000, 1.0)]).unwrap();
        tsdb.append(labels("up", "db"), &[(1000, 0.0)]).unwrap();

        let rows = tsdb.query(&[Matcher::equal("job", "api")], 0, 5000).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.len(), 2);

        let meta = tsdb.flush().unwrap().unwrap();
        assert_eq!(meta.sample_count, 3);

        tsdb.append(labels("up", "api"), &[(3000, 1.0)]).unwrap();
        let rows = tsdb.query(&[Matcher::equal("job", "api")], 0, 5000).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.len(), 3);

        tsdb.flush().unwrap();
        let compacted = tsdb.compact().unwrap().unwrap();
        assert_eq!(compacted.series_count, 2);
        let rows = tsdb.query(&[Matcher::equal("__name__", "up")], 0, 5000).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.iter().map(|(_, s)| s.len()).sum::<usize>(), 4);

        let removed = tsdb.retain(10_000).unwrap();
        assert_eq!(removed, 1);
        assert!(tsdb.blocks_meta().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reopens_from_wal_and_blocks() {
        let dir = tempdir();
        {
            let tsdb = Tsdb::open(&dir, "t").unwrap();
            tsdb.append(labels("up", "api"), &[(1000, 1.0)]).unwrap();
            tsdb.flush().unwrap();
            tsdb.append(labels("up", "api"), &[(2000, 1.0)]).unwrap();
        }
        let tsdb = Tsdb::open(&dir, "t").unwrap();
        let rows = tsdb.query(&[Matcher::equal("job", "api")], 0, 5000).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
