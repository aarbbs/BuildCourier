use crate::model::*;
use anyhow::{Context, Result, ensure};
use globset::GlobSet;
use ignore::WalkBuilder;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

fn matches_dir(g: &GlobSet, rel: &str) -> bool {
    g.is_match(rel) || g.is_match(format!("{rel}/"))
}
/// A literal prefix lets us skip unrelated compiler trees when collecting artifacts.
fn prefixes(patterns: &[String]) -> Vec<String> {
    patterns
        .iter()
        .map(|p| {
            p.split(['*', '?', '[', '{'])
                .next()
                .unwrap_or_default()
                .to_lowercase()
        })
        .collect()
}
pub fn collect(root: &Path, patterns: &[String], source: Option<&Project>) -> Result<Vec<Entry>> {
    if source.is_none() && patterns.is_empty() {
        return Ok(Vec::new());
    }
    let include = globs(patterns)?;
    let exclude = globs(source.map_or(&[], |p| p.exclude.as_slice()))?;
    let base = root.to_owned();
    let src = source.is_some();
    let prefix = prefixes(patterns);
    let mut walker = WalkBuilder::new(root);
    walker
        .standard_filters(false)
        .git_ignore(src)
        .require_git(false)
        .follow_links(false)
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            let Ok(relative) = entry.path().strip_prefix(&base) else {
                return false;
            };
            let name = relative.to_string_lossy().replace('\\', "/");
            if protected(&name) || exclude.is_match(&name) {
                return false;
            }
            if entry.file_type().is_some_and(|t| t.is_dir()) {
                if src
                    && (matches_dir(&exclude, &name)
                        || matches!(
                            entry
                                .file_name()
                                .to_string_lossy()
                                .to_ascii_lowercase()
                                .as_str(),
                            "target"
                                | "node_modules"
                                | "dist"
                                | ".vs"
                                | ".idea"
                                | ".venv"
                                | ".cache"
                                | "__pycache__"
                        ))
                {
                    return false;
                }
                let dir = format!("{}/", name.to_lowercase());
                if !prefix.is_empty()
                    && !prefix
                        .iter()
                        .any(|p| p.starts_with(&dir) || dir.starts_with(p))
                {
                    return false;
                }
            }
            true
        });
    let mut files = Vec::new();
    let mut found = vec![false; patterns.len()];
    for entry in walker.build() {
        let e = entry?;
        if let Some(err) = e.error() {
            anyhow::bail!("Ignore rules: {err}")
        }
        not_link(e.path())?;
        if !e.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = e
            .path()
            .strip_prefix(root)?
            .to_str()
            .context("Non-UTF8 path")?
            .replace('\\', "/");
        let matches = include.matches(&path);
        if !patterns.is_empty() && matches.is_empty() {
            continue;
        }
        for idx in matches {
            found[idx] = true;
        }
        let size = e.metadata()?.len();
        ensure!(
            size <= MAX_BYTES && files.len() < MAX_FILES,
            "Manifest size limit reached"
        );
        files.push(Entry {
            path,
            size,
            sha256: hash(e.path())?,
        });
    }
    if src {
        ensure!(!files.is_empty(), "No source files matched")
    } else {
        for (pattern, ok) in patterns.iter().zip(found) {
            ensure!(ok, "No artifact matched {pattern}")
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    validate_manifest(&files)?;
    Ok(files)
}
pub fn needed(root: &Path, files: &[Entry]) -> Result<Vec<usize>> {
    let mut need = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let p = safe_join(root, &f.path)?;
        if !p.try_exists()? || p.metadata()?.len() != f.size || hash(&p)? != f.sha256 {
            need.push(i);
        }
    }
    Ok(need)
}
pub fn check_indices(indices: &[usize], len: usize) -> Result<()> {
    ensure!(
        indices.last().is_none_or(|i| *i < len) && indices.windows(2).all(|w| w[0] < w[1]),
        "Invalid file request"
    );
    Ok(())
}
pub fn transmit(root: &Path, files: &[Entry], indices: &[usize], w: &mut impl Write) -> Result<()> {
    check_indices(indices, files.len())?;
    for &i in indices {
        let e = &files[i];
        let path = safe_join(root, &e.path)?;
        let mut f = File::open(&path)?;
        let mut buf = [0; 65536];
        let mut left = e.size;
        while left > 0 {
            let n = f.read(&mut buf[..left.min(65536) as usize])?;
            ensure!(n != 0, "File shrank during transfer: {}", e.path);
            w.write_all(&buf[..n])?;
            left -= n as u64;
        }
        ensure!(
            f.metadata()?.len() == e.size,
            "File changed during transfer: {}",
            e.path
        );
    }
    w.flush()?;
    Ok(())
}
pub fn receive(root: &Path, e: &Entry, r: &mut impl Read) -> Result<()> {
    let path = safe_join(root, &e.path)?;
    let dir = path.parent().context("Missing parent")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let mut sha = Sha256::new();
    let mut left = e.size;
    let mut buf = [0; 65536];
    while left > 0 {
        let n = r.read(&mut buf[..left.min(65536) as usize])?;
        ensure!(n > 0, "Interrupted transfer: {}", e.path);
        sha.update(&buf[..n]);
        tmp.write_all(&buf[..n])?;
        left -= n as u64;
    }
    ensure!(hex_digest(sha) == e.sha256, "SHA-256 mismatch: {}", e.path);
    tmp.persist(&path)
        .with_context(|| format!("Replace {}", path.display()))?;
    Ok(())
}
/// Only remove previously managed sources. Build outputs and tool caches are independent.
pub fn prepare(root: &Path, old: &[Entry], new: &[Entry]) -> Result<usize> {
    validate_manifest(old)?;
    let current: HashSet<_> = new.iter().map(|e| e.path.to_lowercase()).collect();
    let mut removed = 0;
    for e in old {
        if current.contains(&e.path.to_lowercase()) {
            continue;
        }
        let p = safe_join(root, &e.path)?;
        if p.try_exists()? {
            ensure!(
                hash(&p)? == e.sha256,
                "Refusing to delete modified input {}",
                e.path
            );
            fs::remove_file(&p)?;
            removed += 1;
            let mut parent = p.parent();
            while let Some(dir) = parent {
                if dir == root || fs::remove_dir(dir).is_err() {
                    break;
                }
                parent = dir.parent();
            }
        }
    }
    Ok(removed)
}

