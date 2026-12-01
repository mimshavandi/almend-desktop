//! The adapter catalogue and store (#589): adapters added from the Hub, pinned, checked and
//! kept as GGUF files, and the one way to get an adapter a model may load ([`attachable`]).
//!
//! - **The catalogue** is the `adapter_catalogue` table ([`crate::migrations`]), on the
//!   connection the app passes in. Each row records:
//!   - the adapter's repo and the commit it's pinned to;
//!   - the base repo it was matched to, and whether that repo was curated or only claimed;
//!   - the sha256 of the base model's file it was checked against;
//!   - the source file's and the stored file's sha256;
//!   - the licence.
//! - **The store** is `<models dir>/adapters/<id>/adapter.gguf`. A path is used only when
//!   neither the directory nor the file is a symlink and it resolves inside the store.
//! - **Adding** ([`add`]) refuses before downloading what can't be attached:
//!   - pickle formats;
//!   - a config that isn't plain LoRA;
//!   - an adapter trained on another model;
//!   - for a GGUF adapter, tensors that don't fit (read from its header).
//!
//!   Then it downloads the weights, verified against the Hub's sha256 at the pinned commit,
//!   converts or matches them against the local model, and runs the model check's structure
//!   checks. Any failure removes what was written.
//! - **Attaching** ([`attachable`]) checks again, every time, before llama.cpp opens the file:
//!   - the base model's file is the one the adapter was checked against;
//!   - the stored file is unchanged (re-hashed), and its structure is sound;
//!   - it still matches the model.
//!
//!   It opens the file once and runs these on that handle. It returns [`Checked`], which
//!   nothing else can make and which holds that open handle: [`Checked::into_parts`] gives
//!   it to the loader, which has llama.cpp read the held file, not the path. On Windows the
//!   file is opened sharing only reads, so it can't be written, renamed over or deleted
//!   while held, and llama.cpp opens it by its path.

use crate::adapter::{self, AdapterError, Result, match_base, peft_config, pin};
use crate::catalog::CatalogEntry;
use crate::check::{self, Severity};
use crate::gguf::Gguf;
use crate::hub::{HubClient, LicenseInfo, RepoFile, SourceManifest};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(crate) const MIGRATION: &str = "
-- Adapters added from the Hub (#589), one per repo and pinned commit.
CREATE TABLE adapter_catalogue (
    id               TEXT    PRIMARY KEY,
    repo             TEXT    NOT NULL,
    revision         TEXT    NOT NULL,
    base_repo        TEXT    NOT NULL,
    base_curated     INTEGER NOT NULL CHECK (base_curated IN (0, 1)),
    base_sha256      TEXT    NOT NULL,
    format           TEXT    NOT NULL CHECK (format IN ('peft', 'gguf')),
    source_file      TEXT    NOT NULL,
    source_sha256    TEXT    NOT NULL,
    file_sha256      TEXT    NOT NULL,
    licence          TEXT    NOT NULL,
    added_at         INTEGER NOT NULL,
    UNIQUE (repo, revision)
) WITHOUT ROWID;
";

/// The largest `adapter_config.json` read: 1 MiB.
pub const MAX_CONFIG: u64 = 1 << 20;

/// File endings of pickle formats, which can run code when loaded. Never downloaded.
const PICKLE: [&str; 6] = [".bin", ".pt", ".pth", ".pkl", ".pickle", ".ckpt"];

// ---------- the local model ----------

/// The repo a local model was made from, and whether we curated it or only its page says so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    pub repo: String,
    /// From the catalogue (ours). Otherwise the model's page claims it, and the app labels it
    /// as "the model's page says it's based on …".
    pub curated: bool,
}

/// The upstream of a local model:
/// - a catalogue entry's curated `upstream` comes first, and a page that names another repo
///   is refused;
/// - otherwise the page's claim, read at the downloaded revision.
///
/// With neither, the model can't take adapters.
pub fn upstream(
    entry: Option<&CatalogEntry>,
    manifest: Option<&SourceManifest>,
) -> Result<Upstream> {
    let claimed = manifest.and_then(|m| m.claimed_upstream.as_deref());
    match (entry.and_then(|e| e.upstream.as_deref()), claimed) {
        (Some(ours), Some(page)) if !ours.eq_ignore_ascii_case(page) => Err(AdapterError::Refused(
            format!("this model's page says it's based on {page}, but it's {ours}"),
        )),
        (Some(ours), _) => Ok(Upstream {
            repo: ours.to_string(),
            curated: true,
        }),
        (None, Some(page)) => Ok(Upstream {
            repo: page.to_string(),
            curated: false,
        }),
        (None, None) => Err(AdapterError::Refused(
            "Almend doesn't know which model this one was made from, so it can't take adapters"
                .into(),
        )),
    }
}

