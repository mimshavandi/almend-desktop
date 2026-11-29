//! Reads a skill folder safely (ADR-0023 §2): symbolic links are never followed, special
//! files aren't opened, every size and count has a limit, and a file that changes between
//! listing and reading isn't used. Anything not read is recorded as a gap.

use crate::{FileCoverage, Gap, Limits, ScanError, surface};
use std::fs::{self, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Bytes looked at to tell a binary from text, and to find executable magic.
const SNIFF_BYTES: usize = 8192;

pub struct File {
    pub path: String,
    /// The text to match; `None` when nothing of it can be matched.
    pub text: Option<String>,
    pub coverage: FileCoverage,
}

impl File {
    /// Text that isn't on disk (a tool description): treated as instructions.
    pub fn text(name: &str, text: &str, limits: &Limits) -> Self {
        let cap = usize::try_from(limits.max_file_bytes).unwrap_or(usize::MAX);
        let (kept, gaps) = if text.len() > cap {
            let mut end = cap;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            (&text[..end], vec![Gap::TooLarge])
        } else {
            (text, vec![])
        };
        Self {
            path: name.to_owned(),
            text: Some(kept.to_owned()),
            coverage: FileCoverage {
                path: name.to_owned(),
                executable: false,
                critical: true,
                gaps,
            },
        }
    }

    fn gap(path: String, executable: bool, gap: Gap) -> Self {
        let critical = surface::is_coverage_critical(&path, executable)
            // What it is can't be known without reading it.
            || matches!(gap, Gap::Symlink | Gap::SpecialFile | Gap::Changed | Gap::EntryCount | Gap::Depth);
        Self {
            coverage: FileCoverage {
                path: path.clone(),
                executable,
                critical,
                gaps: vec![gap],
            },
            path,
            text: None,
        }
    }
}

#[derive(Default)]
pub struct Tree {
    pub files: Vec<File>,
    pub skipped_binary: Vec<String>,
}

impl Tree {
    pub fn single(file: File) -> Self {
        Self {
            files: vec![file],
            skipped_binary: vec![],
        }
    }
}

fn io(path: &Path, e: std::io::Error) -> ScanError {
    ScanError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    }
}

/// Reads `root`, a skill folder or one file. The root itself must not be a symbolic link.
pub fn read_tree(root: &Path, limits: &Limits) -> Result<Tree, ScanError> {
    let meta = fs::symlink_metadata(root).map_err(|e| io(root, e))?;
    let mut reader = Reader {
        limits,
        total: 0,
        tree: Tree::default(),
    };
    if meta.file_type().is_symlink() {
        return Err(ScanError::Target(format!(
            "{} is a symbolic link; scan what it points to instead",
            root.display()
        )));
    }
    if meta.is_file() {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        reader.file(root, name, &meta);
        return Ok(reader.tree);
    }
    if !meta.is_dir() {
        return Err(ScanError::Target(format!(
            "{} isn't a file or folder",
            root.display()
        )));
    }
    reader.walk(root)?;
    reader.tree.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(reader.tree)
}

struct Reader<'a> {
    limits: &'a Limits,
    total: u64,
    tree: Tree,
}

impl Reader<'_> {
    fn walk(&mut self, root: &Path) -> Result<(), ScanError> {
        // (folder, its path inside the skill, its depth)
        let mut stack: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
        let mut entries = 0usize;
        while let Some((dir, rel, depth)) = stack.pop() {
            let mut list: Vec<_> = fs::read_dir(&dir)
                .map_err(|e| io(&dir, e))?
                .collect::<Result<_, _>>()
                .map_err(|e| io(&dir, e))?;
            list.sort_by_key(|e| e.file_name());
            for entry in list {
                entries += 1;
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = if rel.is_empty() {
                    name
                } else {
                    format!("{rel}/{name}")
                };
                if entries > self.limits.max_entries {
                    // Nothing past here is known: one gap stands for the rest.
                    self.tree
                        .files
                        .push(File::gap(path, false, Gap::EntryCount));
                    return Ok(());
                }
                let full = entry.path();
                let meta = match fs::symlink_metadata(&full) {
                    Ok(m) => m,
                    Err(_) => {
                        self.tree.files.push(File::gap(path, false, Gap::ReadError));
                        continue;
                    }
                };
                let ft = meta.file_type();
                if ft.is_symlink() {
                    self.tree.files.push(File::gap(path, false, Gap::Symlink));
                } else if ft.is_dir() {
                    if depth + 1 > self.limits.max_depth {
                        self.tree.files.push(File::gap(path, false, Gap::Depth));
                    } else {
                        stack.push((full, path, depth + 1));
                    }
                } else if ft.is_file() {
                    self.file(&full, path, &meta);
                } else {
                    self.tree
                        .files
                        .push(File::gap(path, false, Gap::SpecialFile));
                }
            }
        }
        Ok(())
    }

    fn file(&mut self, full: &Path, path: String, listed: &Metadata) {
        let by_name = surface::is_executable(&path, &[], exec_bit(listed));
        let left = self.limits.max_total_bytes.saturating_sub(self.total);
        if left == 0 {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::TotalBytes));
            return;
        }
        let Ok(mut handle) = fs::File::open(full) else {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::ReadError));
            return;
        };
        // The file opened must be the one listed: not swapped for a link or another file.
        let Ok(opened) = handle.metadata() else {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::ReadError));
            return;
        };
        if !opened.is_file() || !same_file(listed, &opened) {
            self.tree.files.push(File::gap(path, by_name, Gap::Changed));
            return;
        }
        let cap = self.limits.max_file_bytes.min(left);
        let mut bytes = Vec::new();
        if (&mut handle).take(cap + 1).read_to_end(&mut bytes).is_err() {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::ReadError));
            return;
        }
        let mut gaps = Vec::new();
        if bytes.len() as u64 > cap {
            bytes.truncate(usize::try_from(cap).unwrap_or(usize::MAX));
            gaps.push(if cap < self.limits.max_file_bytes {
                Gap::TotalBytes
            } else {
                Gap::TooLarge
            });
        }
        self.total += bytes.len() as u64;
        let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
        let executable = surface::is_executable(&path, head, exec_bit(&opened));
        if head.contains(&0) {
            if executable {
                self.tree.files.push(File::gap(path, true, Gap::Binary));
            } else {
                self.tree.skipped_binary.push(path);
            }
            return;
        }
        let critical = surface::is_coverage_critical(&path, executable);
        self.tree.files.push(File {
            text: Some(String::from_utf8_lossy(&bytes).into_owned()),
            coverage: FileCoverage {
                path: path.clone(),
                executable,
                critical,
                gaps,
            },
            path,
        });
    }
}

#[cfg(unix)]
fn exec_bit(m: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn exec_bit(_: &Metadata) -> bool {
    false
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// Without inode numbers in std, the size and modification time stand in.
#[cfg(not(unix))]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}
