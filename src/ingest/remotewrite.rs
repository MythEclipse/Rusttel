use prost::Message;

use crate::tsdb::labels::{LabelSet, canonicalize};

#[derive(Clone, PartialEq, Message)]
struct WriteRequest {
    #[prost(message, repeated, tag = "1")]
    timeseries: Vec<TimeSeries>,
}

#[derive(Clone, PartialEq, Message)]
struct TimeSeries {
    #[prost(message, repeated, tag = "1")]
    labels: Vec<Label>,
    #[prost(message, repeated, tag = "2")]
    samples: Vec<Sample>,
}

#[derive(Clone, PartialEq, Message)]
struct Label {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(string, tag = "2")]
    value: String,
}

#[derive(Clone, PartialEq, Message)]
struct Sample {
    #[prost(double, tag = "1")]
    value: f64,
    #[prost(int64, tag = "2")]
    timestamp: i64,
}

pub struct RemoteWriteSeries {
    pub labels: LabelSet,
    pub samples: Vec<(i64, f64)>,
}

const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

/// Decode a Prometheus remote-write request (snappy-compressed protobuf).
pub fn decode(body: &[u8]) -> Result<Vec<RemoteWriteSeries>, String> {
    let decoded_len =
        snap::raw::decompress_len(body).map_err(|error| format!("snappy length check failed: {error}"))?;
    if decoded_len > MAX_DECOMPRESSED_BYTES {
        return Err("decompressed remote-write body exceeds size limit".to_string());
    }
    let decompressed = snap::raw::Decoder::new()
        .decompress_vec(body)
        .map_err(|error| format!("snappy decode failed: {error}"))?;
    decode_uncompressed(&decompressed)
}

pub fn decode_uncompressed(bytes: &[u8]) -> Result<Vec<RemoteWriteSeries>, String> {
    let request = WriteRequest::decode(bytes).map_err(|error| format!("protobuf decode failed: {error}"))?;
    let mut out = Vec::with_capacity(request.timeseries.len());
    for series in request.timeseries {
        let labels = canonicalize(
            series
                .labels
                .into_iter()
                .map(|label| (label.name, label.value))
                .collect(),
        );
        if labels.is_empty() {
            continue;
        }
        let samples: Vec<(i64, f64)> = series
            .samples
            .into_iter()
            .map(|sample| (sample.timestamp, sample.value))
            .collect();
        out.push(RemoteWriteSeries { labels, samples });
    }
    Ok(out)
}

/// Encode series into a snappy-compressed Prometheus remote-write request.
pub fn encode(series: &[RemoteWriteSeries]) -> Vec<u8> {
    let request = WriteRequest {
        timeseries: series
            .iter()
            .map(|item| TimeSeries {
                labels: item
                    .labels
                    .iter()
                    .map(|(name, value)| Label {
                        name: name.clone(),
                        value: value.clone(),
                    })
                    .collect(),
                samples: item
                    .samples
                    .iter()
                    .map(|(timestamp, value)| Sample {
                        value: *value,
                        timestamp: *timestamp,
                    })
                    .collect(),
            })
            .collect(),
    };
    let mut encoded = Vec::new();
    request.encode(&mut encoded).expect("encode write request");
    snap::raw::Encoder::new()
        .compress_vec(&encoded)
        .expect("snappy compress")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_snappy_protobuf() {
        let request = WriteRequest {
            timeseries: vec![TimeSeries {
                labels: vec![
                    Label {
                        name: "__name__".into(),
                        value: "up".into(),
                    },
                    Label {
                        name: "job".into(),
                        value: "api".into(),
                    },
                ],
                samples: vec![Sample {
                    value: 1.0,
                    timestamp: 1000,
                }],
            }],
        };
        let mut encoded = Vec::new();
        request.encode(&mut encoded).unwrap();
        let compressed = snap::raw::Encoder::new().compress_vec(&encoded).unwrap();
        let decoded = decode(&compressed).unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].labels[0], ("__name__".to_string(), "up".to_string()));
        assert_eq!(decoded[0].samples, vec![(1000, 1.0)]);
    }
}
