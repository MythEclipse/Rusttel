pub mod metrics;
pub mod traceql;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::telemetry::model::{Span, hex};
use traceql::{TraceFilter, TraceSummary};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TraceBlockMeta {
    id: String,
    min_start_ns: i64,
    max_end_ns: i64,
    span_count: usize,
    services: Vec<String>,
    trace_ids: Vec<String>,
}

pub struct TraceStore {
    root: PathBuf,
    head: Mutex<Vec<Span>>,
    blocks: RwLock<Vec<TraceBlockMeta>>,
    flush_threshold: usize,
}

impl TraceStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("blocks")).map_err(|error| error.to_string())?;
        let mut blocks = Vec::new();
        for entry in fs::read_dir(root.join("blocks")).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json")
                && let Ok(bytes) = fs::read(&path)
                && let Ok(meta) = serde_json::from_slice::<TraceBlockMeta>(&bytes)
            {
                blocks.push(meta);
            }
        }
        blocks.sort_by_key(|meta| meta.min_start_ns);
        Ok(Self {
            root,
            head: Mutex::new(Vec::new()),
            blocks: RwLock::new(blocks),
            flush_threshold: 5_000,
        })
    }

    pub fn push(&self, spans: Vec<Span>) -> Result<(), String> {
        let mut head = self.head.lock().map_err(|_| "traces head poisoned".to_string())?;
        head.extend(spans);
        if head.len() >= self.flush_threshold {
            drop(head);
            self.flush()?;
        }
        Ok(())
    }

    pub fn flush(&self) -> Result<usize, String> {
        let mut head = self.head.lock().map_err(|_| "traces head poisoned".to_string())?;
        if head.is_empty() {
            return Ok(0);
        }
        let spans = std::mem::take(&mut *head);
        drop(head);

        let id = ulid::Ulid::generate().to_string();
        let json = serde_json::to_vec(&spans).map_err(|error| error.to_string())?;
        let compressed = zstd::stream::encode_all(&json[..], 3).map_err(|error| error.to_string())?;
        fs::write(self.root.join("blocks").join(format!("{id}.zst")), compressed).map_err(|error| error.to_string())?;

        let mut services: Vec<String> = spans.iter().map(Span::service_name).collect();
        services.sort();
        services.dedup();
        let mut trace_ids: Vec<String> = spans.iter().map(|span| hex(&span.trace_id)).collect();
        trace_ids.sort();
        trace_ids.dedup();
        let meta = TraceBlockMeta {
            id: id.clone(),
            min_start_ns: spans.iter().map(|span| span.start_ns).min().unwrap_or(0),
            max_end_ns: spans.iter().map(|span| span.end_ns).max().unwrap_or(0),
            span_count: spans.len(),
            services,
            trace_ids,
        };
        fs::write(
            self.root.join("blocks").join(format!("{id}.json")),
            serde_json::to_vec(&meta).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let count = meta.span_count;
        if let Ok(mut blocks) = self.blocks.write() {
            blocks.push(meta);
            blocks.sort_by_key(|meta| meta.min_start_ns);
        }
        Ok(count)
    }

    fn all_spans(&self, start_ns: i64, end_ns: i64) -> Vec<Span> {
        let mut spans = Vec::new();
        if let Ok(head) = self.head.lock() {
            for span in head.iter() {
                if span.end_ns >= start_ns && span.start_ns <= end_ns {
                    spans.push(span.clone());
                }
            }
        }
        let metas: Vec<TraceBlockMeta> = self.blocks.read().map(|blocks| blocks.clone()).unwrap_or_default();
        for meta in metas {
            if meta.max_end_ns < start_ns || meta.min_start_ns > end_ns {
                continue;
            }
            let path = self.root.join("blocks").join(format!("{}.zst", meta.id));
            let Ok(compressed) = fs::read(&path) else { continue };
            let Ok(json) = zstd::stream::decode_all(&compressed[..]) else {
                continue;
            };
            let Ok(block_spans) = serde_json::from_slice::<Vec<Span>>(&json) else {
                continue;
            };
            for span in block_spans {
                if span.end_ns >= start_ns && span.start_ns <= end_ns {
                    spans.push(span);
                }
            }
        }
        spans
    }

    /// Delete local blocks whose newest span is older than `cutoff_ns`.
    pub fn retain(&self, cutoff_ns: i64) -> Result<usize, String> {
        let old: Vec<String> = self
            .blocks_meta()
            .into_iter()
            .filter(|(_, _, max_end)| *max_end < cutoff_ns)
            .map(|(id, _, _)| id)
            .collect();
        let mut removed = 0usize;
        for id in old {
            if self.remove_local_block(&id)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn blocks_meta(&self) -> Vec<(String, i64, i64)> {
        self.blocks
            .read()
            .map(|blocks| {
                blocks
                    .iter()
                    .map(|meta| (meta.id.clone(), meta.min_start_ns, meta.max_end_ns))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn block_dir(&self) -> PathBuf {
        self.root.join("blocks")
    }

    pub fn remove_local_block(&self, id: &str) -> Result<bool, String> {
        let dir = self.root.join("blocks");
        let removed_data = fs::remove_file(dir.join(format!("{id}.zst"))).is_ok();
        let removed_meta = fs::remove_file(dir.join(format!("{id}.json"))).is_ok();
        if let Ok(mut blocks) = self.blocks.write() {
            blocks.retain(|meta| meta.id != id);
        }
        Ok(removed_data || removed_meta)
    }

    pub fn reload_blocks(&self) -> Result<(), String> {
        let mut blocks = Vec::new();
        for entry in fs::read_dir(self.root.join("blocks")).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("json")
                && let Ok(bytes) = fs::read(&path)
                && let Ok(meta) = serde_json::from_slice::<TraceBlockMeta>(&bytes)
            {
                blocks.push(meta);
            }
        }
        blocks.sort_by_key(|meta| meta.min_start_ns);
        if let Ok(mut guard) = self.blocks.write() {
            *guard = blocks;
        }
        Ok(())
    }

    pub fn all_spans_range(&self, start_ns: i64, end_ns: i64) -> Vec<Span> {
        self.all_spans(start_ns, end_ns)
    }

    pub fn get_trace(&self, trace_id: &str, start_ns: i64, end_ns: i64) -> Vec<Span> {
        let mut spans: Vec<Span> = self
            .all_spans(start_ns, end_ns)
            .into_iter()
            .filter(|span| hex(&span.trace_id) == trace_id)
            .collect();
        spans.sort_by_key(|span| span.start_ns);
        spans
    }

    pub fn search(&self, filter: &TraceFilter, start_ns: i64, end_ns: i64, limit: usize) -> Vec<TraceSummary> {
        let spans = self.all_spans(start_ns, end_ns);
        let mut matched_traces: Vec<String> = spans
            .iter()
            .filter(|span| filter.matches(span))
            .map(|span| hex(&span.trace_id))
            .collect();
        matched_traces.sort();
        matched_traces.dedup();
        let mut grouped: BTreeMap<String, Vec<Span>> = BTreeMap::new();
        for span in spans {
            let trace_id = hex(&span.trace_id);
            if matched_traces.contains(&trace_id) {
                grouped.entry(trace_id).or_default().push(span);
            }
        }
        let mut summaries: Vec<TraceSummary> = grouped
            .into_iter()
            .map(|(trace_id, spans)| {
                let root = spans
                    .iter()
                    .find(|span| span.parent_span_id.is_none())
                    .cloned()
                    .unwrap_or_else(|| spans[0].clone());
                let start = spans.iter().map(|span| span.start_ns).min().unwrap_or(0);
                let end = spans.iter().map(|span| span.end_ns).max().unwrap_or(0);
                TraceSummary {
                    trace_id,
                    root_service: root.service_name(),
                    root_span: root.name.clone(),
                    start_ns: start,
                    duration_ns: (end - start).max(0),
                    span_count: spans.len(),
                    error_count: spans.iter().filter(|span| span.status_code == 2).count(),
                }
            })
            .collect();
        summaries.sort_by_key(|summary| -summary.start_ns);
        if summaries.len() > limit {
            summaries.truncate(limit);
        }
        summaries
    }
}

fn registry() -> &'static Mutex<std::collections::HashMap<String, Arc<TraceStore>>> {
    static REGISTRY: OnceLock<Mutex<std::collections::HashMap<String, Arc<TraceStore>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub fn for_tenant(tenant: &str) -> Result<Arc<TraceStore>, String> {
    let mut map = registry().lock().map_err(|_| "traces registry poisoned".to_string())?;
    if let Some(store) = map.get(tenant) {
        return Ok(Arc::clone(store));
    }
    let mode = std::env::var("TELEMETRY_STORAGE").unwrap_or_else(|_| "local".to_string());
    let root = if mode == "s3-only" {
        std::env::var("S3_ONLY_SCRATCH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("rusttel-s3-only"))
            .join(tenant)
            .join("traces")
    } else {
        crate::tsdb::data_root().join("tenants").join(tenant).join("traces")
    };
    let store = Arc::new(TraceStore::open(root)?);
    map.insert(tenant.to_string(), Arc::clone(&store));
    Ok(store)
}

pub fn reset_registry() {
    if let Ok(mut map) = registry().lock() {
        map.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::model::{AnyValue, Attributes, Scope, SpanKind};

    #[allow(clippy::too_many_arguments)]
    fn span(
        trace: u8,
        span_id: u8,
        parent: Option<u8>,
        service: &str,
        name: &str,
        start: i64,
        end: i64,
        status: u8,
    ) -> Span {
        let mut trace_id = [0u8; 16];
        trace_id[15] = trace;
        let mut span_id_bytes = [0u8; 8];
        span_id_bytes[7] = span_id;
        let parent_span_id = parent.map(|value| {
            let mut bytes = [0u8; 8];
            bytes[7] = value;
            bytes
        });
        let mut resource: Attributes = BTreeMap::new();
        resource.insert("service.name".into(), AnyValue::String(service.into()));
        let mut attributes: Attributes = BTreeMap::new();
        attributes.insert("http.status_code".into(), AnyValue::Int(500));
        Span {
            trace_id,
            span_id: span_id_bytes,
            parent_span_id,
            name: name.into(),
            kind: SpanKind::Server,
            start_ns: start,
            end_ns: end,
            attributes,
            events: vec![],
            links: vec![],
            status_code: status,
            status_message: String::new(),
            resource,
            scope: Scope::default(),
        }
    }

    #[test]
    fn stores_searches_and_fetches_traces() {
        let dir = std::env::temp_dir().join(format!("rusttel-traces-{}", ulid::Ulid::generate()));
        fs::create_dir_all(&dir).unwrap();
        let store = TraceStore::open(&dir).unwrap();
        store
            .push(vec![
                span(1, 1, None, "api", "GET /users", 1_000, 5_000, 0),
                span(1, 2, Some(1), "db", "SELECT", 1_500, 4_000, 2),
                span(2, 3, None, "api", "GET /health", 2_000, 2_100, 0),
            ])
            .unwrap();
        let filter = traceql::parse("").unwrap();
        let summaries = store.search(&filter, 0, 10_000, 10);
        assert_eq!(summaries.len(), 2);
        let filter = traceql::parse("{resource.service.name=\"db\"}").unwrap();
        let summaries = store.search(&filter, 0, 10_000, 10);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].root_service, "api");
        let spans = store.get_trace("00000000000000000000000000000001", 0, 10_000);
        assert_eq!(spans.len(), 2);
        store.flush().unwrap();
        let spans = store.get_trace("00000000000000000000000000000001", 0, 10_000);
        assert_eq!(spans.len(), 2);
        let filter = traceql::parse("{duration > 2us && status = error}").unwrap();
        let summaries = store.search(&filter, 0, 10_000, 10);
        assert_eq!(summaries.len(), 1);
        let _ = fs::remove_dir_all(dir);
    }
}
