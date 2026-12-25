//! The on-disk sidecars: content-addressed transcripts and products.
//!
//! Each store keeps its root as `Option<PathBuf>`, so a report-only caller
//! says "no store" (reads miss, writes refuse) instead of resolving
//! `.nile/...` in the working directory.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use nle_core::analysis::{
    AnalysisError, AnalysisProduct, AnalysisSource, Freshness, ProductError, ProductSummary,
    Transcript, TranscriptSummary, is_product_hash, is_transcript_hash,
};

use crate::state::state_dir;

/// The file's byte length when it exceeds `max_bytes`; missing/unreadable
/// files fall through to the real read so its error keeps its normal shape.
fn file_too_large(path: &Path, max_bytes: u64) -> Option<u64> {
    let bytes = std::fs::metadata(path).ok()?.len();
    (bytes > max_bytes).then_some(bytes)
}

/// Where transcripts live for one project.
///
/// `root: None` is the report-only store: reads answer "not found" and writes
/// are refused, so `evaluate` (which has no filesystem context) keeps its old
/// signature without inventing a path.
#[derive(Debug, Clone, Default)]
pub struct TranscriptStore {
    root: Option<PathBuf>,
}

impl TranscriptStore {
    /// A store that holds nothing (the report-only checks).
    pub fn empty() -> Self {
        Self { root: None }
    }

    /// The store beside `project_path`: `.nile/<project-id>/analysis/transcripts`.
    pub fn at(project_path: &Path) -> Self {
        Self {
            root: Some(state_dir(project_path).join("analysis").join("transcripts")),
        }
    }

