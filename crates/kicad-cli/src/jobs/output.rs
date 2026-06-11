//! Port of the jobset output handlers:
//! - `common/jobs/jobs_output_folder.cpp` (`JOBS_OUTPUT_FOLDER`)
//! - `common/jobs/jobs_output_archive.cpp` (`JOBS_OUTPUT_ARCHIVE`)
//! - the file-copy primitives from `common/gestfich.cpp`
//!   (`CopyDirectory`, `CopyFilesOrDirectory`).

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::jobs::jobset::{DestinationType, JobsetDestination};
use crate::jobs::runner::ProjectContext;
use crate::jobs::textvars;

/// `JOBS_OUTPUT_HANDLER::OutputPrecheck` — both handlers require a non-empty
/// `output_path` (folder.cpp:72, archive.cpp:38).
pub fn output_precheck(dest: &JobsetDestination) -> bool {
    !dest.output_path().is_empty()
}

/// Resolve the destination's `output_path`: normalise separators, expand
/// `${...}` text vars and env vars, expand a leading `~`, and (for archive)
/// ensure the `.zip` extension — mirroring the head of `HandleOutputs`.
fn resolve_output_path(dest: &JobsetDestination, project: &ProjectContext) -> String {
    let mut path = dest.output_path().replace('\\', "/");
    path = textvars::expand_text_vars(&path, project);
    path = textvars::expand_env_vars(&path);

    if let Some(rest) = path.strip_prefix('~') {
        if let Ok(home) = std::env::var("HOME") {
            path = format!("{home}{rest}");
        }
    }

    if dest.dest_type == DestinationType::Archive {
        path = ensure_extension(&path, "zip");
    }

    path
}

/// `EnsureFileExtension` — append `.ext` if the path doesn't already end in it.
fn ensure_extension(path: &str, ext: &str) -> String {
    let want = format!(".{ext}");
    if path.to_ascii_lowercase().ends_with(&want.to_ascii_lowercase()) {
        path.to_string()
    } else {
        format!("{path}{want}")
    }
}

/// `HandleOutputs` for the destination's handler type. On success returns the
/// resolved output path (`m_lastResolvedOutputPath`).
pub fn handle_outputs(
    dest: &JobsetDestination,
    base_temp_path: &Path,
    project: &ProjectContext,
    paths_with_overwrite_disallowed: &[PathBuf],
) -> io::Result<String> {
    let out_path = resolve_output_path(dest, project);
    // A relative output path is taken relative to the project directory (the
    // CLI runs with cwd at the project; C++ resolves relative to cwd which the
    // command sets to the project). We anchor to project_path for determinism.
    let abs_out = anchor(&out_path, &project.project_path);

    match dest.dest_type {
        DestinationType::Folder => {
            handle_folder_output(base_temp_path, &abs_out, paths_with_overwrite_disallowed)?;
            Ok(abs_out.to_string_lossy().into_owned())
        }
        DestinationType::Archive => {
            handle_archive_output(base_temp_path, &abs_out)?;
            Ok(abs_out.to_string_lossy().into_owned())
        }
    }
}

fn anchor(path: &str, base: &Path) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// `JOBS_OUTPUT_FOLDER::HandleOutputs` (folder.cpp:33): mkdir -p the output dir,
/// then copy the temp dir's contents into it.
fn handle_folder_output(
    base_temp_path: &Path,
    output_path: &Path,
    paths_with_overwrite_disallowed: &[PathBuf],
) -> io::Result<()> {
    if !output_path.is_dir() {
        std::fs::create_dir_all(output_path)?;
    }
    copy_directory(base_temp_path, output_path, paths_with_overwrite_disallowed)
}

/// `JOBS_OUTPUT_ARCHIVE::HandleOutputs` (archive.cpp:47): mkdir -p the parent,
/// then zip the temp dir's contents into `output_path`.
fn handle_archive_output(base_temp_path: &Path, output_path: &Path) -> io::Result<()> {
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            std::fs::create_dir_all(parent)?;
        }
    }
    zip_directory(base_temp_path, output_path)
}

/// `CopyDirectory` (gestfich.cpp): recursively copy `src` into `dst`, skipping
/// any destination path in `disallow_overwrite` that already exists.
fn copy_directory(src: &Path, dst: &Path, disallow_overwrite: &[PathBuf]) -> io::Result<()> {
    for entry in walk(src)? {
        let rel = entry.strip_prefix(src).unwrap();
        let target = dst.join(rel);

        if entry.is_dir() {
            std::fs::create_dir_all(&target)?;
        } else {
            if target.exists() && disallow_overwrite.iter().any(|p| p == &target) {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&entry, &target)?;
        }
    }
    Ok(())
}

/// `CopyFilesOrDirectory` (gestfich.cpp): copy a file or directory tree from
/// `src` to `dst`, recording every destination file written into `written`.
/// `overwrite=false` skips existing files.
pub fn copy_files_or_dir(
    src: &Path,
    dst: &Path,
    overwrite: bool,
    written: &mut Vec<PathBuf>,
) -> io::Result<()> {
    if src.is_dir() {
        for entry in walk(src)? {
            let rel = entry.strip_prefix(src).unwrap();
            let target = dst.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&target)?;
            } else {
                if target.exists() && !overwrite {
                    continue;
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&entry, &target)?;
                written.push(target);
            }
        }
    } else if src.is_file() {
        // dst may be a directory (copy into) or a file path.
        let target = if dst.is_dir() || dst.to_string_lossy().ends_with('/') {
            dst.join(src.file_name().unwrap_or_default())
        } else {
            dst.to_path_buf()
        };
        if !target.exists() || overwrite {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(src, &target)?;
            written.push(target);
        }
    }
    Ok(())
}

/// Recursively list every path (files and dirs) under `root`, sorted for stable
/// archive/copy ordering.
fn walk(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                out.push(path.clone());
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// `wxZipOutputStream` analogue: pack everything under `base` into a `.zip` at
/// `output_path`. Uses Deflate (matching wx's default compressed entries).
fn zip_directory(base: &Path, output_path: &Path) -> io::Result<()> {
    use zip::write::SimpleFileOptions;

    let file = std::fs::File::create(output_path)?;
    let mut zip = zip::ZipWriter::new(file);
    let options =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    for entry in walk(base)? {
        let rel = entry.strip_prefix(base).unwrap();
        // zip entries always use forward slashes.
        let name = rel.to_string_lossy().replace('\\', "/");
        if name.is_empty() {
            continue;
        }
        if entry.is_dir() {
            zip.add_directory(format!("{name}/"), options)
                .map_err(zip_err)?;
        } else {
            zip.start_file(name, options).map_err(zip_err)?;
            let data = std::fs::read(&entry)?;
            zip.write_all(&data)?;
        }
    }

    zip.finish().map_err(zip_err)?;
    Ok(())
}

fn zip_err(e: zip::result::ZipError) -> io::Error {
    io::Error::other(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_ext() {
        assert_eq!(ensure_extension("a/b", "zip"), "a/b.zip");
        assert_eq!(ensure_extension("a/b.zip", "zip"), "a/b.zip");
        assert_eq!(ensure_extension("a/b.ZIP", "zip"), "a/b.ZIP");
    }
}
