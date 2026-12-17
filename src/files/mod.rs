use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use walkdir_like::collect_files_recursive;

use crate::config::AppConfig;
use crate::error::{AppError, AppResult};
use crate::store::Store;
use crate::validation::validate_octal_mode;

const MAX_EDIT_FILE_BYTES: u64 = 5 * 1024 * 1024; // 5 MB safety limit

#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub mode: String,
    pub owner: String,
    pub modified: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectQuickJump {
    pub id: String,
    pub name: String,
    pub category: String,
    pub path: String,
    pub sub_paths: Vec<ProjectSubPath>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectSubPath {
    pub label: String,
    pub path: String,
}

pub fn default_root(cfg: &AppConfig) -> PathBuf {
    if cfg.is_linux_prod {
        PathBuf::from("/var/www")
    } else {
        std::fs::canonicalize(&cfg.data_dir)
            .unwrap_or_else(|_| cfg.data_dir.clone())
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| cfg.apps_dir.clone())
    }
}

/// Resolves and canonicalizes a requested filesystem path safely.
/// On non-root dev mode, restricts browsing inside `lonecp-data` sandbox;
/// on Linux production root mode, allows full server paths while blocking `/proc`, `/sys`, `/dev`.
pub fn resolve_safe_path(cfg: &AppConfig, raw: &str, must_exist: bool) -> AppResult<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(default_root(cfg));
    }

    let candidate = PathBuf::from(trimmed);
    let abs = if candidate.is_absolute() {
        candidate
    } else {
        default_root(cfg).join(candidate)
    };

    let canonical = if must_exist {
        std::fs::canonicalize(&abs).map_err(|_| AppError::not_found("Path does not exist"))?
    } else {
        canonicalize_with_nonexistent_leaf(&abs)?
    };

    if cfg.is_linux_prod {
        for blocked in ["/proc", "/sys", "/dev"] {
            if canonical == Path::new(blocked) || canonical.starts_with(blocked) {
                return Err(AppError::forbidden("Access to virtual kernel filesystems is denied"));
            }
        }
    } else {
        let sandbox = std::fs::canonicalize(default_root(cfg)).unwrap_or_else(|_| default_root(cfg));
        if !canonical.starts_with(&sandbox) {
            return Err(AppError::forbidden("Dev mode restricts File Manager to workspace sandbox"));
        }
    }

    Ok(canonical)
}

fn canonicalize_with_nonexistent_leaf(path: &Path) -> AppResult<PathBuf> {
    if path.exists() {
        return std::fs::canonicalize(path).map_err(|e| AppError::bad_request(e.to_string()));
    }
    let parent = path
        .parent()
        .ok_or_else(|| AppError::bad_request("Invalid target path"))?;
    let leaf = path
        .file_name()
        .ok_or_else(|| AppError::bad_request("Missing filename"))?;
    if leaf == "." || leaf == ".." {
        return Err(AppError::bad_request("Invalid path segment"));
    }
    let canon_parent = std::fs::canonicalize(parent)
        .map_err(|_| AppError::not_found("Parent directory does not exist"))?;
    Ok(canon_parent.join(leaf))
}

