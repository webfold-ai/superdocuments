//! Source resolution: an `http` URL (fetched) or a `file` path under a
//! configured allowed root (read).
//!
//! The `http` source is an SSRF surface, so the fetch is guarded (item 370
//! review round 1, hardened in the item 370 follow-up): an `http`/`https`
//! scheme allow-list; the host is resolved and every resolved address is
//! classified - loopback, RFC 1918 private, link-local (the cloud-metadata
//! class), unspecified, the whole this-network block `0.0.0.0/8`, multicast,
//! and the carrier-grade NAT shared range `100.64.0.0/10`, plus the IPv6 forms
//! (loopback, unique-local, link-local, and the IPv4-mapped, IPv4-compatible
//! and NAT64 embeddings classified as their embedded IPv4 address) - REFUSED
//! unless the operator explicitly sets `allow_private_addresses`; every
//! redirect hop is re-resolved and re-classified before it is followed, under
//! `max_redirect_hops`; and the size cap (`max_source_bytes`) is enforced
//! while the body streams. The connection is pinned to the addresses the
//! guard classified, so a DNS answer cannot change between the check and the
//! fetch.
//!
//! The other docling source kinds (`s3`, `gcs`, `azure_blob`, `google_drive`)
//! are named follow-ups: a request for them is refused with
//! `source_kind_not_supported`, and `/capabilities` lists them as not wired.

use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;
use url::{Host, Url};

use crate::serve::error::ApiError;
use crate::serve::state::AppState;

/// The bytes of a resolved source, with the name the converter sees.
#[derive(Debug, Clone)]
pub struct FetchedSource {
    /// The document bytes.
    pub bytes: Vec<u8>,
    /// The name used for extension detection and DoclingDocument provenance.
    pub filename: String,
    /// `http` or `file`.
    pub kind: &'static str,
}

/// One resolved host: the addresses the address-class guard classifies, and
/// the addresses the client connects to. In production they are the same
/// addresses (the guard pins the connection to what it checked, so DNS cannot
/// answer differently between the check and the fetch). Tests point `connect`
/// at a local mock while `classified` keeps the production answer.
#[derive(Debug, Clone)]
pub struct ResolvedHost {
    /// Every address the host resolved to; all of them must be allowed.
    pub classified: Vec<IpAddr>,
    /// The addresses the client connects to (the URL's port included).
    pub connect: Vec<SocketAddr>,
}

/// The host resolver the `http` source uses (a seam for tests; production
/// uses the system resolver).
pub type HostResolver = Arc<dyn Fn(&str, u16) -> Result<ResolvedHost, String> + Send + Sync>;

/// The production resolver: the system's own address resolution. It blocks,
/// so the caller runs it on a blocking thread.
pub fn default_resolver() -> HostResolver {
    Arc::new(|host, port| {
        let target = format!("{host}:{port}");
        let addrs: Vec<SocketAddr> = target
            .to_socket_addrs()
            .map_err(|error| format!("cannot resolve {host}: {error}"))?
            .collect();
        Ok(ResolvedHost {
            classified: addrs.iter().map(|addr| addr.ip()).collect(),
            connect: addrs,
        })
    })
}

/// The refused address classes, by name. IPv4: loopback, RFC 1918 private,
/// link-local (the cloud-metadata class), unspecified, the whole this-network
/// block (the all-zeros range `0.0.0.0/8`, of which the unspecified address is
/// one endpoint), multicast, and the carrier-grade NAT shared range
/// (`100.64.0.0/10`, RFC 6598). IPv6: loopback, unique-local, link-local,
/// unspecified and multicast, plus the IPv4-mapped, IPv4-compatible and NAT64
/// forms (each classified as its embedded IPv4 address).
fn refused_class(ip: IpAddr) -> Option<&'static str> {
    match ip {
        IpAddr::V4(v4) => refused_class_v4(v4),
        IpAddr::V6(v6) => refused_class_v6(v6),
    }
}

