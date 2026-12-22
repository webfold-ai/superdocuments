//! The service's shared state: settings, the key set, the job store and the
//! bound chunker.

use std::sync::Arc;
use std::time::Instant;

use crate::serve::auth::ApiKeys;
use crate::serve::chunk::Chunker;
#[cfg(feature = "docling")]
use crate::serve::chunk::LibraryChunker;
#[cfg(not(feature = "docling"))]
use crate::serve::chunk::StubChunker;
use crate::serve::fetch::{default_resolver, HostResolver};
use crate::serve::jobs::JobStore;
use crate::serve::settings::Settings;

/// The conversion engine: everything initialised once at start-up.
pub struct Engine {
    /// The accepted API keys.
    pub keys: ApiKeys,
    /// The async job store.
    pub jobs: JobStore,
    /// The bound chunker (see [`crate::serve::chunk`]).
    pub chunker: Arc<dyn Chunker>,
    /// The host resolver the `http` source guards with (a seam for tests; the
    /// production default is the system resolver).
    pub resolver: HostResolver,
    /// When the engine was built (reported by `/version`).
    pub started: Instant,
}

impl Engine {
    /// Initialise the engine from settings.
    ///
    /// The chunker binding is the composition point: the production binding is
    /// the library's heading-aware chunker (Orca item 369, `LibraryChunker` in
    /// `serve::chunk`) over the Markdown projection, shared by the HTTP route
    /// and the MCP tool. A build without the `docling` feature has no chunker
    /// to bind and keeps the stub (the route answers `501 chunker_not_wired`).
    pub fn new(settings: &Settings) -> Result<Self, String> {
        #[cfg(feature = "docling")]
        {
            Self::with_chunker(settings, Arc::new(LibraryChunker))
        }
        #[cfg(not(feature = "docling"))]
        {
            Self::with_chunker(settings, Arc::new(StubChunker))
        }
    }

    /// Initialise the engine with a chosen chunker (tests, and the 369 binding).
    pub fn with_chunker(settings: &Settings, chunker: Arc<dyn Chunker>) -> Result<Self, String> {
        Self::with_resolver(settings, chunker, default_resolver())
    }

    /// Initialise the engine with a chosen chunker and host resolver (tests
    /// point the resolver at a local mock; production uses the system one).
    pub fn with_resolver(
        settings: &Settings,
        chunker: Arc<dyn Chunker>,
        resolver: HostResolver,
    ) -> Result<Self, String> {
        let keys = match &settings.api_keys_file {
            Some(path) => ApiKeys::from_file(path)?,
            None => ApiKeys::empty(),
        };
        if keys.is_empty() && !settings.allow_anonymous {
            // Not fatal: an operator may intend to front the service with a
            // gateway. But it is worth one line, and it names no key.
            eprintln!(
                "superdocuments-serve: no api keys configured and allow_anonymous is false; \
                 every request will be refused with 401"
            );
        }
        Ok(Self {
            keys,
            jobs: JobStore::new(
                std::time::Duration::from_secs(settings.job_ttl_secs),
                settings.max_jobs_stored,
                settings.max_concurrent_jobs,
                settings.max_stored_result_bytes,
            ),
            chunker,
            resolver,
            started: Instant::now(),
        })
    }

    /// The engine is ready once it exists: initialisation (settings, keys, job
    /// store, chunker binding) either succeeded or the process did not start.
    pub fn ready(&self) -> bool {
        true
    }
}

/// The axum state: settings plus the engine.
#[derive(Clone)]
pub struct AppState {
    /// The settings in force.
    pub settings: Arc<Settings>,
    /// The initialised engine.
    pub engine: Arc<Engine>,
}

impl AppState {
    /// Wrap an engine and its settings.
    pub fn new(settings: Settings, engine: Engine) -> Arc<Self> {
        Arc::new(Self {
            settings: Arc::new(settings),
            engine: Arc::new(engine),
        })
    }
}
