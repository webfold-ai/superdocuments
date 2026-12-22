//! Service settings: a flat `key = value` file plus a small set of environment
//! overrides. Every field has a default, and `docs/SERVE.md` is the operator
//! checklist kept in step with this struct (a test reads the doc).

use std::path::{Path, PathBuf};

/// The settings file named when neither a flag nor the environment names one.
pub const DEFAULT_SETTINGS_FILE: &str = "superdocuments-serve.toml";

/// Environment variable naming the settings file.
pub const ENV_SETTINGS: &str = "SUPERDOCUMENTS_SERVE_SETTINGS";

/// Everything the service reads at start-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// `bind` - the listening address.
    pub bind: String,
    /// `api_keys_file` - one API key per line; empty means no key is configured.
    pub api_keys_file: Option<PathBuf>,
    /// `allow_anonymous` - serve without a key. Local development only.
    pub allow_anonymous: bool,
    /// `allowed_file_roots` - directories a `file` source may read under.
    pub allowed_file_roots: Vec<PathBuf>,
    /// `sync_wait_secs` - how long a synchronous request waits before it is
    /// answered as an accepted task.
    pub sync_wait_secs: u64,
    /// `max_request_body_bytes` - the request body cap (`413 body_too_large`).
    pub max_request_body_bytes: usize,
    /// `max_pages` - the page cap for PDF inputs (`422 page_limit_exceeded`).
    pub max_pages: u32,
    /// `max_concurrent_jobs` - running background conversions (`429 too_many_jobs`).
    pub max_concurrent_jobs: usize,
    /// `job_ttl_secs` - how long a finished job is kept.
    pub job_ttl_secs: u64,
    /// `max_jobs_stored` - the job store's size cap.
    pub max_jobs_stored: usize,
    /// `single_use_results` - a result is served once, then it is gone.
    pub single_use_results: bool,
    /// `fetch_timeout_secs` - the timeout for an `http` source (per hop).
    pub fetch_timeout_secs: u64,
    /// `max_source_bytes` - the size cap for an `http` source.
    pub max_source_bytes: usize,
    /// `allow_private_addresses` - whether the `http` source may fetch
    /// loopback, private (RFC 1918), link-local and their IPv6 forms. Default
    /// false: the address-class guard refuses them on every hop.
    pub allow_private_addresses: bool,
    /// `max_redirect_hops` - how many redirects an `http` source may follow;
    /// every hop is re-resolved and re-classified.
    pub max_redirect_hops: usize,
    /// `max_result_bytes` - the render size cap (`0` disables it). A result
    /// over the cap is refused, never truncated.
    pub max_result_bytes: usize,
    /// `max_stored_result_bytes` - the stored-results budget in bytes, counted
    /// on the bytes actually stored; the store evicts its oldest finished
    /// results under it.
    pub max_stored_result_bytes: usize,
    /// `max_batch_requests` - how many requests one `/v1/batch` call may carry.
    pub max_batch_requests: usize,
    /// `chunk_token_limit` - the default limit when the route names none.
    pub chunk_token_limit: u32,
    /// `chunk_heading_context` - whether chunks carry their heading by default.
    pub chunk_heading_context: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:8080".to_string(),
            api_keys_file: None,
            allow_anonymous: false,
            allowed_file_roots: Vec::new(),
            sync_wait_secs: 120,
            max_request_body_bytes: 50 * 1024 * 1024,
            max_pages: 500,
            max_concurrent_jobs: 4,
            job_ttl_secs: 3_600,
            max_jobs_stored: 128,
            single_use_results: false,
            fetch_timeout_secs: 60,
            max_source_bytes: 50 * 1024 * 1024,
            allow_private_addresses: false,
            max_redirect_hops: 5,
            max_result_bytes: 64 * 1024 * 1024,
            max_stored_result_bytes: 512 * 1024 * 1024,
            max_batch_requests: 8,
            chunk_token_limit: 512,
            chunk_heading_context: true,
        }
    }
}

