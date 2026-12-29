use anyhow::{Context, Result, bail, ensure};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const PROTOCOL: u32 = 1;
pub const MAX_HEADER: usize = 32 * 1024 * 1024;
pub const MAX_FILES: usize = 100_000;
pub const MAX_BYTES: u64 = 16 * 1024 * 1024 * 1024;
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    pub tasks: BTreeMap<String, Task>,
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub command: Vec<String>,
    #[serde(default)]
    pub artifacts: Vec<String>,
    #[serde(default = "default_timeout")]
    pub timeout: u64,
}
fn default_timeout() -> u64 {
    3600
}
pub fn validate_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 64
            && id.as_bytes()[0].is_ascii_alphanumeric()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "Invalid name {id:?}. Use letters, digits, '-' or '_'."
    );
    valid_path(id)
}

pub fn valid_path(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.len() <= 4096,
        "Invalid path length"
    );
    for part in name.split('/') {
        let first = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            first.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || (first.starts_with("COM") || first.starts_with("LPT"))
            && matches!(
                &first[3..],
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            );
        ensure!(
            !reserved
                && !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "\\:*?\"<>|".contains(c)),
            "Unsafe relative path: {name:?}"
        );
    }
    Ok(())
}
pub fn protected(name: &str) -> bool {
    name.split('/').any(|part| {
        let p = part.to_ascii_lowercase();
        matches!(
            p.as_str(),
            ".git"
                | ".hg"
                | ".svn"
                | ".local"
                | ".ssh"
                | ".aws"
                | ".azure"
                | ".gnupg"
                | ".kube"
                | ".netrc"
                | ".pypirc"
                | "credentials.toml"
                | "id_dsa"
                | ".buildcourier"
                | ".env"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
                | "credentials.json"
                | ".npmrc"
        ) || p.starts_with(".env.")
            || [".p12", ".pfx", ".pem", ".key"]
                .iter()
                .any(|e| p.ends_with(e))
    })
}
pub fn not_link(path: &Path) -> Result<()> {
    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            md.file_attributes() & 0x400 == 0,
            "Reparse point refused: {}",
            path.display()
        );
    }
    ensure!(!md.is_symlink(), "Symlink refused: {}", path.display());
    Ok(())
}
pub fn safe_join(root: &Path, name: &str) -> Result<PathBuf> {
    valid_path(name)?;
    not_link(root)?;
    let mut out = root.to_path_buf();
    for part in name.split('/') {
        out.push(part);
        not_link(&out)?;
    }
    Ok(out)
}
pub fn globs(patterns: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for p in patterns {
        ensure!(
            !p.is_empty()
                && !p.contains('\\')
                && !p.contains(':')
                && !p.starts_with('/')
                && !p.split('/').any(|s| s == ".."),
            "Use relative '/' glob patterns: {p}"
        );
        set.add(GlobBuilder::new(p).literal_separator(true).build()?);
    }
    Ok(set.build()?)
}
impl Project {
    pub fn validate(&self) -> Result<()> {
        validate_id(&self.name)?;
        ensure!(
            !self.include.is_empty(),
            "Set an explicit source include list before syncing"
        );
        ensure!(!self.tasks.is_empty(), "No tasks defined");
        globs(&self.include)?;
        globs(&self.exclude)?;
        for (key, task) in &self.tasks {
            validate_id(key)?;
            ensure!(
                task.command.first().is_some_and(|x| !x.trim().is_empty())
                    && (1..=86400).contains(&task.timeout),
                "Invalid command or timeout for {key}"
            );
            globs(&task.artifacts)?;
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}
pub fn validate_manifest(files: &[Entry]) -> Result<()> {
    ensure!(
        files.len() <= MAX_FILES,
        "Manifest exceeds {MAX_FILES} files"
    );
    let mut total = 0u64;
    let mut seen = std::collections::HashSet::new();
    for f in files {
        valid_path(&f.path)?;
        ensure!(!protected(&f.path), "Protected file: {}", f.path);
        ensure!(
            seen.insert(f.path.to_lowercase()),
            "Duplicate path: {}",
            f.path
        );
        ensure!(
            f.sha256.len() == 64 && f.sha256.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid digest"
        );
        total = total.checked_add(f.size).context("Size overflow")?;
        ensure!(total <= MAX_BYTES, "Manifest exceeds 16 GiB");
    }
    Ok(())
}
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub protocol: u32,
    pub id: String,
    pub project: String,
    pub task: String,
    pub spec: Task,
    pub files: Vec<Entry>,
    pub fetch: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Run {
    pub id: String,
    pub project: String,
    pub task: String,
    pub host: String,
    pub start: u64,
    pub updated: u64,
    pub elapsed: u64,
    pub state: String,
    pub phase: usize,
    pub stages: [u64; 5],
    pub files: usize,
    pub bytes: u64,
    pub changed: usize,
    pub uploaded: u64,
    pub removed: usize,
    pub downloaded: u64,
    pub artifacts: Vec<Entry>,
    pub log: Vec<String>,
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Message {
    Verified,
    Need(Vec<usize>),
    Status(Box<Run>),
    Line(String),
    Fetch(Vec<Entry>),
    Want(Vec<usize>),
    Done(Box<Run>),
    Error(String),
}
pub fn send(w: &mut impl Write, msg: &impl Serialize) -> Result<()> {
    let data = serde_json::to_vec(msg)?;
    ensure!(data.len() <= MAX_HEADER, "Protocol header exceeds 32 MiB");
    w.write_all(&(data.len() as u32).to_le_bytes())?;
    w.write_all(&data)?;
    w.flush()?;
    Ok(())
}
pub fn recv<T: DeserializeOwned>(r: &mut impl Read) -> Result<T> {
    let mut len = [0; 4];
    r.read_exact(&mut len)
        .context("Connection closed while waiting for the peer")?;
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_HEADER {
        bail!("Invalid frame size {n}. Check SSH shell startup output and versions.")
    }
    let mut data = vec![0; n];
    r.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn id() -> Result<String> {
    let b = getrandom::u64().map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(format!("{}-{b:016x}", now()))
}
pub fn hash(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("Open {}", path.display()))?;
    let mut sha = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    Ok(hex_digest(sha))
}
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let dir = path.parent().context("Missing parent")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, value)?;
    tmp.persist(path)?;
    Ok(())
}
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_reader(File::open(path).with_context(|| format!("Open {}", path.display()))?)
        .with_context(|| format!("Read {}", path.display()))
}

pub fn hex_digest(sha: Sha256) -> String {
    use std::fmt::Write;
    sha.finalize()
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            write!(&mut s, "{b:02x}").unwrap();
            s
        })
}