fn refused_class_v4(ip: Ipv4Addr) -> Option<&'static str> {
    if ip.is_loopback() {
        Some("loopback")
    } else if ip.is_private() {
        Some("private (RFC 1918)")
    } else if ip.is_link_local() {
        Some("link-local")
    } else if ip.is_unspecified() {
        Some("unspecified")
    } else if ip.is_multicast() {
        Some("multicast")
    } else if ip.octets()[0] == 0 {
        // The rest of the this-network block 0.0.0.0/8: no HTTP target is
        // ever an all-zeros-prefix address (the unspecified endpoint 0.0.0.0
        // is named above).
        Some("this-network")
    } else if ip.octets()[0] == 100 && (ip.octets()[1] & 0xc0) == 0x40 {
        // 100.64.0.0/10: carrier-grade NAT, the shared address space between
        // a carrier and its subscribers (RFC 6598).
        Some("carrier-grade NAT")
    } else {
        None
    }
}

fn refused_class_v6(ip: Ipv6Addr) -> Option<&'static str> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return refused_class_v4(v4);
    }
    let octets = ip.octets();
    if ip.is_loopback() {
        Some("loopback")
    } else if (octets[0] & 0xfe) == 0xfc {
        // fc00::/7: unique-local.
        Some("unique-local")
    } else if octets[0] == 0xfe && (octets[1] & 0xc0) == 0x80 {
        // fe80::/10: link-local.
        Some("link-local")
    } else if ip.is_unspecified() {
        Some("unspecified")
    } else if ip.is_multicast() {
        Some("multicast")
    } else if octets[..12].iter().all(|byte| *byte == 0) {
        // The deprecated IPv4-compatible form `::a.b.c.d` (RFC 4291): the
        // first twelve octets are zero and the address is not itself :: or
        // ::1 (both named above), so the last four octets are the embedded
        // IPv4 address - classified as its IPv4 self.
        refused_class_v4(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ))
    } else if octets[0] == 0x00
        && octets[1] == 0x64
        && octets[2] == 0xff
        && octets[3] == 0x9b
        && octets[4..12].iter().all(|byte| *byte == 0)
    {
        // The NAT64 well-known prefix `64:ff9b::/96` (RFC 6052): the last
        // four octets are the embedded IPv4 address, translated by a NAT64
        // gateway - classified as its IPv4 self. A public embedded address
        // (a genuine NAT64 destination) passes.
        refused_class_v4(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ))
    } else {
        None
    }
}

/// The classes `allow_private_addresses` turns on (an explicit operator
/// choice for self-hosted internal sources): loopback, the RFC 1918 private
/// ranges, link-local, and the IPv6 unique-local and link-local forms. The
/// setting's semantics are unchanged by the later additions: it turns on the
/// private classes as a whole and nothing else. The whole this-network block
/// and the carrier-grade NAT shared range stay refused even with the setting
/// (no HTTP target is ever a this-network address, and carrier-grade NAT is
/// shared transit space, not self-hosted infra), and the IPv4-compatible and
/// NAT64 embeddings are not classes of their own: they take their embedded
/// literal's class, so the setting governs them exactly as it governs the
/// plain and IPv4-mapped forms of the same literal. Unspecified and multicast
/// stay refused even with the setting: no HTTP target is ever the zero
/// address or a multicast group.
fn allowed_when_private(class: &str) -> bool {
    matches!(
        class,
        "loopback" | "private (RFC 1918)" | "link-local" | "unique-local"
    )
}

/// Parse a source URL and enforce the scheme allow-list: `http` and `https`
/// only (`file`, `ftp`, `data`, `gopher` and everything else is refused).
fn parse_source_url(raw: &str) -> Result<Url, ApiError> {
    let url = Url::parse(raw).map_err(|error| {
        ApiError::invalid(format!("the source url is not a valid URL: {error}"))
    })?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(ApiError::invalid(format!(
            "an http source url must be http:// or https://, not {:?}",
            url.scheme()
        )));
    }
    Ok(url)
}