pub fn list_directory(cfg: &AppConfig, raw_path: &str, search: Option<&str>) -> AppResult<(String, Vec<FileEntry>)> {
    let dir = resolve_safe_path(cfg, raw_path, true)?;
    if !dir.is_dir() {
        return Err(AppError::bad_request("Target path is not a directory"));
    }

    let q = search.map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let mut entries = Vec::new();
    let read_dir = std::fs::read_dir(&dir)?;

    for item in read_dir.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        if !q.is_empty() && !name.to_ascii_lowercase().contains(&q) {
            continue;
        }
        let path = item.path();
        let sym_meta = std::fs::symlink_metadata(&path).ok();
        let meta = std::fs::metadata(&path).ok().or_else(|| sym_meta.clone());

        let (is_dir, is_symlink, size, mode, owner, modified) = match meta {
            Some(m) => {
                let is_sym = sym_meta.as_ref().map(|sm| sm.file_type().is_symlink()).unwrap_or(false);
                let mod_str = m
                    .modified()
                    .ok()
                    .map(|t| {
                        let dt: chrono::DateTime<chrono::Utc> = t.into();
                        dt.format("%Y-%m-%d %H:%M:%S").to_string()
                    })
                    .unwrap_or_default();
                let (mode_str, owner_str) = format_perms_and_owner(&m);
                (m.is_dir(), is_sym, if m.is_dir() { 0 } else { m.len() }, mode_str, owner_str, mod_str)
            }
            None => (false, false, 0, "0000".to_string(), "unknown".to_string(), String::new()),
        };

        entries.push(FileEntry {
            name,
            path: path.to_string_lossy().to_string(),
            is_dir,
            is_symlink,
            size,
            mode,
            owner,
            modified,
        });
    }

    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
    Ok((dir.to_string_lossy().to_string(), entries))
}

fn format_perms_and_owner(meta: &std::fs::Metadata) -> (String, String) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let mode = format!("{:04o}", meta.permissions().mode() & 0o7777);
        let owner = format!("{}:{}", meta.uid(), meta.gid());
        (mode, owner)
    }
    #[cfg(not(unix))]
    {
        let mode = if meta.permissions().readonly() {
            "0444"
        } else {
            "0644"
        };
        (mode.to_string(), "local".to_string())
    }
}

pub fn read_text_file(cfg: &AppConfig, raw_path: &str) -> AppResult<String> {
    let path = resolve_safe_path(cfg, raw_path, true)?;
    if path.is_dir() {
        return Err(AppError::bad_request("Cannot edit a directory"));
    }
    let meta = std::fs::metadata(&path)?;
    if meta.len() > MAX_EDIT_FILE_BYTES {
        return Err(AppError::bad_request("File exceeds 5 MB inline editor limit"));
    }
    let bytes = std::fs::read(&path)?;
    String::from_utf8(bytes).map_err(|_| AppError::bad_request("Binary file cannot be opened in text editor"))
}

pub fn write_text_file(cfg: &AppConfig, raw_path: &str, content: &str) -> AppResult<()> {
    if content.len() as u64 > MAX_EDIT_FILE_BYTES {
        return Err(AppError::bad_request("Content exceeds 5 MB limit"));
    }
    let path = resolve_safe_path(cfg, raw_path, false)?;
    std::fs::write(&path, content.as_bytes())?;
    Ok(())
}

pub fn create_directory(cfg: &AppConfig, raw_path: &str) -> AppResult<()> {
    let path = resolve_safe_path(cfg, raw_path, false)?;
    std::fs::create_dir_all(&path)?;
    Ok(())
}

pub fn delete_entry(cfg: &AppConfig, raw_path: &str) -> AppResult<()> {
    let path = resolve_safe_path(cfg, raw_path, true)?;
    // Safety guard against deleting root or critical OS dirs
    for critical in ["/", "/etc", "/bin", "/usr", "/var", "/boot", "/root", "/home"] {
        if path == Path::new(critical) {
            return Err(AppError::forbidden("Refusing to delete critical system directory"));
        }
    }
    let meta = std::fs::symlink_metadata(&path)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        std::fs::remove_file(&path)?;
    } else {
        std::fs::remove_dir_all(&path)?;
    }
    Ok(())
}

pub fn rename_entry(cfg: &AppConfig, from_raw: &str, to_raw: &str) -> AppResult<()> {
    let from = resolve_safe_path(cfg, from_raw, true)?;
    let to = resolve_safe_path(cfg, to_raw, false)?;
    std::fs::rename(from, to)?;
    Ok(())
}

pub fn chmod_entry(cfg: &AppConfig, raw_path: &str, mode_str: &str) -> AppResult<()> {
    let path = resolve_safe_path(cfg, raw_path, true)?;
    let mode = validate_octal_mode(mode_str)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Err(AppError::bad_request("chmod is only supported on Linux/Unix servers"))
    }
}

