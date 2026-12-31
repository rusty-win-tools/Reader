pub mod articles {
    // A failed file rejects the selection. Unreadable entries inside a valid feed
    // still appear as warnings during the per-article review.
    pub fn review_files(paths: &[PathBuf]) -> Result<Batch> {
        let mut batch = Batch::default();
        for path in paths {
            let input =
                file(path).with_context(|| format!("No reports added. {}", path.display()))?;
            batch.articles.extend(input.articles);
            batch.warnings.extend(input.warnings);
            batch.check_limits()?;
        }
        Ok(batch)
    }

    include!(r"..\..\..\src\articles.rs");
}
#[path = r"..\..\..\src\comparison.rs"]
pub mod comparison;
#[path = r"..\..\..\src\feeds.rs"]
pub mod feeds;

pub mod library {
    // The only UI dependency of the original library is its atomic file writer.
    use super::disk as pulse_ui;
    pub fn decode(bytes: &[u8]) -> Result<Library> {
        let mut lib: Library =
            serde_json::from_slice(bytes).context("Cannot open Reader library")?;
        lib.prepare()?;
        Ok(lib)
    }

    include!(r"..\..\..\src\library.rs");
}

pub mod disk {
    use anyhow::{Result, ensure};
    use std::{
        fs::{self, File},
        io::{ErrorKind, Read, Write},
        path::Path,
    };
    use tempfile::NamedTempFile;

    const LIMIT: usize = 48 * 1024 * 1024;

    pub fn snapshot(path: &Path) -> Result<Option<Vec<u8>>> {
        let info = match fs::symlink_metadata(path) {
            Ok(info) => info,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            info.is_file() && info.len() <= LIMIT as u64,
            "Expected a regular library file up to 48 MiB."
        );
        let mut bytes = Vec::new();
        File::open(path)?
            .take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= LIMIT, "Library exceeds 48 MiB.");
        Ok(Some(bytes))
    }

    pub fn commit(path: &Path, expected: &Option<Vec<u8>>, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() <= LIMIT,
            "Library would exceed 48 MiB. Import fewer reports."
        );
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut staged = NamedTempFile::new_in(parent)?;
        staged.write_all(bytes)?;
        staged.as_file().sync_all()?;
        ensure!(
            &snapshot(path)? == expected,
            "Reader library changed on disk. Reopen the app to reload it."
        );
        if expected.is_some() {
            staged.persist(path)?;
        } else {
            staged.persist_noclobber(path)?;
        }
        Ok(())
    }

    pub fn save(path: &Path, bytes: Vec<u8>) -> Result<()> {
        commit(path, &snapshot(path)?, &bytes)
    }

    pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
        let mut staged = NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        staged.write_all(bytes)?;
        staged.as_file().sync_all()?;
        staged.persist_noclobber(path)?;
        Ok(())
    }
}
