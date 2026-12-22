//! Constrain guest file tools to their private, per-run scratch directory.

use std::path::{Component, Path, PathBuf};

pub(super) fn relative_pattern(pattern: &Path) -> bool {
    pattern
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// Existing paths must resolve inside `root`. For a new file, walk back to its nearest
/// existing ancestor so a symlink in the parent cannot redirect the write outside.
pub(super) async fn confine(path: &Path, root: &Path) -> anyhow::Result<PathBuf> {
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        anyhow::bail!("本轮文件工具只能访问临时目录内的路径，不支持 `..`。");
    }
    let real_root = tokio::fs::canonicalize(root).await?;
    if !path.starts_with(root) && !path.starts_with(&real_root) {
        anyhow::bail!("本轮文件工具只能访问临时目录内的路径。");
    }
    let mut ancestor = path;
    loop {
        match tokio::fs::symlink_metadata(ancestor).await {
            Ok(_) => {
                let real = tokio::fs::canonicalize(ancestor).await?;
                if !real.starts_with(&real_root) {
                    anyhow::bail!("路径指向本轮临时目录之外，未访问。");
                }
                let tail = path.strip_prefix(ancestor)?;
                return Ok(if tail.as_os_str().is_empty() {
                    real
                } else {
                    real.join(tail)
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                ancestor = ancestor.parent().ok_or(error)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workspace_blocks_traversal_and_symlink_parents() {
        let root = super::super::ScratchDir::new(&std::env::temp_dir()).unwrap();
        let other = super::super::ScratchDir::new(&std::env::temp_dir()).unwrap();
        let path = root.path();
        assert!(confine(&path.join("notes/new.txt"), path).await.is_ok());
        assert!(confine(&path.join("../other.txt"), path).await.is_err());
        assert!(confine(&other.path().join("new.txt"), path).await.is_err());
        std::os::unix::fs::symlink(other.path(), path.join("escape")).unwrap();
        assert!(confine(&path.join("escape/new.txt"), path).await.is_err());
        std::os::unix::fs::symlink(other.path().join("missing"), path.join("dangling")).unwrap();
        assert!(confine(&path.join("dangling"), path).await.is_err());
        assert!(!relative_pattern(Path::new("*/../*")));
        assert!(!relative_pattern(Path::new("/etc/*")));
        assert!(relative_pattern(Path::new("./**/*.md")));
    }
}