/// Safe ZIP extraction with Zip Slip & Symlink escape prevention
pub fn extract_archive(cfg: &AppConfig, archive_raw: &str, dest_raw: &str) -> AppResult<usize> {
    let archive_path = resolve_safe_path(cfg, archive_raw, true)?;
    let dest_dir = resolve_safe_path(cfg, dest_raw, false)?;
    std::fs::create_dir_all(&dest_dir)?;
    let canon_dest = std::fs::canonicalize(&dest_dir)?;

    let name_lower = archive_path.to_string_lossy().to_ascii_lowercase();
    if name_lower.ends_with(".zip") {
        let file = std::fs::File::open(&archive_path)?;
        let mut zip = zip::ZipArchive::new(file)
            .map_err(|e| AppError::bad_request(format!("Invalid ZIP archive: {e}")))?;
        let mut count = 0usize;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| AppError::bad_request(e.to_string()))?;
            let Some(enclosed) = entry.enclosed_name() else {
                return Err(AppError::bad_request("Unsafe Zip Slip path detected in archive"));
            };
            let out_path = canon_dest.join(enclosed);
            if !out_path.starts_with(&canon_dest) {
                return Err(AppError::bad_request("Archive entry escapes destination directory"));
            }
            if entry.is_dir() {
                std::fs::create_dir_all(&out_path)?;
            } else {
                if let Some(p) = out_path.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut out_file = std::fs::File::create(&out_path)?;
                std::io::copy(&mut entry, &mut out_file)?;
                count += 1;
            }
        }
        Ok(count)
    } else if name_lower.ends_with(".tar.gz") || name_lower.ends_with(".tgz") {
        let file = std::fs::File::open(&archive_path)?;
        let gz = flate2::read::GzDecoder::new(file);
        let mut tar = tar::Archive::new(gz);
        let mut count = 0usize;
        for entry_res in tar.entries()? {
            let mut entry = entry_res?;
            if entry.header().entry_type().is_symlink() || entry.header().entry_type().is_hard_link() {
                return Err(AppError::bad_request("Archive contains unsafe symlinks/hardlinks"));
            }
            let rel = entry.path()?.into_owned();
            if rel.is_absolute()
                || rel
                    .components()
                    .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
            {
                return Err(AppError::bad_request("Unsafe path traversal detected in tar.gz"));
            }
            let out_path = canon_dest.join(&rel);
            if !out_path.starts_with(&canon_dest) {
                return Err(AppError::bad_request("Archive entry escapes destination"));
            }
            if entry.header().entry_type().is_dir() {
                std::fs::create_dir_all(&out_path)?;
            } else {
                if let Some(p) = out_path.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut out_file = std::fs::File::create(&out_path)?;
                std::io::copy(&mut entry, &mut out_file)?;
                count += 1;
            }
        }
        Ok(count)
    } else {
        Err(AppError::bad_request("Supported formats: .zip, .tar.gz, .tgz"))
    }
}

pub fn compress_to_zip(cfg: &AppConfig, sources: &[String], dest_zip_raw: &str) -> AppResult<String> {
    let dest_zip = resolve_safe_path(cfg, dest_zip_raw, false)?;
    if let Some(p) = dest_zip.parent() {
        std::fs::create_dir_all(p)?;
    }
    let file = std::fs::File::create(&dest_zip)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    for src_raw in sources {
        let src = resolve_safe_path(cfg, src_raw, true)?;
        let base_parent = src.parent().unwrap_or(&src);
        if src.is_dir() {
            for item in collect_files_recursive(&src)? {
                let rel = item
                    .strip_prefix(base_parent)
                    .unwrap_or(&item)
                    .to_string_lossy()
                    .replace('\\', "/");
                if item.is_dir() {
                    zip.add_directory(format!("{rel}/"), options)
                        .map_err(|e| AppError::internal(e.to_string()))?;
                } else {
                    zip.start_file(rel, options)
                        .map_err(|e| AppError::internal(e.to_string()))?;
                    let mut f = std::fs::File::open(&item)?;
                    let mut buf = Vec::new();
                    f.read_to_end(&mut buf)?;
                    zip.write_all(&buf)?;
                }
            }
        } else {
            let name = src
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".to_string());
            zip.start_file(name, options)
                .map_err(|e| AppError::internal(e.to_string()))?;
            let mut f = std::fs::File::open(&src)?;
            std::io::copy(&mut f, &mut zip)?;
        }
    }

    zip.finish().map_err(|e| AppError::internal(e.to_string()))?;
    Ok(dest_zip.to_string_lossy().to_string())
}

