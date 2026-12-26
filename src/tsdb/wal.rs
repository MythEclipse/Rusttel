use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use super::labels::LabelSet;

const SERIES: u8 = 1;
const SAMPLES: u8 = 2;

#[derive(Clone, Debug, PartialEq)]
pub enum WalRecord {
    Series { fingerprint: u64, labels: LabelSet },
    Samples { fingerprint: u64, samples: Vec<(i64, f64)> },
}

pub struct Wal {
    dir: PathBuf,
    segment: u32,
    file: File,
}

impl Wal {
    pub fn open(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let mut segments = segment_numbers(dir)?;
        segments.sort_unstable();
        let (segment, file) = match segments.last() {
            Some(&last) => {
                let path = segment_path(dir, last);
                let file = OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .map_err(|error| error.to_string())?;
                (last, file)
            }
            None => {
                let segment = 1;
                let path = segment_path(dir, segment);
                let file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .map_err(|error| error.to_string())?;
                (segment, file)
            }
        };
        Ok(Self {
            dir: dir.to_path_buf(),
            segment,
            file,
        })
    }

    pub fn append_series(&mut self, fingerprint: u64, labels: &LabelSet) -> Result<(), String> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&fingerprint.to_le_bytes());
        payload.extend_from_slice(&(labels.len() as u32).to_le_bytes());
        for (name, value) in labels {
            write_string(&mut payload, name);
            write_string(&mut payload, value);
        }
        self.write_record(SERIES, &payload)
    }

    pub fn append_samples(&mut self, fingerprint: u64, samples: &[(i64, f64)]) -> Result<(), String> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&fingerprint.to_le_bytes());
        payload.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        for (ts, value) in samples {
            payload.extend_from_slice(&ts.to_le_bytes());
            payload.extend_from_slice(&value.to_bits().to_le_bytes());
        }
        self.write_record(SAMPLES, &payload)
    }

    fn write_record(&mut self, kind: u8, payload: &[u8]) -> Result<(), String> {
        let mut header = Vec::with_capacity(5);
        header.push(kind);
        header.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        self.file.write_all(&header).map_err(|error| error.to_string())?;
        self.file.write_all(payload).map_err(|error| error.to_string())?;
        let crc = crc32c::crc32c(payload);
        self.file
            .write_all(&crc.to_le_bytes())
            .map_err(|error| error.to_string())?;
        self.file.flush().map_err(|error| error.to_string())?;
        self.file.sync_data().map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Close the current segment, delete all segments and start a fresh one.
    pub fn reset(&mut self) -> Result<(), String> {
        let dir = self.dir.clone();
        let next = self.segment + 1;
        let new_path = segment_path(&dir, next);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&new_path)
            .map_err(|error| error.to_string())?;
        self.file = file;
        self.segment = next;
        for segment in segment_numbers(&dir)? {
            if segment < next {
                let _ = fs::remove_file(segment_path(&dir, segment));
            }
        }
        Ok(())
    }

    pub fn segment(&self) -> u32 {
        self.segment
    }
}