impl Settings {
    /// Load settings from `path` (or the default file), then apply the
    /// environment overrides.
    ///
    /// Resolution order for the file: the `path` argument, else
    /// `$SUPERDOCUMENTS_SERVE_SETTINGS`, else `./superdocuments-serve.toml`, else
    /// no file at all (defaults). A file named explicitly must exist; the
    /// default file is optional.
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let explicit = path.is_some() || std::env::var_os(ENV_SETTINGS).is_some();
        let file = path
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os(ENV_SETTINGS).map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SETTINGS_FILE));
        let mut settings = if file.exists() {
            let text = std::fs::read_to_string(&file)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            Self::parse(&text)?
        } else if explicit {
            return Err(format!("settings file {} does not exist", file.display()));
        } else {
            Self::default()
        };
        settings.apply_env()?;
        Ok(settings)
    }

    /// Parse the flat settings format: one `key = value` per line, `#` starts
    /// a comment, values are quoted strings, integers, booleans, or a bracketed
    /// list of quoted strings. Unknown keys are an error (a typo must not be
    /// silently ignored).
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut settings = Self::default();
        for (number, line) in text.lines().enumerate() {
            let line = strip_comment(line).trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected `key = value`", number + 1))?;
            settings
                .set(key.trim(), value.trim())
                .map_err(|error| format!("line {}: {error}", number + 1))?;
        }
        Ok(settings)
    }

    fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "bind" => self.bind = parse_string(value)?,
            "api_keys_file" => self.api_keys_file = Some(PathBuf::from(parse_string(value)?)),
            "allow_anonymous" => self.allow_anonymous = parse_bool(value)?,
            "allowed_file_roots" => {
                self.allowed_file_roots =
                    parse_list(value)?.into_iter().map(PathBuf::from).collect()
            }
            "sync_wait_secs" => self.sync_wait_secs = parse_u64(value)?,
            "max_request_body_bytes" => self.max_request_body_bytes = parse_usize(value)?,
            "max_pages" => self.max_pages = parse_u32(value)?,
            "max_concurrent_jobs" => self.max_concurrent_jobs = parse_usize(value)?,
            "job_ttl_secs" => self.job_ttl_secs = parse_u64(value)?,
            "max_jobs_stored" => self.max_jobs_stored = parse_usize(value)?,
            "single_use_results" => self.single_use_results = parse_bool(value)?,
            "fetch_timeout_secs" => self.fetch_timeout_secs = parse_u64(value)?,
            "max_source_bytes" => self.max_source_bytes = parse_usize(value)?,
            "allow_private_addresses" => self.allow_private_addresses = parse_bool(value)?,
            "max_redirect_hops" => self.max_redirect_hops = parse_usize(value)?,
            "max_result_bytes" => self.max_result_bytes = parse_usize(value)?,
            "max_stored_result_bytes" => self.max_stored_result_bytes = parse_usize(value)?,
            "max_batch_requests" => self.max_batch_requests = parse_usize(value)?,
            "chunk_token_limit" => self.chunk_token_limit = parse_u32(value)?,
            "chunk_heading_context" => self.chunk_heading_context = parse_bool(value)?,
            other => return Err(format!("unknown setting {other:?}")),
        }
        Ok(())
    }

    fn apply_env(&mut self) -> Result<(), String> {
        if let Some(bind) = std::env::var_os("SUPERDOCUMENTS_SERVE_BIND") {
            self.bind = bind.to_string_lossy().into_owned();
        }
        if let Some(path) = std::env::var_os("SUPERDOCUMENTS_API_KEYS_FILE") {
            self.api_keys_file = Some(PathBuf::from(path));
        }
        if let Some(value) = std::env::var_os("SUPERDOCUMENTS_ALLOW_ANONYMOUS") {
            self.allow_anonymous = parse_bool(&value.to_string_lossy())?;
        }
        if let Some(value) = std::env::var_os("SUPERDOCUMENTS_ALLOWED_FILE_ROOTS") {
            self.allowed_file_roots = std::env::split_paths(&value).collect();
        }
        Ok(())
    }
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (index, ch) in line.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..index],
            _ => {}
        }
    }
    line
}

fn parse_string(value: &str) -> Result<String, String> {
    let value = value.trim();
    if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Ok(inner.to_string())
    } else if value.is_empty() {
        Err("expected a value".to_string())
    } else {
        Ok(value.to_string())
    }
}

fn parse_bool(value: &str) -> Result<bool, String> {
    match value.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("expected `true` or `false`, got {other:?}")),
    }
}

fn parse_u64(value: &str) -> Result<u64, String> {
    value
        .trim()
        .parse()
        .map_err(|error| format!("expected a non-negative integer, got {value:?}: {error}"))
}