/// The local model an adapter is for: its GGUF header, its upstream, and its file's sha256.
/// The caller hashes the model file again for every attach ([`check::sha256_file`]), never
/// from a cache, so a model swapped since its last check is caught.
pub struct Target<'a> {
    pub gguf: &'a Gguf,
    pub upstream: &'a Upstream,
    pub sha256: &'a str,
}

// ---------- the store ----------

/// Where adapters are kept: `<models dir>/adapters`, resolved.
pub struct Store {
    root: PathBuf,
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Store {
    /// Opens the store under `models_dir`, creating it. The store directory itself may not
    /// be a symlink.
    pub fn open(models_dir: &Path) -> Result<Store> {
        let root = models_dir.join("adapters");
        std::fs::create_dir_all(&root)?;
        if std::fs::symlink_metadata(&root)?.file_type().is_symlink() {
            return Err(AdapterError::Refused(format!(
                "{} is a symlink, so it can't hold adapters",
                root.display()
            )));
        }
        Ok(Store {
            root: root.canonicalize()?,
        })
    }

    fn dir(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(AdapterError::Refused(format!("{id:?} isn't an adapter id")));
        }
        Ok(self.root.join(id))
    }

    /// The stored file of adapter `id`, once it's known to be a regular file inside the
    /// store, reached through no symlink.
    pub fn checked_path(&self, id: &str) -> Result<PathBuf> {
        let dir = self.dir(id)?;
        let file = dir.join("adapter.gguf");
        let moved = || AdapterError::Refused("the adapter's file was moved or replaced".into());
        let d = std::fs::symlink_metadata(&dir).map_err(|_| moved())?;
        let f = std::fs::symlink_metadata(&file).map_err(|_| moved())?;
        if !d.file_type().is_dir() || !f.file_type().is_file() {
            return Err(moved());
        }
        if file.canonicalize()? != file {
            return Err(moved());
        }
        Ok(file)
    }
}

// ---------- adding ----------

/// What to download from an adapter repo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A PEFT adapter: `adapter_config.json` and `adapter_model.safetensors`.
    Peft { config: RepoFile, weights: RepoFile },
    /// A GGUF LoRA adapter, the repo's only `.gguf`.
    Gguf(RepoFile),
}

/// Picks the adapter files of a repo listing. A repo with only pickle formats, several GGUF
/// files, or weights without a sha256 is refused.
pub fn pick(files: &[RepoFile]) -> Result<Source> {
    let at_top = |name: &str| files.iter().find(|f| f.path == name);
    let ggufs: Vec<&RepoFile> = files
        .iter()
        .filter(|f| f.path.to_ascii_lowercase().ends_with(".gguf"))
        .collect();
    let source = match (
        at_top("adapter_config.json"),
        at_top("adapter_model.safetensors"),
    ) {
        (Some(c), Some(w)) => Source::Peft {
            config: c.clone(),
            weights: w.clone(),
        },
        _ if ggufs.len() == 1 => Source::Gguf(ggufs[0].clone()),
        _ if ggufs.len() > 1 => {
            return Err(AdapterError::Refused(
                "the repo has several GGUF files, so it's not clear which is the adapter".into(),
            ));
        }
        _ if files.iter().any(|f| {
            let p = f.path.to_ascii_lowercase();
            PICKLE.iter().any(|e| p.ends_with(e))
        }) =>
        {
            return Err(AdapterError::Refused(
                "the adapter is only in pickle formats (.bin, .pt), which can run code, so it can't be attached"
                    .into(),
            ));
        }
        _ => {
            return Err(AdapterError::Refused(
                "the repo has no adapter in safetensors or GGUF".into(),
            ));
        }
    };
    let weights = match &source {
        Source::Peft { weights, .. } => weights,
        Source::Gguf(f) => f,
    };
    if weights.sha256.is_none() {
        return Err(AdapterError::Refused(format!(
            "{} has no checksum on the Hub, so it can't be verified",
            weights.path
        )));
    }
    Ok(source)
}

/// One adapter in the catalogue.
#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub id: String,
    pub repo: String,
    pub revision: String,
    pub base_repo: String,
    pub base_curated: bool,
    pub base_sha256: String,
    pub format: String,
    pub source_file: String,
    pub source_sha256: String,
    pub file_sha256: String,
    pub licence: LicenseInfo,
    pub added_at: i64,
}