pub struct ArtifactPlan {
    pub request: Vec<usize>,
    pub copies: Vec<(usize, usize)>,
}
/// For equal digests request at most one blob. A matching local output is also a valid donor.
pub fn artifact_plan(root: &Path, entries: &[Entry]) -> Result<ArtifactPlan> {
    let missing = needed(root, entries)?;
    let mut have = std::collections::HashMap::new();
    let mut request = Vec::new();
    let mut copies = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if missing.binary_search(&i).is_err() {
            have.insert((&e.sha256, e.size), i);
        }
    }
    for i in missing {
        let e = &entries[i];
        if let Some(&donor) = have.get(&(&e.sha256, e.size)) {
            copies.push((donor, i));
        } else {
            have.insert((&e.sha256, e.size), i);
            request.push(i);
        }
    }
    Ok(ArtifactPlan { request, copies })
}

/// Reconcile files persisted just before a previous connection dropped. Only
/// completed, digest-matching replacements are admitted to the managed set.
pub fn recover(root: &Path, old: Vec<Entry>, pending: &Path) -> Result<Vec<Entry>> {
    if !pending.try_exists()? {
        return Ok(old);
    }
    let candidates: Vec<Entry> = read_json(pending)?;
    validate_manifest(&candidates)?;
    let mut tracked: std::collections::BTreeMap<_, _> = old
        .into_iter()
        .map(|e| (e.path.to_lowercase(), e))
        .collect();
    for e in candidates {
        let p = safe_join(root, &e.path)?;
        if p.is_file() && hash(&p)? == e.sha256 {
            tracked.insert(e.path.to_lowercase(), e);
        }
    }
    Ok(tracked.into_values().collect())
}