fn parse_usize(value: &str) -> Result<usize, String> {
    value
        .trim()
        .parse()
        .map_err(|error| format!("expected a non-negative integer, got {value:?}: {error}"))
}

fn parse_u32(value: &str) -> Result<u32, String> {
    value
        .trim()
        .parse()
        .map_err(|error| format!("expected a non-negative integer, got {value:?}: {error}"))
}

fn parse_list(value: &str) -> Result<Vec<String>, String> {
    let value = value.trim();
    let inner = value
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or_else(|| format!("expected a list like [\"a\", \"b\"], got {value:?}"))?;
    let mut items = Vec::new();
    for item in inner.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        items.push(parse_string(item)?);
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_documented_ones() {
        let settings = Settings::default();
        assert_eq!(settings.bind, "127.0.0.1:8080");
        assert_eq!(settings.sync_wait_secs, 120);
        assert_eq!(settings.max_request_body_bytes, 50 * 1024 * 1024);
        assert_eq!(settings.max_pages, 500);
        assert_eq!(settings.max_concurrent_jobs, 4);
        assert!(!settings.allow_private_addresses);
        assert_eq!(settings.max_redirect_hops, 5);
        assert_eq!(settings.max_result_bytes, 64 * 1024 * 1024);
        assert_eq!(settings.max_stored_result_bytes, 512 * 1024 * 1024);
        assert_eq!(settings.max_batch_requests, 8);
        assert!(!settings.allow_anonymous);
        assert!(!settings.single_use_results);
    }

    #[test]
    fn the_file_sets_every_field() {
        let text = r#"
# a comment
bind = "0.0.0.0:9000"
api_keys_file = "/etc/superdocuments/keys"
allow_anonymous = false
allowed_file_roots = ["/srv/docs", "/srv/more"]
sync_wait_secs = 5
max_request_body_bytes = 1024
max_pages = 7
max_concurrent_jobs = 2
job_ttl_secs = 60
max_jobs_stored = 9
single_use_results = true
fetch_timeout_secs = 3
max_source_bytes = 2048
allow_private_addresses = true
max_redirect_hops = 2
max_result_bytes = 4096
max_stored_result_bytes = 8192
max_batch_requests = 3
chunk_token_limit = 64
chunk_heading_context = false
"#;
        let settings = Settings::parse(text).expect("parse");
        assert_eq!(settings.bind, "0.0.0.0:9000");
        assert_eq!(
            settings.api_keys_file.as_deref(),
            Some(Path::new("/etc/superdocuments/keys"))
        );
        assert_eq!(settings.allowed_file_roots.len(), 2);
        assert_eq!(settings.sync_wait_secs, 5);
        assert_eq!(settings.max_pages, 7);
        assert!(settings.allow_private_addresses);
        assert_eq!(settings.max_redirect_hops, 2);
        assert_eq!(settings.max_result_bytes, 4096);
        assert_eq!(settings.max_stored_result_bytes, 8192);
        assert_eq!(settings.max_batch_requests, 3);
        assert_eq!(settings.chunk_token_limit, 64);
        assert!(!settings.chunk_heading_context);
    }

    #[test]
    fn an_unknown_key_is_an_error_not_a_silent_default() {
        let error = Settings::parse("max_pages_typo = 3").expect_err("unknown key");
        assert!(error.contains("unknown setting"), "{error}");
    }

    #[test]
    fn a_comment_inside_a_quoted_value_is_kept() {
        let settings = Settings::parse(r#"bind = "127.0.0.1:1#2" # a comment"#).expect("parse");
        assert_eq!(settings.bind, "127.0.0.1:1#2");
    }

    #[test]
    fn the_operator_checklist_documents_every_setting() {
        let doc = include_str!("../../docs/SERVE.md");
        for key in [
            "bind",
            "api_keys_file",
            "allow_anonymous",
            "allowed_file_roots",
            "sync_wait_secs",
            "max_request_body_bytes",
            "max_pages",
            "max_concurrent_jobs",
            "job_ttl_secs",
            "max_jobs_stored",
            "single_use_results",
            "fetch_timeout_secs",
            "max_source_bytes",
            "allow_private_addresses",
            "max_redirect_hops",
            "max_result_bytes",
            "max_stored_result_bytes",
            "max_batch_requests",
            "chunk_token_limit",
            "chunk_heading_context",
        ] {
            assert!(doc.contains(key), "docs/SERVE.md does not document {key}");
        }
    }
}