fn adapter_id(repo: &str, revision: &str) -> String {
    let h = Sha256::digest(format!("{repo}@{revision}").as_bytes());
    h.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Adds the adapter at `repo` (pinned to `revision`, default `main`) for `target`, the local
/// model it's for. Nothing is kept unless every check passes.
pub async fn add(
    conn: &Connection,
    hub: &HubClient,
    store: &Store,
    repo: &str,
    revision: Option<&str>,
    target: &Target<'_>,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Adapter> {
    let info = hub.repo(repo, revision).await?;
    let source = pick(&hub.files(&info.id, &info.sha).await?)?;
    let base = &target.upstream.repo;
    // Before downloading: what the adapter says it's for, and (for GGUF) its tensors.
    let cfg = match &source {
        Source::Peft { config, .. } => {
            let bytes = hub.small_file(&info, config, MAX_CONFIG).await?;
            let text = String::from_utf8(bytes)
                .map_err(|_| AdapterError::Refused("adapter_config.json isn't text".into()))?;
            let cfg = peft_config(&text)?;
            pin(Some(&cfg.base), base)?;
            Some(cfg)
        }
        Source::Gguf(f) => {
            let header = hub.gguf_header(&info.id, &info.sha, f).await?;
            match_base(&header, target.gguf, base)?;
            None
        }
    };
    let id = adapter_id(&info.id, &info.sha);
    if get(conn, &id)?.is_some() {
        return Err(AdapterError::Refused(format!(
            "{}@{} is already added",
            info.id,
            &info.sha[..12]
        )));
    }
    let dir = store.dir(&id)?;
    // A directory without a catalogue row is what an earlier, interrupted add left (a
    // `.partial` or a download included).
    if std::fs::symlink_metadata(&dir).is_ok() {
        remove(conn, store, &id)?;
    }
    // Staged inside the adapter's own directory, so it can't be reached through a link.
    let staging = dir.join(".download");
    let weights = match &source {
        Source::Peft { weights, .. } => weights,
        Source::Gguf(f) => f,
    };
    let result = async {
        std::fs::create_dir_all(&dir)?;
        let out = dir.join("adapter.gguf");
        let downloaded = hub
            .download_file(&info, weights, &staging.join("weights"), progress)
            .await?;
        match &cfg {
            Some(cfg) => adapter::convert_peft(cfg, &downloaded, target.gguf, base, &out)?,
            None => {
                match_base(
                    &Gguf::open(&downloaded).map_err(gguf_err)?,
                    target.gguf,
                    base,
                )?;
                std::fs::rename(&downloaded, &out)?;
            }
        }
        refuse_blocked(&out)?;
        let row = Adapter {
            id: id.clone(),
            repo: info.id.clone(),
            revision: info.sha.clone(),
            base_repo: base.clone(),
            base_curated: target.upstream.curated,
            base_sha256: target.sha256.to_string(),
            format: if cfg.is_some() { "peft" } else { "gguf" }.into(),
            source_file: weights.path.clone(),
            source_sha256: weights.sha256.clone().unwrap_or_default(),
            file_sha256: check::sha256_file(&out, |_| {})?,
            licence: info.license.clone(),
            added_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
        };
        insert(conn, &row)?;
        Ok(row)
    }
    .await;
    let _ = std::fs::remove_dir_all(&staging);
    if result.is_err() {
        // Only what this call made: a directory that's in the catalogue isn't touched.
        if get(conn, &id).ok().flatten().is_none() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    result
}

fn gguf_err(e: crate::gguf::GgufError) -> AdapterError {
    AdapterError::Refused(format!("the adapter file isn't a sound GGUF: {e}"))
}

/// Refuses a file the model check's structure checks block, with their reasons.
fn refuse_blocked(path: &Path) -> Result<()> {
    refuse_findings(check::structure(path)?)
}

fn refuse_findings(findings: Vec<check::Finding>) -> Result<()> {
    let blocked: Vec<String> = findings
        .into_iter()
        .filter(|f| f.severity == Severity::Blocked)
        .map(|f| f.reason)
        .collect();
    if blocked.is_empty() {
        Ok(())
    } else {
        Err(AdapterError::Refused(format!(
            "the adapter file didn't pass the model check: {}",
            blocked.join("; ")
        )))
    }
}

fn insert(conn: &Connection, a: &Adapter) -> Result<()> {
    let licence = serde_json::to_string(&a.licence)
        .map_err(|e| AdapterError::Refused(format!("licence: {e}")))?;
    conn.execute(
        "INSERT INTO adapter_catalogue (id, repo, revision, base_repo, base_curated,
             base_sha256, format, source_file, source_sha256, file_sha256, licence, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            a.id,
            a.repo,
            a.revision,
            a.base_repo,
            a.base_curated,
            a.base_sha256,
            a.format,
            a.source_file,
            a.source_sha256,
            a.file_sha256,
            licence,
            a.added_at
        ],
    )?;
    Ok(())
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Adapter> {
    let licence: String = r.get(10)?;
    Ok(Adapter {
        id: r.get(0)?,
        repo: r.get(1)?,
        revision: r.get(2)?,
        base_repo: r.get(3)?,
        base_curated: r.get(4)?,
        base_sha256: r.get(5)?,
        format: r.get(6)?,
        source_file: r.get(7)?,
        source_sha256: r.get(8)?,
        file_sha256: r.get(9)?,
        licence: serde_json::from_str(&licence).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e))
        })?,
        added_at: r.get(11)?,
    })
}