/// Aggregates existing project folders from `github_apps` (current/releases) and `domains`
/// so File Manager has a 1-click Project Quick-Jump without duplicating any browser UI.
pub fn list_project_quick_jumps(cfg: &AppConfig, store: &Store) -> AppResult<Vec<ProjectQuickJump>> {
    let mut list = Vec::new();
    list.push(ProjectQuickJump {
        id: "root-apps".to_string(),
        name: "Apps Workspace".to_string(),
        category: "System".to_string(),
        path: cfg.apps_dir.to_string_lossy().to_string(),
        sub_paths: vec![
            ProjectSubPath {
                label: "Logs".to_string(),
                path: cfg.log_dir.to_string_lossy().to_string(),
            },
            ProjectSubPath {
                label: "Backups".to_string(),
                path: cfg.backups_dir.to_string_lossy().to_string(),
            },
        ],
    });

    store.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT id, name, base_path FROM github_apps ORDER BY name ASC")?;
        let apps = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?;
        for row in apps {
            let (id, name, base_path) = row?;
            let base = PathBuf::from(&base_path);
            let mut sub_paths = vec![
                ProjectSubPath {
                    label: "current/".to_string(),
                    path: base.join("current").to_string_lossy().to_string(),
                },
                ProjectSubPath {
                    label: "releases/".to_string(),
                    path: base.join("releases").to_string_lossy().to_string(),
                },
            ];
            let mut svc_stmt = conn.prepare("SELECT name, root_dir FROM app_services WHERE app_id = ?1")?;
            let svcs = svc_stmt.query_map([id], |sr| Ok((sr.get::<_, String>(0)?, sr.get::<_, String>(1)?)))?;
            for s in svcs {
                let (sname, root_dir) = s?;
                let svc_path = if root_dir == "." {
                    base.join("current")
                } else {
                    base.join("current").join(root_dir)
                };
                sub_paths.push(ProjectSubPath {
                    label: format!("service: {sname}"),
                    path: svc_path.to_string_lossy().to_string(),
                });
            }
            list.push(ProjectQuickJump {
                id: format!("app-{id}"),
                name,
                category: "GitHub App".to_string(),
                path: base_path,
                sub_paths,
            });
        }

        let mut dom_stmt = conn.prepare("SELECT id, domain, root_path FROM domains WHERE root_path != '' ORDER BY domain ASC")?;
        let doms = dom_stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?;
        for row in doms {
            let (id, domain, root_path) = row?;
            list.push(ProjectQuickJump {
                id: format!("domain-{id}"),
                name: domain,
                category: "Domain Root".to_string(),
                path: root_path,
                sub_paths: vec![],
            });
        }
        Ok(())
    })?;

    Ok(list)
}

mod walkdir_like {
    use std::path::{Path, PathBuf};
    pub fn collect_files_recursive(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        let mut res = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let p = entry.path();
            let meta = std::fs::symlink_metadata(&p)?;
            if meta.file_type().is_symlink() {
                continue; // skip symlinks safely
            }
            res.push(p.clone());
            if meta.is_dir() {
                res.extend(collect_files_recursive(&p)?);
            }
        }
        Ok(res)
    }
}

#[derive(Deserialize)]
pub struct WriteFileReq {
    pub path: String,
    pub content: String,
}
