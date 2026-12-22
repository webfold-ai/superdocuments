//! The service's shared state: settings, the key set, the job store and the
//! bound chunker.

use std::sync::Arc;
use std::time::Instant;

use crate::serve::auth::ApiKeys;
use crate::serve::chunk::{Chunker, StubChunker};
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
    /// When the engine was built (reported by `/version`).
    pub started: Instant,
}

impl Engine {
    /// Initialise the engine from settings.
    ///
    /// The chunker binding is the composition point: until the library chunker
    /// from Orca item 369 is on main this binds [`StubChunker`] (the route answers
    /// `501 chunker_not_wired`); the one-file commit after 369's merge replaces
    /// this line with the library's chunker.
    pub fn new(settings: &Settings) -> Result<Self, String> {
        Self::with_chunker(settings, Arc::new(StubChunker))
    }

    /// Initialise the engine with a chosen chunker (tests, and the 369 binding).
    pub fn with_chunker(
        settings: &Settings,
        chunker: Arc<dyn Chunker>,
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
            ),
            chunker,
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