    /// The directory this store reads and writes, if it has one.
    pub fn dir(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Store `transcript` under its own hash and return that hash.
    ///
    /// Idempotent: importing the same words twice returns the same address.
    /// The write is atomic (a temp file in the same directory, then a rename),
    /// so an interrupted import cannot leave a half-written transcript that a
    /// later check would read as corrupt.
    pub fn import(&self, transcript: &Transcript) -> Result<String, AnalysisError> {
        let root = self.root.as_deref().ok_or(AnalysisError::NoStore)?;
        transcript.validate(None)?;
        let bytes = transcript.canonical_bytes();
        let hash = transcript.hash();
        std::fs::create_dir_all(root)?;
        let path = root.join(&hash);
        // The address is the identity: accept any encoding that parses to the
        // same transcript (the writer here is canonical, a hand-edited file
        // may be pretty-printed). `load` also re-checks version/hash.
        match self.load(&hash) {
            Ok(existing) if existing.canonical_bytes() == bytes => return Ok(hash),
            Ok(_) => {
                return Err(AnalysisError::Corrupt(
                    hash,
                    "a different transcript already has this address".to_string(),
                ));
            }
            Err(AnalysisError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        tmp.write_all(&bytes)?;
        tmp.write_all(b"\n")?;
        tmp.persist(&path).map_err(|error| error.error)?;
        Ok(hash)
    }

    /// Every transcript in the store, newest address order not implied: the
    /// list is sorted by hash so a client sees a stable order.
    ///
    /// A best-effort read: a missing directory is an empty store, and an entry
    /// whose name is not a `t1-` address or whose file no longer validates is
    /// skipped rather than failing the listing. Listing is a view, not a
    /// repair: it never rewrites a file or bumps the project revision.
    pub fn list(&self) -> Result<Vec<TranscriptSummary>, AnalysisError> {
        self.list_with_limit(u64::MAX)
    }

    /// [`Self::list`] skipping files over `max_bytes` before loading them.
    pub fn list_with_limit(&self, max_bytes: u64) -> Result<Vec<TranscriptSummary>, AnalysisError> {
        let Some(root) = self.root.as_deref() else {
            return Ok(Vec::new());
        };
        let entries = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut summaries = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(hash) = name.to_str() else { continue };
            if !is_transcript_hash(hash) {
                continue;
            }
            if let Ok(transcript) = self.load_with_limit(hash, max_bytes) {
                summaries.push(TranscriptSummary::of(hash, &transcript));
            }
        }
        summaries.sort_by(|a, b| a.hash.cmp(&b.hash));
        Ok(summaries)
    }

    /// Read one transcript by address. The read-side spelling of [`Self::load`],
    /// kept for symmetry with [`Self::list`].
    pub fn get(&self, hash: &str) -> Result<Transcript, AnalysisError> {
        self.load(hash)
    }

    /// [`Self::get`] refusing a file larger than `max_bytes` from metadata
    /// before reading it.
    pub fn get_with_limit(&self, hash: &str, max_bytes: u64) -> Result<Transcript, AnalysisError> {
        self.load_with_limit(hash, max_bytes)
    }

    /// Read the transcript at `hash`, verifying the address still describes
    /// the content it names.
    ///
    /// The hash is checked **before** it is joined to a path: only
    /// `t1-` + 16 lowercase hex digits is accepted, so `../nile.json` is an
    /// invalid address, not a file read.
    pub fn load(&self, hash: &str) -> Result<Transcript, AnalysisError> {
        self.load_with_limit(hash, u64::MAX)
    }

    /// [`Self::load`] with a metadata size gate before the file read.
    pub fn load_with_limit(&self, hash: &str, max_bytes: u64) -> Result<Transcript, AnalysisError> {
        if !is_transcript_hash(hash) {
            return Err(AnalysisError::Invalid(format!(
                "not a transcript hash: {hash:?}"
            )));
        }
        let Some(root) = self.root.as_deref() else {
            return Err(AnalysisError::NotFound(hash.to_string()));
        };
        let path = root.join(hash);
        if let Some(bytes) = file_too_large(&path, max_bytes) {
            return Err(AnalysisError::TooLarge {
                hash: hash.to_string(),
                bytes,
                limit: max_bytes,
            });
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(AnalysisError::NotFound(hash.to_string()));
            }
            Err(error) => return Err(error.into()),
        };
        let transcript: Transcript = serde_json::from_slice(&bytes)?;
        // Version (and word shape) first: a future-version file should say so,
        // not "its content hashes to …" because fields we do not know were
        // dropped by the parser.
        transcript.validate(None)?;
        let actual = transcript.hash();
        if actual != hash {
            return Err(AnalysisError::Corrupt(
                hash.to_string(),
                format!("its content hashes to {actual}"),
            ));
        }
        Ok(transcript)
    }
}

/// Where analyzer products live for one project: `.nile/<project-id>/analysis/products`.
///
/// `root: None` is the report-only store: reads answer "not found" and writes
/// are refused, mirroring [`TranscriptStore`].
#[derive(Debug, Clone, Default)]
pub struct ProductStore {
    root: Option<PathBuf>,
}

impl ProductStore {
    /// A store that holds nothing (report-only consumers).
    pub fn empty() -> Self {
        Self { root: None }
    }

    /// The store beside `project_path`.
    pub fn at(project_path: &Path) -> Self {
        Self {
            root: Some(state_dir(project_path).join("analysis").join("products")),
        }
    }