/// Resolve (or parse) the URL's host and classify every address. Returns the
/// resolved shape, or the refusal naming the class and the setting.
async fn resolve_and_classify(state: &Arc<AppState>, url: &Url) -> Result<ResolvedHost, ApiError> {
    let host_display = url.host_str().unwrap_or_default().to_string();
    let port = url.port_or_known_default().unwrap_or(80);
    let resolved = match url.host() {
        Some(Host::Ipv4(ip)) => ResolvedHost {
            classified: vec![IpAddr::V4(ip)],
            connect: vec![SocketAddr::new(IpAddr::V4(ip), port)],
        },
        Some(Host::Ipv6(ip)) => ResolvedHost {
            classified: vec![IpAddr::V6(ip)],
            connect: vec![SocketAddr::new(IpAddr::V6(ip), port)],
        },
        Some(Host::Domain(name)) => {
            let name = name.to_string();
            let resolver = state.engine.resolver.clone();
            tokio::task::spawn_blocking(move || resolver(&name, port))
                .await
                .map_err(|error| {
                    ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "upstream_fetch_failed",
                        format!("resolving the source host failed: {error}"),
                    )
                })?
                .map_err(|error| {
                    ApiError::new(StatusCode::BAD_GATEWAY, "upstream_fetch_failed", error)
                })?
        }
        None => return Err(ApiError::invalid("the source url has no host")),
    };
    if resolved.classified.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "upstream_fetch_failed",
            format!("the source host {host_display:?} resolved to no address"),
        ));
    }
    let private_ok = state.settings.allow_private_addresses;
    for ip in &resolved.classified {
        if let Some(class) = refused_class(*ip) {
            if private_ok && allowed_when_private(class) {
                continue;
            }
            return Err(ApiError::source_address_refused(class, &host_display));
        }
    }
    Ok(resolved)
}

/// Resolve one source description. `params` is the request's source object
/// (for example `{"kind": "http", "url": "..."}`).
pub async fn resolve_source(
    state: &Arc<AppState>,
    kind: &str,
    params: &serde_json::Map<String, serde_json::Value>,
) -> Result<FetchedSource, ApiError> {
    match kind {
        "http" => {
            let url = params
                .get("url")
                .and_then(|value| value.as_str())
                .ok_or_else(|| ApiError::invalid("an http source needs a `url` string"))?;
            // A caller may pin immutable RASL (or any HTTP object) to a
            // full SHA-256 digest. Fetch via the existing SSRF guard and size
            // limit; never treat an ETag or a URL as proof of the bytes.
            let expected = match params.get("sha256") {
                None => None,
                Some(value) => Some(value.as_str().filter(|digest| {
                    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                }).ok_or_else(|| ApiError::invalid("sha256: expected 64 lowercase hexadecimal characters"))?),
            };
            let mut source = fetch_http(state, url).await?;
            if let Some(expected) = expected {
                verify_source_digest(expected, &source.bytes)?;
                if let Some(filename) = params.get("filename") {
                    let filename = filename.as_str().filter(|name| {
                        !name.is_empty() && name.len() <= 255 && !name.contains(['/', '\\', '\0']) && *name != "." && *name != ".."
                    }).ok_or_else(|| ApiError::invalid("filename: expected a single filename"))?;
                    source.filename = filename.to_owned();
                }
            }
            Ok(source)
        }
        "dataset" => {
            // A service credential must not become a confused-deputy fetcher:
            // the operator chooses exactly one origin and one repository.
            let origin = std::env::var("SUPERDOCUMENTS_DATASET_ORIGIN")
                .map_err(|_| ApiError::invalid("dataset source is not configured"))?;
            let repo = std::env::var("SUPERDOCUMENTS_DATASET_REPO")
                .map_err(|_| ApiError::invalid("dataset source is not configured"))?;
            let token = std::env::var("SUPERDOCUMENTS_DATASET_TOKEN")
                .map_err(|_| ApiError::invalid("dataset credential is not configured"))?;
            let param = |key: &str| params.get(key).and_then(|v| v.as_str())
                .ok_or_else(|| ApiError::invalid(format!("dataset source needs {key}")));
            let revision = param("revision")?;
            let path = param("path")?;
            let digest = param("sha256")?;
            let component = |p: &str| !p.is_empty() && p.len() <= 96 && p != "." && p != ".."
                && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
            let hex = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            if !hex(revision) || !hex(digest) || path.len() > 1024 || !path.split('/').all(component)
                || repo.split('/').count() != 2 || !repo.split('/').all(component) || token.is_empty() {
                return Err(ApiError::invalid("invalid pinned dataset source"));
            }
            let origin = parse_source_url(&origin)?;
            if origin.username() != "" || origin.password().is_some() || origin.query().is_some()
                || origin.fragment().is_some() || origin.path() != "/"
                || (origin.scheme() != "https" && !matches!(origin.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))) {
                return Err(ApiError::invalid("dataset origin must be HTTPS or loopback"));
            }
            let url = format!("{}/datasets/{repo}/resolve/{revision}/{path}", origin.as_str().trim_end_matches('/'));
            let mut source = fetch_http_inner(state, &url, Some(&token)).await?;
            verify_source_digest(digest, &source.bytes)?;
            source.filename = path.rsplit('/').next().unwrap().to_owned();
            Ok(source)
        }
        "file" => {
            let path = params
                .get("path")
                .and_then(|value| value.as_str())
                .ok_or_else(|| ApiError::invalid("a file source needs a `path` string"))?;
            read_file(state, path)
        }
        "s3" | "gcs" | "azure_blob" | "google_drive" => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "source_kind_not_supported",
            format!(
                "source kind {kind:?} is a named follow-up, not wired in this build; \
                 this build serves `http` and `file` (see /capabilities)"
            ),
        )),
        other => Err(ApiError::invalid(format!(
            "unknown source kind {other:?}; this build serves `http` and `file`"
        ))),
    }
}