const COLUMNS: &str = "id, repo, revision, base_repo, base_curated, base_sha256, format,
    source_file, source_sha256, file_sha256, licence, added_at";

/// One adapter, or `None`.
pub fn get(conn: &Connection, id: &str) -> Result<Option<Adapter>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM adapter_catalogue WHERE id = ?1"),
            [id],
            row,
        )
        .optional()?)
}

/// Every adapter, newest first.
pub fn list(conn: &Connection) -> Result<Vec<Adapter>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM adapter_catalogue ORDER BY added_at DESC, id"
    ))?;
    let rows = stmt.query_map([], row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Removes adapter `id`: its files, then its row.
pub fn remove(conn: &Connection, store: &Store, id: &str) -> Result<()> {
    let dir = store.dir(id)?;
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(&dir)?,
        Ok(_) => std::fs::remove_dir_all(&dir)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    conn.execute("DELETE FROM adapter_catalogue WHERE id = ?1", [id])?;
    Ok(())
}

// ---------- attaching ----------

/// What identifies the stored file that was checked: its size and modification time and, on
/// Unix, its device, inode and change time (which a program can't set back, so a write in
/// place is seen too). On Windows the volume, the 128-bit file id and the change time come
/// from the open handle ([`crate::winfile`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    size: u64,
    modified_ns: u128,
    dev: u64,
    ino: u128,
    changed_ns: i128,
}

impl Identity {
    fn of(m: &std::fs::Metadata) -> std::io::Result<Identity> {
        let modified_ns = m
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        #[cfg(unix)]
        let (dev, ino, changed_ns) = {
            use std::os::unix::fs::MetadataExt;
            (
                m.dev(),
                u128::from(m.ino()),
                i128::from(m.ctime()) * 1_000_000_000 + i128::from(m.ctime_nsec()),
            )
        };
        #[cfg(not(unix))]
        let (dev, ino, changed_ns) = (0, 0, 0);
        Ok(Identity {
            size: m.len(),
            modified_ns,
            dev,
            ino,
            changed_ns,
        })
    }
}

impl Identity {
    /// The identity of an open file. On Windows it includes what only the handle knows.
    fn of_file(file: &std::fs::File) -> std::io::Result<Identity> {
        let id = Identity::of(&file.metadata()?)?;
        #[cfg(windows)]
        {
            let w = crate::winfile::windows_file_identity(file)?;
            Ok(Identity {
                dev: w.volume,
                ino: w.file_id,
                changed_ns: i128::from(w.changed),
                ..id
            })
        }
        #[cfg(not(windows))]
        Ok(id)
    }

    /// Whether this handle's identity matches what the path's own metadata shows (on
    /// Windows the path's metadata has no file id, so only size and time are compared).
    fn matches_path(&self, path_view: &Identity) -> bool {
        #[cfg(windows)]
        {
            self.size == path_view.size && self.modified_ns == path_view.modified_ns
        }
        #[cfg(not(windows))]
        {
            self == path_view
        }
    }
}

fn replaced() -> AdapterError {
    AdapterError::Refused("the adapter's file was moved or replaced".into())
}

