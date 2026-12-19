use async_trait::async_trait;
use laravel::stream::TryStreamExt;

use super::{ObjectStore, StorageError, normalize_key};

/// ObjectStore backed by the Laravel `s3` filesystem disk (AWS_* env vars).
pub struct S3Store {
    disk: String,
}

impl S3Store {
    pub fn new() -> Self {
        Self { disk: "s3".to_string() }
    }

    pub fn with_disk(disk: impl Into<String>) -> Self {
        Self { disk: disk.into() }
    }

    fn map_error(error: laravel::Error) -> StorageError {
        StorageError::Io(error.to_string())
    }
}

impl Default for S3Store {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ObjectStore for S3Store {
    async fn put(&self, key: &str, data: Vec<u8>) -> Result<(), StorageError> {
        let key = normalize_key(key)?;
        let disk = laravel::storage::disk(&self.disk).map_err(Self::map_error)?;
        disk.put(&key, data).await.map_err(Self::map_error)
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>, StorageError> {
        let key = normalize_key(key)?;
        let disk = laravel::storage::disk(&self.disk).map_err(Self::map_error)?;
        match disk.get(&key).await {
            Ok(bytes) => Ok(bytes.to_vec()),
            Err(error) => Err(Self::map_error(error)),
        }
    }

    async fn delete(&self, key: &str) -> Result<(), StorageError> {
        let key = normalize_key(key)?;
        let disk = laravel::storage::disk(&self.disk).map_err(Self::map_error)?;
        disk.delete(&key).await.map_err(Self::map_error)
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
        let disk = laravel::storage::disk(&self.disk).map_err(Self::map_error)?;
        let stream = disk.all_files(prefix);
        let files: Vec<String> = stream.try_collect().await.map_err(Self::map_error)?;
        Ok(files)
    }

    async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        let key = normalize_key(key)?;
        let disk = laravel::storage::disk(&self.disk).map_err(Self::map_error)?;
        disk.exists(&key).await.map_err(Self::map_error)
    }
}
