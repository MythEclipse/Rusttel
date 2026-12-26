use std::path::{Path, PathBuf};

use laravel::console::{Console, command};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize)]
struct Manifest {
    created_at: String,
    files: Vec<FileEntry>,
}

#[derive(Serialize, Deserialize)]
struct FileEntry {
    path: String,
    size: u64,
    sha256: String,
}

fn collect_files(root: &Path, current: &Path, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
    if !current.exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
            out.push((relative, path));
        }
    }
    Ok(())
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>())
}

fn copy_recursive(source: &Path, dest: &Path) -> Result<usize, String> {
    let mut files = Vec::new();
    collect_files(source, source, &mut files).map_err(|error| error.to_string())?;
    for (relative, path) in &files {
        let target = dest.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::copy(path, &target).map_err(|error| format!("copy {}: {error}", path.display()))?;
    }
    Ok(files.len())
}

fn default_backup_dir() -> PathBuf {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    PathBuf::from("storage/backups").join(stamp.to_string())
}

/// Back up local telemetry storage (metrics, logs, traces) with a checksummed manifest.
#[command("telemetry:backup")]
pub async fn telemetry_backup(
    /// Destination directory (defaults to storage/backups/<timestamp>).
    #[arg(long)]
    to: Option<PathBuf>,
    /// Also upload the backup to the configured S3 disk under backups/<name>/.
    #[arg(long)]
    s3: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let root = crate::tsdb::data_root();
    if !root.exists() {
        console.info(format!("nothing to back up: {} does not exist", root.display()));
        return Ok(());
    }
    let dest = to.unwrap_or_else(default_backup_dir);
    std::fs::create_dir_all(&dest).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let data_dest = dest.join("telemetry");
    let copied = copy_recursive(&root, &data_dest).map_err(laravel::Error::msg)?;

    let mut files = Vec::new();
    collect_files(&data_dest, &data_dest, &mut files).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let mut entries = Vec::new();
    for (relative, path) in &files {
        let metadata = std::fs::metadata(path).map_err(|error| laravel::Error::msg(error.to_string()))?;
        entries.push(FileEntry {
            path: relative.clone(),
            size: metadata.len(),
            sha256: sha256_file(path).map_err(|error| laravel::Error::msg(error.to_string()))?,
        });
    }
    let manifest = Manifest {
        created_at: chrono::Utc::now().to_rfc3339(),
        files: entries,
    };
    let manifest_text =
        serde_json::to_string_pretty(&manifest).map_err(|error| laravel::Error::msg(error.to_string()))?;
    std::fs::write(dest.join("manifest.json"), manifest_text)
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    if s3 {
        let disk = laravel::storage::disk("s3").map_err(|error| laravel::Error::msg(error.to_string()))?;
        let name = dest
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "backup".to_string());
        let mut uploaded = 0usize;
        let mut all = Vec::new();
        collect_files(&dest, &dest, &mut all).map_err(|error| laravel::Error::msg(error.to_string()))?;
        for (relative, path) in &all {
            let key = format!("backups/{name}/{relative}");
            let bytes = std::fs::read(path).map_err(|error| laravel::Error::msg(error.to_string()))?;
            disk.put(&key, bytes)
                .await
                .map_err(|error| laravel::Error::msg(error.to_string()))?;
            uploaded += 1;
        }
        console.success(format!(
            "backed up {copied} file(s) to {} and uploaded {uploaded} object(s) to S3 backups/{name}/",
            dest.display()
        ));
    } else {
        console.success(format!("backed up {copied} file(s) to {}", dest.display()));
    }
    Ok(())
}

/// Restore local telemetry storage from a backup directory produced by telemetry:backup.
#[command("telemetry:restore")]
pub async fn telemetry_restore(
    /// Backup directory containing manifest.json and telemetry/.
    from: PathBuf,
    /// Verify checksums but do not overwrite local files.
    #[arg(long)]
    verify_only: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let manifest_text = std::fs::read_to_string(from.join("manifest.json"))
        .map_err(|error| laravel::Error::msg(format!("read manifest: {error}")))?;
    let manifest: Manifest =
        serde_json::from_str(&manifest_text).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let source = from.join("telemetry");
    for entry in &manifest.files {
        let rel = std::path::Path::new(&entry.path);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_)))
        {
            return Err(laravel::Error::msg(format!(
                "invalid backup path in manifest: {:?}",
                entry.path
            )));
        }
        let path = source.join(rel);
        let actual = sha256_file(&path).map_err(|error| laravel::Error::msg(format!("{}: {error}", path.display())))?;
        if actual != entry.sha256 {
            return Err(laravel::Error::msg(format!(
                "checksum mismatch for {} (expected {}, got {actual})",
                entry.path, entry.sha256
            )));
        }
    }
    if verify_only {
        console.success(format!(
            "verified {} file(s) from backup {}",
            manifest.files.len(),
            manifest.created_at
        ));
        return Ok(());
    }
    let root = crate::tsdb::data_root();
    let copied = copy_recursive(&source, &root).map_err(laravel::Error::msg)?;
    crate::tsdb::reset_registry();
    crate::logs::reset_registry();
    crate::traces::reset_registry();
    console.success(format!(
        "restored {copied} file(s) into {} ({} backup)",
        root.display(),
        manifest.created_at
    ));
    Ok(())
}
