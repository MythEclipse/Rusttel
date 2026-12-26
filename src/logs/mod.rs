pub mod metric;
pub mod query;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::tsdb::labels::{LabelSet, Matcher, canonicalize, matches_all};
use query::LogQuery;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogEntry {
    pub ts_ns: i64,
    pub line: String,
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
    #[serde(skip)]
    pub labels: LabelSet,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredEntry {
    ts_ns: i64,
    line: String,
    #[serde(default)]
    attributes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ChunkMeta {
    id: String,
    labels: LabelSet,
    min_ts_ns: i64,
    max_ts_ns: i64,
    count: usize,
}

#[derive(Clone, Debug)]
pub struct StreamResult {
    pub labels: LabelSet,
    pub entries: Vec<LogEntry>,
}

pub struct LogsStore {
    root: PathBuf,
    head: Mutex<HashMapHead>,
    chunks: RwLock<Vec<ChunkMeta>>,
    flush_threshold: usize,
}

#[derive(Default)]
struct HashMapHead {
    streams: BTreeMap<LabelSet, Vec<LogEntry>>,
    count: usize,
}

impl LogsStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("chunks")).map_err(|error| error.to_string())?;
        let mut chunks = Vec::new();
        for entry in fs::read_dir(root.join("chunks")).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json")
                && let Ok(bytes) = fs::read(&path)
                && let Ok(meta) = serde_json::from_slice::<ChunkMeta>(&bytes)
            {
                chunks.push(meta);
            }
        }
        chunks.sort_by_key(|meta| meta.min_ts_ns);
        Ok(Self {
            root,
            head: Mutex::new(HashMapHead::default()),
            chunks: RwLock::new(chunks),
            flush_threshold: 10_000,
        })
    }

    pub fn push(&self, entries: Vec<LogEntry>) -> Result<(), String> {
        let mut head = self.head.lock().map_err(|_| "logs head poisoned".to_string())?;
        for entry in entries {
            let labels = canonicalize(entry.labels.clone());
            let entry = LogEntry {
                labels: labels.clone(),
                ..entry
            };
            head.streams.entry(labels).or_default().push(entry);
            head.count += 1;
        }
        if head.count >= self.flush_threshold {
            drop(head);
            self.flush()?;
        }
        Ok(())
    }

    pub fn flush(&self) -> Result<usize, String> {
        let mut head = self.head.lock().map_err(|_| "logs head poisoned".to_string())?;
        if head.count == 0 {
            return Ok(0);
        }
        let streams = std::mem::take(&mut head.streams);
        head.count = 0;
        drop(head);

        let mut flushed = 0usize;
        for (labels, mut entries) in streams {
            entries.sort_by_key(|entry| entry.ts_ns);
            let id = ulid::Ulid::generate().to_string();
            let stored: Vec<StoredEntry> = entries
                .iter()
                .map(|entry| StoredEntry {
                    ts_ns: entry.ts_ns,
                    line: entry.line.clone(),
                    attributes: entry.attributes.clone(),
                })
                .collect();
            let json = serde_json::to_vec(&stored).map_err(|error| error.to_string())?;
            let compressed = zstd::stream::encode_all(&json[..], 3).map_err(|error| error.to_string())?;
            let chunk_path = self.root.join("chunks").join(format!("{id}.zst"));
            fs::write(&chunk_path, compressed).map_err(|error| error.to_string())?;
            let meta = ChunkMeta {
                id: id.clone(),
                labels: labels.clone(),
                min_ts_ns: entries.first().map(|entry| entry.ts_ns).unwrap_or(0),
                max_ts_ns: entries.last().map(|entry| entry.ts_ns).unwrap_or(0),
                count: entries.len(),
            };
            fs::write(
                self.root.join("chunks").join(format!("{id}.json")),
                serde_json::to_vec(&meta).map_err(|error| error.to_string())?,
            )
            .map_err(|error| error.to_string())?;
            flushed += entries.len();
            if let Ok(mut chunks) = self.chunks.write() {
                chunks.push(meta);
            }
        }
        if let Ok(mut chunks) = self.chunks.write() {
            chunks.sort_by_key(|meta| meta.min_ts_ns);
        }
        Ok(flushed)
    }

    pub fn query(
        &self,
        query: &LogQuery,
        start_ns: i64,
        end_ns: i64,
        limit: usize,
    ) -> Result<Vec<StreamResult>, String> {
        let mut streams: BTreeMap<LabelSet, Vec<LogEntry>> = BTreeMap::new();

        {
            let head = self.head.lock().map_err(|_| "logs head poisoned".to_string())?;
            for (labels, entries) in &head.streams {
                if !matches_all(&query.matchers, labels) {
                    continue;
                }
                for entry in entries {
                    if entry.ts_ns >= start_ns
                        && entry.ts_ns <= end_ns
                        && query.matches_line(&entry.line, &entry.attributes)
                    {
                        streams.entry(labels.clone()).or_default().push(entry.clone());
                    }
                }
            }
        }

        let metas: Vec<ChunkMeta> = self
            .chunks
            .read()
            .map_err(|_| "logs chunks poisoned".to_string())?
            .clone();
        for meta in metas {
            if !matches_all(&query.matchers, &meta.labels) {
                continue;
            }
            if meta.max_ts_ns < start_ns || meta.min_ts_ns > end_ns {
                continue;
            }
            let path = self.root.join("chunks").join(format!("{}.zst", meta.id));
            let compressed = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(_) => continue,
            };
            let json = zstd::stream::decode_all(&compressed[..]).map_err(|error| error.to_string())?;
            let stored: Vec<StoredEntry> = serde_json::from_slice(&json).map_err(|error| error.to_string())?;
            for entry in stored {
                if entry.ts_ns < start_ns || entry.ts_ns > end_ns {
                    continue;
                }
                if !query.matches_line(&entry.line, &entry.attributes) {
                    continue;
                }
                streams.entry(meta.labels.clone()).or_default().push(LogEntry {
                    ts_ns: entry.ts_ns,
                    line: entry.line,
                    attributes: entry.attributes,
                    labels: meta.labels.clone(),
                });
            }
        }

        let mut all_entries: Vec<(LabelSet, LogEntry)> = streams
            .into_iter()
            .flat_map(|(labels, entries)| entries.into_iter().map(move |entry| (labels.clone(), entry)))
            .collect();
        all_entries.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.ts_ns));
        all_entries.truncate(limit);

        let mut grouped: BTreeMap<LabelSet, Vec<LogEntry>> = BTreeMap::new();
        for (labels, entry) in all_entries {
            grouped.entry(labels).or_default().push(entry);
        }
        let mut out: Vec<StreamResult> = grouped
            .into_iter()
            .map(|(labels, entries)| StreamResult { labels, entries })
            .collect();
        out.sort_by(|a, b| a.labels.cmp(&b.labels));
        Ok(out)
    }

    pub fn label_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        if let Ok(head) = self.head.lock() {
            for labels in head.streams.keys() {
                names.extend(labels.iter().map(|(name, _)| name.clone()));
            }
        }
        if let Ok(chunks) = self.chunks.read() {
            for meta in chunks.iter() {
                names.extend(meta.labels.iter().map(|(name, _)| name.clone()));
            }
        }
        names.sort();
        names.dedup();
        names
    }

    pub fn label_values(&self, name: &str) -> Vec<String> {
        let mut values = Vec::new();
        if let Ok(head) = self.head.lock() {
            for labels in head.streams.keys() {
                values.extend(
                    labels
                        .iter()
                        .filter(|(key, _)| key == name)
                        .map(|(_, value)| value.clone()),
                );
            }
        }
        if let Ok(chunks) = self.chunks.read() {
            for meta in chunks.iter() {
                values.extend(
                    meta.labels
                        .iter()
                        .filter(|(key, _)| key == name)
                        .map(|(_, value)| value.clone()),
                );
            }
        }
        values.sort();
        values.dedup();
        values
    }

    /// Delete local chunks whose newest entry is older than `cutoff_ns`.
    pub fn retain(&self, cutoff_ns: i64) -> Result<usize, String> {
        let old: Vec<String> = self
            .chunks_meta()
            .into_iter()
            .filter(|(_, _, max_ts)| *max_ts < cutoff_ns)
            .map(|(id, _, _)| id)
            .collect();
        let mut removed = 0usize;
        for id in old {
            if self.remove_local_chunk(&id)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn chunks_meta(&self) -> Vec<(String, i64, i64)> {
        self.chunks
            .read()
            .map(|chunks| {
                chunks
                    .iter()
                    .map(|meta| (meta.id.clone(), meta.min_ts_ns, meta.max_ts_ns))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn chunk_dir(&self) -> PathBuf {
        self.root.join("chunks")
    }

    pub fn remove_local_chunk(&self, id: &str) -> Result<bool, String> {
        let dir = self.root.join("chunks");
        let removed_data = fs::remove_file(dir.join(format!("{id}.zst"))).is_ok();
        let removed_meta = fs::remove_file(dir.join(format!("{id}.json"))).is_ok();
        if let Ok(mut chunks) = self.chunks.write() {
            chunks.retain(|meta| meta.id != id);
        }
        Ok(removed_data || removed_meta)
    }

    pub fn reload_chunks(&self) -> Result<(), String> {
        let mut chunks = Vec::new();
        for entry in fs::read_dir(self.root.join("chunks")).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json")
                && let Ok(bytes) = fs::read(&path)
                && let Ok(meta) = serde_json::from_slice::<ChunkMeta>(&bytes)
            {
                chunks.push(meta);
            }
        }
        chunks.sort_by_key(|meta| meta.min_ts_ns);
        if let Ok(mut guard) = self.chunks.write() {
            *guard = chunks;
        }
        Ok(())
    }

    pub fn stream_labels(&self, matchers: &[Matcher], start_ns: i64, end_ns: i64) -> Vec<LabelSet> {
        let mut out: Vec<LabelSet> = Vec::new();
        if let Ok(head) = self.head.lock() {
            for (labels, entries) in &head.streams {
                if matches_all(matchers, labels)
                    && entries
                        .iter()
                        .any(|entry| entry.ts_ns >= start_ns && entry.ts_ns <= end_ns)
                {
                    out.push(labels.clone());
                }
            }
        }
        if let Ok(chunks) = self.chunks.read() {
            for meta in chunks.iter() {
                if matches_all(matchers, &meta.labels) && meta.max_ts_ns >= start_ns && meta.min_ts_ns <= end_ns {
                    out.push(meta.labels.clone());
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

fn registry() -> &'static Mutex<HashMap<String, Arc<LogsStore>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<LogsStore>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn for_tenant(tenant: &str) -> Result<Arc<LogsStore>, String> {
    let mut map = registry().lock().map_err(|_| "logs registry poisoned".to_string())?;
    if let Some(store) = map.get(tenant) {
        return Ok(Arc::clone(store));
    }
    let mode = std::env::var("TELEMETRY_STORAGE").unwrap_or_else(|_| "local".to_string());
    let root = if mode == "s3-only" {
        std::env::var("S3_ONLY_SCRATCH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("rusttel-s3-only"))
            .join(tenant)
            .join("logs")
    } else {
        crate::tsdb::data_root().join("tenants").join(tenant).join("logs")
    };
    let store = Arc::new(LogsStore::open(root)?);
    map.insert(tenant.to_string(), Arc::clone(&store));
    Ok(store)
}

pub fn reset_registry() {
    if let Ok(mut map) = registry().lock() {
        map.clear();
    }
}

use std::collections::HashMap;

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusttel-logs-{}", ulid::Ulid::generate()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pushes_flushes_and_queries() {
        let dir = tempdir();
        let store = LogsStore::open(&dir).unwrap();
        let labels = vec![
            ("service_name".to_string(), "api".to_string()),
            ("level".to_string(), "error".to_string()),
        ];
        store
            .push(vec![
                LogEntry {
                    ts_ns: 1000,
                    line: "boom database".into(),
                    attributes: BTreeMap::new(),
                    labels: labels.clone(),
                },
                LogEntry {
                    ts_ns: 2000,
                    line: "ok".into(),
                    attributes: BTreeMap::new(),
                    labels: labels.clone(),
                },
            ])
            .unwrap();
        let query = query::parse("{service_name=\"api\"} |= \"boom\"").unwrap();
        let results = store.query(&query, 0, 5000, 100).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].entries.len(), 1);
        store.flush().unwrap();
        let results = store.query(&query, 0, 5000, 100).unwrap();
        assert_eq!(results[0].entries.len(), 1);
        let all = store
            .query(&query::parse("{service_name=\"api\"}").unwrap(), 0, 5000, 100)
            .unwrap();
        assert_eq!(all[0].entries.len(), 2);
        assert_eq!(store.label_values("level"), vec!["error".to_string()]);
        let _ = fs::remove_dir_all(dir);
    }
}