/// Verify the full digest using the existing Wirefold cryptographic primitive.
fn verify_source_digest(expected: &str, bytes: &[u8]) -> Result<(), ApiError> {
    use std::fmt::Write as _;
    let actual = wirefold::crypto::sha256(bytes).iter().fold(String::with_capacity(64), |mut hex, byte| {
        write!(&mut hex, "{byte:02x}").expect("writing into a String cannot fail");
        hex
    });
    if expected != actual {
        return Err(ApiError::new(StatusCode::BAD_GATEWAY, "source_digest_mismatch", "source bytes do not match the expected SHA-256"));
    }
    Ok(())
}

/// Fetch an `http(s)` URL through the address-class guard, bounded by
/// `max_source_bytes` and `fetch_timeout_secs`, following at most
/// `max_redirect_hops` redirects and re-classifying every hop. The timeout
/// applies per hop, so the total stays bounded by
/// (max_redirect_hops + 1) x fetch_timeout_secs.
pub async fn fetch_http(state: &Arc<AppState>, raw: &str) -> Result<FetchedSource, ApiError> {
    fetch_http_inner(state, raw, None).await
}

async fn fetch_http_inner(state: &Arc<AppState>, raw: &str, token: Option<&str>) -> Result<FetchedSource, ApiError> {
    let settings = &state.settings;
    let mut url = parse_source_url(raw)?;
    let mut hops = 0usize;
    loop {
        // The guard runs before every request - including every redirect hop.
        // A refused class never leaves the process.
        let resolved = resolve_and_classify(state, &url).await?;
        let host = url.host_str().unwrap_or_default().to_string();
        let mut builder = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(settings.fetch_timeout_secs))
            .user_agent(concat!("superdocuments-serve/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy();
        if !resolved.connect.is_empty() {
            // Pin the connection to the addresses the guard just classified.
            builder = builder.resolve_to_addrs(&host, &resolved.connect);
        }
        let client = builder.build().map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                format!("cannot build the http client: {error}"),
            )
        })?;
        let request = client.get(url.clone());
        let request = if let Some(token) = token { request.bearer_auth(token) } else { request };
        let response = request.send().await.map_err(|error| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_fetch_failed",
                format!("fetching the source failed: {error}"),
            )
        })?;
        if response.status().is_redirection() {
            if token.is_some() {
                return Err(ApiError::new(StatusCode::BAD_GATEWAY, "upstream_fetch_failed", "dataset redirects are refused"));
            }
            hops += 1;
            if hops > settings.max_redirect_hops {
                return Err(ApiError::too_many_redirects(settings.max_redirect_hops));
            }
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "upstream_fetch_failed",
                        "the source answered a redirect without a Location header",
                    )
                })?;
            url = url.join(location).map_err(|error| {
                ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "upstream_fetch_failed",
                    format!("the redirect target is not a valid URL: {error}"),
                )
            })?;
            if url.scheme() != "http" && url.scheme() != "https" {
                return Err(ApiError::invalid(format!(
                    "a redirect must stay within http(s), not {:?}",
                    url.scheme()
                )));
            }
            continue;
        }
        if !response.status().is_success() {
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_fetch_failed",
                format!("the source answered HTTP {}", response.status().as_u16()),
            ));
        }
        if let Some(length) = response.content_length() {
            if length as usize > settings.max_source_bytes {
                return Err(ApiError::body_too_large(
                    settings.max_source_bytes,
                    Some(length as usize),
                ));
            }
        }
        // The size cap is enforced while the body streams: the fetch aborts
        // the moment the bytes read pass the cap, whatever the declared
        // length said.
        let mut bytes = Vec::new();
        let mut response = response;
        while let Some(chunk) = response.chunk().await.map_err(|error| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "upstream_fetch_failed",
                format!("reading the source failed: {error}"),
            )
        })? {
            if bytes.len() + chunk.len() > settings.max_source_bytes {
                return Err(ApiError::body_too_large(
                    settings.max_source_bytes,
                    Some(bytes.len() + chunk.len()),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let filename = url_filename(url.as_str());
        return Ok(FetchedSource {
            bytes,
            filename,
            kind: "http",
        });
    }
}

/// Read a `file` source: a relative path under one of `allowed_file_roots`.
///
/// The path is refused when it is absolute, when it holds a `..` component, or
/// when it resolves (after symlinks) outside every allowed root. The read is
/// bounded by `max_request_body_bytes`: a file over the cap is refused before
/// it is read whole (the conversion would refuse it afterwards anyway).
pub fn read_file(state: &Arc<AppState>, path: &str) -> Result<FetchedSource, ApiError> {
    let settings = &state.settings;
    if settings.allowed_file_roots.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "file_source_disabled",
            "no allowed_file_roots are configured, so file sources are disabled",
        ));
    }
    let requested = Path::new(path);
    if requested.is_absolute() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_source_path",
            "a file source path must be relative to an allowed root, not absolute",
        ));
    }
    if requested.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_source_path",
            "a file source path must not contain `..`, a root, or a prefix",
        ));
    }
    let mut refusal = None;
    for root in &settings.allowed_file_roots {
        let root = root.canonicalize().map_err(|error| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                format!("allowed_file_roots entry {}: {error}", root.display()),
            )
        })?;
        let candidate = root.join(requested);
        let resolved = match candidate.canonicalize() {
            Ok(resolved) => resolved,
            Err(error) => {
                refusal = Some(format!("{}: {error}", candidate.display()));
                continue;
            }
        };
        if !resolved.starts_with(&root) {
            continue;
        }
        let cap = settings.max_request_body_bytes;
        let bytes = {
            let file = std::fs::File::open(&resolved).map_err(|error| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "source_read_failed",
                    format!("reading the source failed: {error}"),
                )
            })?;
            let mut bytes = Vec::new();
            file.take(cap.saturating_add(1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|error| {
                    ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "source_read_failed",
                        format!("reading the source failed: {error}"),
                    )
                })?;
            bytes
        };
        if bytes.len() > cap {
            return Err(ApiError::body_too_large(cap, Some(bytes.len())));
        }
        return Ok(FetchedSource {
            bytes,
            filename: resolved.to_string_lossy().into_owned(),
            kind: "file",
        });
    }
    Err(ApiError::new(
        StatusCode::BAD_REQUEST,
        "invalid_source_path",
        match refusal {
            Some(detail) => format!("the source is not a readable file: {detail}"),
            None => "the source resolves outside every allowed root".to_string(),
        },
    ))
}