pub fn replay(dir: &Path) -> Result<Vec<WalRecord>, String> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut segments = segment_numbers(dir)?;
    segments.sort_unstable();
    let mut records = Vec::new();
    for segment in segments {
        let mut bytes = Vec::new();
        File::open(segment_path(dir, segment))
            .map_err(|error| error.to_string())?
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        let mut position = 0usize;
        while position + 9 <= bytes.len() {
            let kind = bytes[position];
            let len = u32::from_le_bytes(bytes[position + 1..position + 5].try_into().unwrap()) as usize;
            let payload_start = position + 5;
            let payload_end = payload_start + len;
            if payload_end + 4 > bytes.len() {
                break; // torn tail record
            }
            let payload = &bytes[payload_start..payload_end];
            let expected = u32::from_le_bytes(bytes[payload_end..payload_end + 4].try_into().unwrap());
            if crc32c::crc32c(payload) != expected {
                break;
            }
            match kind {
                SERIES => {
                    if payload.len() < 12 {
                        break;
                    }
                    let mut cursor = 8usize;
                    let Ok(fp_bytes) = payload[..8].try_into() else {
                        break;
                    };
                    let fingerprint = u64::from_le_bytes(fp_bytes);
                    let count = read_u32(payload, &mut cursor)? as usize;
                    if count > payload.len().saturating_sub(cursor) {
                        break;
                    }
                    let mut labels = Vec::with_capacity(count);
                    for _ in 0..count {
                        let name = read_string(payload, &mut cursor)?;
                        let value = read_string(payload, &mut cursor)?;
                        labels.push((name, value));
                    }
                    records.push(WalRecord::Series { fingerprint, labels });
                }
                SAMPLES => {
                    if payload.len() < 12 {
                        break;
                    }
                    let Ok(fp_bytes) = payload[..8].try_into() else {
                        break;
                    };
                    let fingerprint = u64::from_le_bytes(fp_bytes);
                    let mut cursor = 8usize;
                    let count = read_u32(payload, &mut cursor)? as usize;
                    if count.saturating_mul(16) > payload.len().saturating_sub(cursor) {
                        break;
                    }
                    let mut samples = Vec::with_capacity(count);
                    for _ in 0..count {
                        let ts = i64::from_le_bytes(
                            payload[cursor..cursor + 8]
                                .try_into()
                                .map_err(|_| "truncated samples")?,
                        );
                        cursor += 8;
                        let value = f64::from_bits(u64::from_le_bytes(
                            payload[cursor..cursor + 8]
                                .try_into()
                                .map_err(|_| "truncated samples")?,
                        ));
                        cursor += 8;
                        samples.push((ts, value));
                    }
                    records.push(WalRecord::Samples { fingerprint, samples });
                }
                _ => {}
            }
            position = payload_end + 4;
        }
    }
    Ok(records)
}

/// Rebuild series labels and samples from WAL records.
#[allow(clippy::type_complexity)]
pub fn replay_into_head(dir: &Path) -> Result<HashMap<u64, (LabelSet, Vec<(i64, f64)>)>, String> {
    let mut head: HashMap<u64, (LabelSet, Vec<(i64, f64)>)> = HashMap::new();
    for record in replay(dir)? {
        match record {
            WalRecord::Series { fingerprint, labels } => {
                head.entry(fingerprint).or_insert((labels, Vec::new()));
            }
            WalRecord::Samples { fingerprint, samples } => {
                if let Some((_, existing)) = head.get_mut(&fingerprint) {
                    existing.extend(samples);
                }
            }
        }
    }
    Ok(head)
}

fn segment_path(dir: &Path, segment: u32) -> PathBuf {
    dir.join(format!("{segment:06}"))
}

fn segment_numbers(dir: &Path) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(error) => return Err(error.to_string()),
    };
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        if let Some(name) = entry.file_name().to_str()
            && let Ok(number) = name.parse::<u32>()
        {
            out.push(number);
        }
    }
    Ok(out)
}

fn write_string(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as u32).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let slice = bytes.get(*cursor..*cursor + 4).ok_or("truncated wal")?;
    *cursor += 4;
    Ok(u32::from_le_bytes(slice.try_into().unwrap()))
}

fn read_string(bytes: &[u8], cursor: &mut usize) -> Result<String, String> {
    let len = read_u32(bytes, cursor)? as usize;
    let slice = bytes.get(*cursor..*cursor + len).ok_or("truncated wal")?;
    *cursor += len;
    std::str::from_utf8(slice)
        .map(|value| value.to_string())
        .map_err(|_| "wal string is not utf8".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_and_replays() {
        let dir = std::env::temp_dir().join(format!("rusttel-wal-{}", ulid::Ulid::generate()));
        let mut wal = Wal::open(&dir).unwrap();
        let labels = vec![("__name__".to_string(), "up".to_string())];
        wal.append_series(7, &labels).unwrap();
        wal.append_samples(7, &[(1000, 1.0), (2000, 0.0)]).unwrap();
        drop(wal);
        let head = replay_into_head(&dir).unwrap();
        assert_eq!(head.get(&7).unwrap().0, labels);
        assert_eq!(head.get(&7).unwrap().1.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_torn_tail() {
        let dir = std::env::temp_dir().join(format!("rusttel-wal-{}", ulid::Ulid::generate()));
        let mut wal = Wal::open(&dir).unwrap();
        wal.append_series(1, &vec![("a".to_string(), "b".to_string())]).unwrap();
        drop(wal);
        let path = dir.join("000001");
        let mut bytes = fs::read(&path).unwrap();
        bytes.extend_from_slice(&[2, 255, 255, 255, 255, 0, 0]);
        fs::write(&path, bytes).unwrap();
        let head = replay_into_head(&dir).unwrap();
        assert_eq!(head.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