/// Opens the stored file at `path` once, not through a symlink, and only if it's a regular
/// file. On Unix the path's own metadata (not followed) is read first and must name the
/// same device and inode as the opened handle, so a symlink put there in between is seen.
/// On Windows the file is opened with `FILE_FLAG_OPEN_REPARSE_POINT`, so a link is opened
/// as itself and isn't a regular file, and with share mode `FILE_SHARE_READ` only, so while
/// the handle is open nobody can write, rename or delete it.
fn open_stored(path: &Path) -> Result<(std::fs::File, Identity)> {
    let before = std::fs::symlink_metadata(path).map_err(|_| replaced())?;
    if !before.file_type().is_file() {
        return Err(replaced());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path).map_err(|_| replaced())?;
    let m = file.metadata()?;
    let id = Identity::of_file(&file)?;
    if !m.file_type().is_file() || !id.matches_path(&Identity::of(&before)?) {
        return Err(replaced());
    }
    Ok((file, id))
}

/// The sha256 of an open file, read from its start.
fn sha256_of(file: &mut std::fs::File) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(0))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Refuses the open file unless its bytes hash to `sha256`.
fn hashes_to(file: &mut std::fs::File, sha256: &str) -> Result<()> {
    if sha256_of(file)? != sha256 {
        return Err(AdapterError::Refused(
            "the adapter's file changed since it was checked; add it again".into(),
        ));
    }
    Ok(())
}

/// Refuses the open file if it was written to since it was opened: its identity, read again
/// from the handle, isn't `id`.
fn not_written(file: &std::fs::File, id: &Identity) -> Result<()> {
    if Identity::of_file(file)? != *id {
        return Err(replaced());
    }
    Ok(())
}

/// An adapter that passed every check for one model, just now. Only [`attachable`] makes
/// one; the app builds the model's `LoadOptions.adapters` from these and nothing else.
/// It names the model it was checked for (its file's sha256): the loader must load it only
/// with that model.
///
/// It holds the file that was checked, open: the loader takes it with
/// [`Checked::into_parts`] and has llama.cpp read that handle, not the path.
#[derive(Debug)]
pub struct Checked {
    id: String,
    file: std::fs::File,
    path: PathBuf,
    base_sha256: String,
    file_sha256: String,
    identity: Identity,
}

impl Checked {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The sha256 of the model file this adapter was checked for.
    pub fn base_sha256(&self) -> &str {
        &self.base_sha256
    }

    /// The held file, once more found unchanged: not written since it was checked (the
    /// handle's device, inode, size, modification and change time) and the same bytes
    /// (re-hashed against the catalogue). Returns `(id, file, file sha256, path)`, the
    /// parts of the loader's `AdapterFile`. On Unix, another file renamed over the path
    /// unlinks the held one, which moves its change time, so that's refused too; on Windows
    /// nothing can rename over it while it's held.
    pub fn into_parts(self) -> Result<(String, std::fs::File, String, PathBuf)> {
        let Checked {
            id,
            mut file,
            path,
            file_sha256,
            identity,
            ..
        } = self;
        not_written(&file, &identity)?;
        hashes_to(&mut file, &file_sha256)?;
        not_written(&file, &identity)?;
        Ok((id, file, file_sha256, path))
    }
}

/// Checks adapter `id` for `target`, before llama.cpp opens it:
/// 1. the model is the one it was checked against (its file's sha256) and of the same
///    upstream;
/// 2. the stored file is inside the store, unchanged, and passes the structure checks;
/// 3. it still matches the model, tensor by tensor.
///
/// The file is opened once, and 2 and 3 read that one handle.
pub fn attachable(
    conn: &Connection,
    store: &Store,
    id: &str,
    target: &Target<'_>,
) -> Result<Checked> {
    let Some(a) = get(conn, id)? else {
        return Err(AdapterError::Refused(format!("there's no adapter {id}")));
    };
    if a.base_sha256 != target.sha256 {
        return Err(AdapterError::Refused(
            "the model changed since this adapter was added for it; add the adapter again".into(),
        ));
    }
    pin(Some(&a.base_repo), &target.upstream.repo)?;
    let path = store.checked_path(id)?;
    let (mut file, identity) = open_stored(&path)?;
    hashes_to(&mut file, &a.file_sha256)?;
    let mut reader = std::io::BufReader::with_capacity(1 << 16, &mut file);
    refuse_findings(check::structure_of(&mut reader, identity.size)?)?;
    let gguf = Gguf::read(&mut reader, identity.size).map_err(gguf_err)?;
    drop(reader);
    not_written(&file, &identity)?;
    match_base(&gguf, target.gguf, &target.upstream.repo)?;
    Ok(Checked {
        id: id.to_string(),
        file,
        path,
        base_sha256: a.base_sha256,
        file_sha256: a.file_sha256,
        identity,
    })
}

#[cfg(test)]
mod tests;