/// The filename a URL suggests: the last segment of its path, else `download`.
fn url_filename(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    let path = path.split_once('/').map(|(_, path)| path).unwrap_or("");
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    if last.is_empty() {
        "download".to_string()
    } else {
        last.to_string()
    }
}

/// Canonicalise a root for display in `/capabilities` (never a secret).
pub fn display_root(root: &Path) -> String {
    let root: PathBuf = root.to_path_buf();
    root.canonicalize()
        .unwrap_or(root)
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn immutable_source_digest_accepts_exact_bytes_and_rejects_corruption() {
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_source_digest(digest, b"abc").is_ok());
        assert!(verify_source_digest(digest, b"abd").is_err());
    }

    use super::*;
    use crate::serve::chunk::StubChunker;
    use crate::serve::settings::Settings;
    use crate::serve::{AppState, Engine};
    use std::collections::HashMap;

    fn seam(entries: &[(&'static str, Vec<IpAddr>)]) -> HostResolver {
        let map: HashMap<String, ResolvedHost> = entries
            .iter()
            .map(|(name, ips)| {
                (
                    (*name).to_string(),
                    ResolvedHost {
                        classified: ips.clone(),
                        connect: Vec::new(),
                    },
                )
            })
            .collect();
        Arc::new(move |host: &str, _port: u16| {
            map.get(host)
                .cloned()
                .ok_or_else(|| format!("unresolved in the test seam: {host}"))
        })
    }

    fn state_with(settings: Settings, resolver: HostResolver) -> Arc<AppState> {
        let engine =
            Engine::with_resolver(&settings, Arc::new(StubChunker), resolver).expect("engine");
        AppState::new(settings, engine)
    }

    fn default_state(resolver: HostResolver) -> Arc<AppState> {
        state_with(Settings::default(), resolver)
    }

    #[test]
    fn the_classifier_refuses_every_named_class() {
        let refused: [(IpAddr, &str); 24] = [
            ("127.0.0.1".parse().unwrap(), "loopback"),
            ("127.8.8.8".parse().unwrap(), "loopback"),
            ("10.1.2.3".parse().unwrap(), "private (RFC 1918)"),
            ("172.16.0.1".parse().unwrap(), "private (RFC 1918)"),
            ("172.31.255.255".parse().unwrap(), "private (RFC 1918)"),
            ("192.168.5.5".parse().unwrap(), "private (RFC 1918)"),
            ("169.254.169.254".parse().unwrap(), "link-local"),
            ("0.0.0.0".parse().unwrap(), "unspecified"),
            ("224.0.0.1".parse().unwrap(), "multicast"),
            ("::1".parse().unwrap(), "loopback"),
            ("fd00::5".parse().unwrap(), "unique-local"),
            ("fe80::1".parse().unwrap(), "link-local"),
            ("ff02::1".parse().unwrap(), "multicast"),
            // The whole this-network block, not only the unspecified address.
            ("0.1.2.3".parse().unwrap(), "this-network"),
            ("0.255.255.255".parse().unwrap(), "this-network"),
            // The carrier-grade NAT shared range, both endpoints in.
            ("100.64.0.1".parse().unwrap(), "carrier-grade NAT"),
            ("100.100.100.100".parse().unwrap(), "carrier-grade NAT"),
            ("100.127.255.255".parse().unwrap(), "carrier-grade NAT"),
            // The IPv4-compatible embedding (::a.b.c.d) is its IPv4 self.
            ("::127.0.0.1".parse().unwrap(), "loopback"),
            ("::10.0.0.9".parse().unwrap(), "private (RFC 1918)"),
            ("::169.254.169.254".parse().unwrap(), "link-local"),
            // The NAT64 embedding (64:ff9b::a.b.c.d) is its IPv4 self.
            ("64:ff9b::127.0.0.1".parse().unwrap(), "loopback"),
            ("64:ff9b::10.0.0.9".parse().unwrap(), "private (RFC 1918)"),
            ("64:ff9b::169.254.169.254".parse().unwrap(), "link-local"),
        ];
        for (ip, class) in refused {
            assert_eq!(refused_class(ip), Some(class), "{ip}");
        }
        // An IPv4-mapped address is classified as its IPv4 address.
        assert_eq!(
            refused_class("::ffff:127.0.0.1".parse().unwrap()),
            Some("loopback")
        );
        assert_eq!(
            refused_class("::ffff:10.0.0.9".parse().unwrap()),
            Some("private (RFC 1918)")
        );
        // Just outside the ranges: 100.63.x and 100.128.x are not the
        // carrier-grade NAT block; an embedding of a public address is a
        // genuine (if deprecated) destination and passes.
        for ip in [
            "100.63.255.255",
            "100.128.0.1",
            "::8.8.8.8",
            "64:ff9b::8.8.8.8",
            "64:ff9b::203.0.113.7",
        ] {
            assert_eq!(refused_class(ip.parse().unwrap()), None, "{ip}");
        }
        // Public addresses pass.
        for ip in ["8.8.8.8", "203.0.113.7", "2606:4700::6810:84e5"] {
            assert_eq!(refused_class(ip.parse().unwrap()), None, "{ip}");
        }
    }

    #[test]
    fn the_scheme_allow_list_takes_http_and_https_only() {
        for raw in [
            "file:///etc/passwd",
            "ftp://x/y",
            "data:text/plain,x",
            "gopher://x",
        ] {
            let error = parse_source_url(raw).expect_err(raw);
            assert_eq!(error.code, "invalid_request");
            assert!(error.message.contains("http:// or https://"), "{error}");
        }
        for raw in ["http://example.org/a.md", "https://example.org/a.md"] {
            assert!(parse_source_url(raw).is_ok(), "{raw}");
        }
    }

    #[tokio::test]
    async fn a_loopback_literal_is_refused_before_it_is_dialled() {
        let state = default_state(default_resolver());
        let error = fetch_http(&state, "http://127.0.0.1:9/loop.md")
            .await
            .expect_err("loopback");
        assert_eq!(error.code, "source_address_refused");
        assert!(error.message.contains("loopback"), "{error}");
    }

    #[tokio::test]
    async fn a_name_resolving_to_a_private_address_is_refused() {
        let resolver = seam(&[("private.test", vec!["10.0.0.9".parse().unwrap()])]);
        let state = default_state(resolver);
        let error = fetch_http(&state, "http://private.test/doc.md")
            .await
            .expect_err("private");
        assert_eq!(error.code, "source_address_refused");
        assert!(error.message.contains("private (RFC 1918)"), "{error}");
    }

    #[tokio::test]
    async fn a_this_network_address_is_refused() {
        let resolver = seam(&[("zeros.test", vec!["0.1.2.3".parse().unwrap()])]);
        let state = default_state(resolver);
        let error = fetch_http(&state, "http://zeros.test/doc.md")
            .await
            .expect_err("this-network");
        assert_eq!(error.code, "source_address_refused");
        assert!(error.message.contains("this-network"), "{error}");
    }

    #[tokio::test]
    async fn a_carrier_grade_nat_address_is_refused() {
        let resolver = seam(&[("cgnat.test", vec!["100.64.1.9".parse().unwrap()])]);
        let state = default_state(resolver);
        let error = fetch_http(&state, "http://cgnat.test/doc.md")
            .await
            .expect_err("carrier-grade NAT");
        assert_eq!(error.code, "source_address_refused");
        assert!(error.message.contains("carrier-grade NAT"), "{error}");
    }

    #[tokio::test]
    async fn an_ipv4_compatible_embedding_of_a_refused_class_is_refused() {
        let state = default_state(default_resolver());
        let error = fetch_http(&state, "http://[::127.0.0.1]:9/embed.md")
            .await
            .expect_err("compatible embedding");
        assert_eq!(error.code, "source_address_refused");
        assert!(error.message.contains("loopback"), "{error}");
    }

    #[tokio::test]
    async fn a_nat64_embedding_of_a_refused_class_is_refused() {
        let state = default_state(default_resolver());
        let error = fetch_http(&state, "http://[64:ff9b::127.0.0.1]:9/embed.md")
            .await
            .expect_err("NAT64 embedding");
        assert_eq!(error.code, "source_address_refused");
        assert!(error.message.contains("loopback"), "{error}");
    }

    #[tokio::test]
    async fn the_private_setting_allows_the_refused_classes_but_never_multicast() {
        let settings = Settings {
            allow_private_addresses: true,
            ..Settings::default()
        };
        let resolver = seam(&[
            ("private.test", vec!["10.0.0.9".parse().unwrap()]),
            ("v6.test", vec!["fd00::5".parse().unwrap()]),
            ("multi.test", vec!["224.0.0.1".parse().unwrap()]),
        ]);
        let state = state_with(settings, resolver);
        // The private classes pass the guard (the connection itself fails
        // against the seam's empty answer - the point is the guard said yes).
        let error = fetch_http(&state, "http://private.test/doc.md")
            .await
            .expect_err("the seam resolves to nothing to dial");
        assert_eq!(error.code, "upstream_fetch_failed", "{error}");
        let error = fetch_http(&state, "http://v6.test/doc.md")
            .await
            .expect_err("the seam resolves to nothing to dial");
        assert_eq!(error.code, "upstream_fetch_failed", "{error}");
        // Multicast stays refused with the setting on.
        let error = fetch_http(&state, "http://multi.test/doc.md")
            .await
            .expect_err("multicast");
        assert_eq!(error.code, "source_address_refused", "{error}");
    }

    /// The recorded choice for the follow-up's classes: `allow_private_addresses`
    /// turns on the private classes as a whole and nothing else. The whole
    /// this-network block and the carrier-grade NAT shared range stay refused
    /// even with the setting on; the embeddings take their embedded literal's
    /// class, so an embedded private literal behaves like the plain or
    /// IPv4-mapped form of the same literal.
    #[tokio::test]
    async fn the_private_setting_still_refuses_this_network_and_carrier_grade_nat() {
        let settings = Settings {
            allow_private_addresses: true,
            ..Settings::default()
        };
        let resolver = seam(&[
            ("zeros.test", vec!["0.1.2.3".parse().unwrap()]),
            ("cgnat.test", vec!["100.64.1.9".parse().unwrap()]),
            ("embedded.test", vec!["::10.0.0.9".parse().unwrap()]),
            ("nat64.test", vec!["64:ff9b::10.0.0.9".parse().unwrap()]),
        ]);
        let state = state_with(settings, resolver);
        for (name, class) in [
            ("zeros.test", "this-network"),
            ("cgnat.test", "carrier-grade NAT"),
        ] {
            let error = fetch_http(&state, &format!("http://{name}/doc.md"))
                .await
                .expect_err(class);
            assert_eq!(error.code, "source_address_refused", "{class}: {error}");
            assert!(error.message.contains(class), "{error}");
        }
        // The embeddings of a private literal pass, exactly like the mapped
        // form (the guard said yes; the seam has nothing to dial).
        for name in ["embedded.test", "nat64.test"] {
            let error = fetch_http(&state, &format!("http://{name}/doc.md"))
                .await
                .expect_err("the seam resolves to nothing to dial");
            assert_eq!(error.code, "upstream_fetch_failed", "{error}");
        }
    }

    #[tokio::test]
    async fn a_mixed_dns_answer_is_refused_when_any_address_is_refused() {
        let resolver = seam(&[(
            "mixed.test",
            vec!["203.0.113.7".parse().unwrap(), "10.0.0.9".parse().unwrap()],
        )]);
        let state = default_state(resolver);
        let error = fetch_http(&state, "http://mixed.test/doc.md")
            .await
            .expect_err("mixed answer");
        assert_eq!(error.code, "source_address_refused");
    }

    #[test]
    fn a_url_filename_is_its_last_segment() {
        assert_eq!(
            url_filename("https://example.org/a/report.pdf?x=1"),
            "report.pdf"
        );
        assert_eq!(url_filename("https://example.org/a/"), "a");
        assert_eq!(url_filename("https://example.org"), "download");
    }
}