    /// The directory this store reads and writes, if it has one.
    pub fn dir(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Store `product` under its own address and return that address.
    ///
    /// Idempotent: importing identical content twice returns the same
    /// address. The write is atomic (a temp file in the same directory, then a
    /// rename), so an interrupted import cannot leave a half-written product.
    pub fn import(&self, product: &AnalysisProduct) -> Result<String, ProductError> {
        let root = self.root.as_deref().ok_or(ProductError::NoStore)?;
        product.validate()?;
        let bytes = product.canonical_bytes();
        let hash = product.hash();
        std::fs::create_dir_all(root)?;
        let path = root.join(&hash);
        match self.load(&hash) {
            Ok(existing) if existing.canonical_bytes() == bytes => return Ok(hash),
            Ok(_) => {
                return Err(ProductError::Corrupt(
                    hash,
                    "a different product already has this address".to_string(),
                ));
            }
            Err(ProductError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        tmp.write_all(&bytes)?;
        tmp.write_all(b"\n")?;
        tmp.persist(&path).map_err(|error| error.error)?;
        Ok(hash)
    }

    /// Adopt a staged, already-canonical product file: verify `address` names
    /// its content, then rename it into the store.
    ///
    /// This is the host's path for an out-of-process analyzer: the child can
    /// only write inside its staging directory, and nothing lands in
    /// `analysis/products/` until this validates the bytes. Identical bytes at
    /// an existing address are idempotent; a different file under that address
    /// is a refusal, never an overwrite.
    pub fn adopt(
        &self,
        product: &AnalysisProduct,
        staged: &Path,
        address: &str,
    ) -> Result<String, ProductError> {
        let root = self.root.as_deref().ok_or(ProductError::NoStore)?;
        product.validate()?;
        if !is_product_hash(address) {
            return Err(ProductError::Invalid(format!(
                "not a product hash: {address:?}"
            )));
        }
        let canonical = product.canonical_bytes();
        let expected = product.hash();
        if address != expected {
            return Err(ProductError::Corrupt(
                address.to_string(),
                format!("its content hashes to {expected}"),
            ));
        }
        let staged_meta = std::fs::symlink_metadata(staged)?;
        if !staged_meta.file_type().is_file() {
            return Err(ProductError::Invalid(
                "the staged product is not a regular file".to_string(),
            ));
        }
        let raw = std::fs::read(staged)?;
        let content = raw.strip_suffix(b"\n").unwrap_or(&raw);
        if content != canonical.as_slice() {
            return Err(ProductError::Corrupt(
                address.to_string(),
                "the staged bytes are not the canonical product".to_string(),
            ));
        }
        std::fs::create_dir_all(root)?;
        let target = root.join(&expected);
        match self.load(&expected) {
            Ok(existing) => {
                if existing.canonical_bytes() == canonical {
                    // The content is already there; the staged copy is done.
                    let _ = std::fs::remove_file(staged);
                    return Ok(expected);
                }
                return Err(ProductError::Corrupt(
                    expected,
                    "a different product already has this address".to_string(),
                ));
            }
            Err(ProductError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
        std::fs::rename(staged, &target)?;
        Ok(expected)
    }

    /// Every product in the store, sorted by address.
    ///
    /// Best-effort like [`TranscriptStore::list`]: a missing store is empty,
    /// and a non-`a1-` name or a file that does not validate is skipped. A
    /// listing never rewrites a product or touches the project revision.
    pub fn list(&self) -> Result<Vec<ProductSummary>, ProductError> {
        self.list_with_limit(u64::MAX)
    }

    /// [`Self::list`] skipping files over `max_bytes` before loading them.
    pub fn list_with_limit(&self, max_bytes: u64) -> Result<Vec<ProductSummary>, ProductError> {
        let Some(root) = self.root.as_deref() else {
            return Ok(Vec::new());
        };
        let entries = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut summaries = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(hash) = name.to_str() else { continue };
            if !is_product_hash(hash) {
                continue;
            }
            if let Ok(product) = self.load_with_limit(hash, max_bytes) {
                summaries.push(ProductSummary::of(hash, &product));
            }
        }
        summaries.sort_by(|a, b| a.hash.cmp(&b.hash));
        Ok(summaries)
    }

    /// Read one product by address. The read-side spelling of [`Self::load`],
    /// kept for symmetry with [`Self::list`].
    pub fn get(&self, address: &str) -> Result<AnalysisProduct, ProductError> {
        self.load(address)
    }

    /// [`Self::get`] refusing a file larger than `max_bytes` from metadata
    /// before reading it.
    pub fn get_with_limit(
        &self,
        address: &str,
        max_bytes: u64,
    ) -> Result<AnalysisProduct, ProductError> {
        self.load_with_limit(address, max_bytes)
    }

    /// Read the product at `address`, verifying that the address still
    /// describes its content.
    pub fn load(&self, address: &str) -> Result<AnalysisProduct, ProductError> {
        self.load_with_limit(address, u64::MAX)
    }

    /// [`Self::load`] with a metadata size gate before the file read.
    pub fn load_with_limit(
        &self,
        address: &str,
        max_bytes: u64,
    ) -> Result<AnalysisProduct, ProductError> {
        if !is_product_hash(address) {
            return Err(ProductError::Invalid(format!(
                "not a product hash: {address:?}"
            )));
        }
        let Some(root) = self.root.as_deref() else {
            return Err(ProductError::NotFound(address.to_string()));
        };
        let path = root.join(address);
        if let Some(bytes) = file_too_large(&path, max_bytes) {
            return Err(ProductError::TooLarge {
                hash: address.to_string(),
                bytes,
                limit: max_bytes,
            });
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ProductError::NotFound(address.to_string()));
            }
            Err(error) => return Err(error.into()),
        };
        let product: AnalysisProduct = serde_json::from_slice(&bytes)?;
        product.validate()?;
        let actual = product.hash();
        if actual != address {
            return Err(ProductError::Corrupt(
                address.to_string(),
                format!("its content hashes to {actual}"),
            ));
        }
        Ok(product)
    }
}

/// The project's analysis stores, bundled so a check cannot accidentally
/// consult a transcript store from one project and a product store from
/// another. [`AnalysisStores::empty`] is the report-only case.
#[derive(Debug, Clone)]
pub struct AnalysisStores {
    /// Store for word-level transcripts.
    pub transcripts: TranscriptStore,
    /// Store for analyzer products.
    pub products: ProductStore,
}

impl AnalysisStores {
    /// No stores: every transcript/product lookup is a clean miss.
    pub fn empty() -> Self {
        Self {
            transcripts: TranscriptStore::empty(),
            products: ProductStore::empty(),
        }
    }

    /// The stores beside `project_path`.
    pub fn at(project_path: &Path) -> Self {
        Self {
            transcripts: TranscriptStore::at(project_path),
            products: ProductStore::at(project_path),
        }
    }

    /// A bundle with a transcript store and no products (the older callers).
    pub fn with_transcripts(transcripts: TranscriptStore) -> Self {
        Self {
            transcripts,
            products: ProductStore::empty(),
        }
    }

    /// A bundle with a product store and no transcripts.
    pub fn with_products(products: ProductStore) -> Self {
        Self {
            transcripts: TranscriptStore::empty(),
            products,
        }
    }
}

/// Freshness of a product against its recorded source signature.
pub trait ProductFreshness {
    /// Judge freshness against the recorded signature. A missing source is
    /// [`Freshness::Offline`] — readable, not an error.
    fn freshness(&self) -> Freshness;
}

impl ProductFreshness for AnalysisProduct {
    fn freshness(&self) -> Freshness {
        let primary = Path::new(&self.sample.source.source);
        let path = if primary.is_file() {
            primary
        } else {
            Path::new(&self.sample.source.source_arg)
        };
        let Ok(meta) = std::fs::metadata(path) else {
            return Freshness::Offline;
        };
        if !meta.is_file() {
            return Freshness::Offline;
        }
        let (secs, nanos) = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (d.as_secs(), d.subsec_nanos()))
            .unwrap_or((0, 0));
        let recorded = &self.sample.source;
        if meta.len() == recorded.source_size
            && secs == recorded.source_mtime_secs
            && nanos == recorded.source_mtime_nanos
        {
            Freshness::Fresh
        } else {
            Freshness::Stale
        }
    }
}

impl AnalysisSource for AnalysisStores {
    fn transcript(&self, hash: &str) -> Result<Transcript, AnalysisError> {
        self.transcripts.load(hash)
    }

    fn product(&self, address: &str, max_bytes: u64) -> Result<AnalysisProduct, ProductError> {
        self.products.get_with_limit(address, max_bytes)
    }

    fn product_freshness(&self, product: &AnalysisProduct) -> Freshness {
        product.freshness()
    }

    fn absolute_source(&self, path: &Path) -> Option<String> {
        std::path::absolute(path)
            .ok()
            .and_then(|path| path.into_os_string().into_string().ok())
    }
}
