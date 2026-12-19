pub mod s3;
pub mod tier;

use std::path::{Path, PathBuf};

use async_trait::async_trait;

#[derive(Debug)]
pub enum StorageError {
    NotFound(String),
    Invalid(String),
    Io(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::NotFound(key) => write!(f, "object not found: {key}"),
            StorageError::Invalid(message) => write!(f, "invalid object key: {message}"),
            StorageError::Io(message) => write!(f, "storage io error: {message}"),
        }
    }
}

impl std::error::Error for StorageError {}

impl From<std::io::Error> for StorageError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::NotFound {
            StorageError::NotFound(error.to_string())
        } else {
            StorageError::Io(error.to_string())
        }
    }
}

/// Object storage abstraction shared by local disk and S3 backends.
#[async_trait]
pub trait ObjectStore: Send + Sync {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<(), StorageError>;
    async fn get(&self, key: &str) -> Result<Vec<u8>, StorageError>;
    async fn delete(&self, key: &str) -> Result<(), StorageError>;
    async fn list(&self, prefix: &str) -> Result<Vec<String>, StorageError>;
    async fn exists(&self, key: &str) -> Result<bool, StorageError>;

    /// Read the last `len` bytes of an object (Parquet footer reads).
    async fn get_tail(&self, key: &str, len: usize) -> Result<Vec<u8>, StorageError> {
        let data = self.get(key).await?;
        let start = data.len().saturating_sub(len);
        Ok(data[start..].to_vec())
    }
}

/// Validate and normalize an object key so it cannot escape the root directory.
pub fn normalize_key(key: &str) -> Result<String, StorageError> {
    let trimmed = key.trim_start_matches('/');
    if trimmed.is_empty() {
        return Err(StorageError::Invalid("empty key".to_string()));
    }
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains('\\') {
            return Err(StorageError::Invalid(key.to_string()));
        }
    }
    Ok(trimmed.to_string())
}

pub struct LocalStore {
    root: PathBuf,
}

impl LocalStore {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path_for(&self, key: &str) -> Result<PathBuf, StorageError> {
        let key = normalize_key(key)?;
        Ok(self.root.join(key))
    }
}

#[async_trait]
impl ObjectStore for LocalStore {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<(), StorageError> {
        let path = self.path_for(key)?;
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&path, data).await?;
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>, StorageError> {
        let path = self.path_for(key)?;
        match tokio::fs::read(&path).await {
            Ok(data) => Ok(data),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(StorageError::NotFound(key.to_string())),
            Err(error) => Err(StorageError::Io(error.to_string())),
        }
    }

    async fn delete(&self, key: &str) -> Result<(), StorageError> {
        let path = self.path_for(key)?;
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(StorageError::Io(error.to_string())),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
        let prefix = prefix.trim_start_matches('/').to_string();
        let mut out = Vec::new();
        let root = self.root.clone();
        let walker = walk(&root, &root, &prefix, &mut out);
        let _ = walker;
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            let mut entries = match tokio::fs::read_dir(&dir).await {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(StorageError::Io(error.to_string())),
            };
            while let Some(entry) = entries.next_entry().await? {
                let path = entry.path();
                let file_type = entry.file_type().await?;
                if file_type.is_dir() {
                    stack.push(path);
                } else if file_type.is_file()
                    && let Ok(relative) = path.strip_prefix(&self.root)
                {
                    let key = relative.to_string_lossy().replace('\\', "/");
                    if key.starts_with(&prefix) {
                        out.push(key);
                    }
                }
            }
        }
        out.sort();
        Ok(out)
    }

    async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        let path = self.path_for(key)?;
        Ok(tokio::fs::metadata(&path).await.is_ok())
    }
}

fn walk(_root: &Path, _dir: &Path, _prefix: &str, _out: &mut Vec<String>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_store_round_trip() {
        let root = std::env::temp_dir().join(format!("rusttel-store-{}", ulid::Ulid::generate()));
        let store = LocalStore::new(&root);
        store.put("a/b/c.bin", vec![1, 2, 3]).await.unwrap();
        assert!(store.exists("a/b/c.bin").await.unwrap());
        assert_eq!(store.get("a/b/c.bin").await.unwrap(), vec![1, 2, 3]);
        assert_eq!(store.list("a/").await.unwrap(), vec!["a/b/c.bin".to_string()]);
        assert_eq!(store.get_tail("a/b/c.bin", 2).await.unwrap(), vec![2, 3]);
        store.delete("a/b/c.bin").await.unwrap();
        assert!(!store.exists("a/b/c.bin").await.unwrap());
        assert!(matches!(store.get("a/b/c.bin").await, Err(StorageError::NotFound(_))));
        assert!(matches!(
            store.put("../escape", vec![]).await,
            Err(StorageError::Invalid(_))
        ));
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
