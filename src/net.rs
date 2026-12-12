// How Radar reaches the network: shared HTTP connections, the proxy the
// system's environment names, and the certificates both Radar and the system
// trust. Error text names the kind of failure, never the address asked for,
// so a search never ends up in the log.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::pki_types::CertificateDer;

/// An unreachable host gives up after this long.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// A whole request, answer included, gives up after this long.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// The proxies named by `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` and
/// `NO_PROXY` (upper or lower case).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProxySettings {
    /// For `https://` addresses: `HTTPS_PROXY`, else `ALL_PROXY`.
    https: Option<String>,
    /// For `http://` addresses: `HTTP_PROXY`, else `ALL_PROXY`.
    http: Option<String>,
    /// Hosts reached directly, from `NO_PROXY`.
    no_proxy: Vec<String>,
}

impl ProxySettings {
    /// Reads the settings from the process environment.
    pub fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Reads the settings through `var`, which gives a variable's value.
    pub fn from_lookup(var: impl Fn(&str) -> Option<String>) -> Self {
        let first = |names: &[&str]| {
            names
                .iter()
                .filter_map(|name| var(name))
                .map(|value| value.trim().to_string())
                .find(|value| !value.is_empty())
        };
        let all = first(&["ALL_PROXY", "all_proxy"]);
        Self {
            https: first(&["HTTPS_PROXY", "https_proxy"]).or_else(|| all.clone()),
            http: first(&["HTTP_PROXY", "http_proxy"]).or(all),
            no_proxy: first(&["NO_PROXY", "no_proxy"])
                .map(|list| {
                    list.split([',', ' '])
                        .map(no_proxy_entry)
                        .filter(|entry| !entry.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// The proxy to send a request for `url` through, or `None` to connect
    /// directly.
    pub fn proxy_for(&self, url: &str) -> Option<&str> {
        let proxy = if url.starts_with("https://") {
            self.https.as_deref()
        } else if url.starts_with("http://") {
            self.http.as_deref()
        } else {
            None
        }?;
        let host = host(url).to_ascii_lowercase();
        let bypass = self.no_proxy.iter().any(|entry| {
            entry == "*"
                || host == *entry
                || host
                    .strip_suffix(entry.as_str())
                    .is_some_and(|rest| rest.ends_with('.'))
        });
        (!bypass).then_some(proxy)
    }
}

/// A `NO_PROXY` entry as a bare host name: lower case, without a leading
/// `*.` or `.` and without a port.
fn no_proxy_entry(entry: &str) -> String {
    let entry = entry.trim().to_ascii_lowercase();
    let entry = entry.trim_start_matches("*.").trim_start_matches('.');
    // An IPv6 address keeps its colons; `host:port` loses the port.
    let entry = match entry.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.chars().all(|c| c.is_ascii_digit()) => {
            host
        }
        _ => entry,
    };
    entry.trim_matches(['[', ']']).to_string()
}

/// The host name of `url`, without scheme, user, port, path or query.
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    if let Some(v6) = authority.strip_prefix('[') {
        return v6.split(']').next().unwrap_or(v6);
    }
    authority.split(':').next().unwrap_or(authority)
}

/// HTTP connections, kept open between requests: one set going direct and
/// one through each proxy.
pub struct Net {
    settings: ProxySettings,
    direct: ureq::Agent,
    https: Option<ureq::Agent>,
    http: Option<ureq::Agent>,
}

impl Net {
    pub fn new(settings: ProxySettings, tls: Arc<rustls::ClientConfig>) -> Self {
        let through = |proxy: Option<&String>| {
            let proxy = proxy?;
            match ureq::Proxy::new(proxy) {
                Ok(proxy) => Some(builder(&tls).proxy(proxy).build()),
                Err(error) => {
                    // The address may hold a password, so it is not logged.
                    crate::log::error(format!(
                        "The proxy setting could not be read, so Radar connects directly: {}",
                        error.kind()
                    ));
                    None
                }
            }
        };
        let https = through(settings.https.as_ref());
        let http = through(settings.http.as_ref());
        Self {
            direct: builder(&tls).build(),
            https,
            http,
            settings,
        }
    }

    /// The connections to use for `url`.
    pub fn agent_for(&self, url: &str) -> &ureq::Agent {
        let proxied = match self.settings.proxy_for(url) {
            Some(_) if url.starts_with("https://") => self.https.as_ref(),
            Some(_) => self.http.as_ref(),
            None => None,
        };
        proxied.unwrap_or(&self.direct)
    }

    /// A GET request for `url`.
    pub fn get(&self, url: &str) -> ureq::Request {
        self.agent_for(url).get(url)
    }
}

fn builder(tls: &Arc<rustls::ClientConfig>) -> ureq::AgentBuilder {
    ureq::AgentBuilder::new()
        .user_agent(concat!("radar/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        // The proxy is chosen per request above, so `NO_PROXY` is honoured.
        .try_proxy_from_env(false)
        .tls_config(tls.clone())
}

/// The connections every request shares, so connections are reused instead
/// of paying a new TCP and TLS handshake each time.
pub fn shared() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::new(ProxySettings::from_env(), tls_config(system_certificates())))
}

/// A GET request for `url` on the shared connections. Blocking once sent:
/// call it off the UI thread.
pub fn get(url: &str) -> ureq::Request {
    shared().get(url)
}

/// TLS that trusts the bundled roots and the certificates in `system`.
// ring is the provider ureq itself uses. rustls 0.23.48 marks it deprecated
// for lacking post-quantum key exchange; the alternative, aws-lc-rs, needs a
// C toolchain and CMake on every build machine.
#[allow(deprecated)]
pub fn tls_config(system: Vec<CertificateDer<'static>>) -> Arc<rustls::ClientConfig> {
    let config = rustls::ClientConfig::builder_with_provider(
        rustls::crypto::ring::default_provider().into(),
    )
    .with_safe_default_protocol_versions()
    // The ring provider supports both TLS 1.2 and 1.3.
    .expect("ring supports the default TLS versions")
    .with_root_certificates(root_store(system))
    .with_no_client_auth();
    Arc::new(config)
}

/// The roots bundled with Radar, then the system's own.
fn root_store(system: Vec<CertificateDer<'static>>) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let (_, ignored) = roots.add_parsable_certificates(system);
    if ignored > 0 {
        crate::log::error(format!(
            "{ignored} of the system's certificates could not be read and are not trusted"
        ));
    }
    roots
}

/// The certificates the system trusts: the Windows certificate store, the
/// macOS keychain, or the usual files on Linux (`SSL_CERT_FILE` and
/// `SSL_CERT_DIR` included).
fn system_certificates() -> Vec<CertificateDer<'static>> {
    let found = rustls_native_certs::load_native_certs();
    if let Some(error) = found.errors.first() {
        crate::log::error(format!(
            "Some of the system's certificates could not be loaded: {error}"
        ));
    }
    found.certs
}

/// Why a request failed, naming the kind of failure but not the address, so
/// no search text reaches a message or the log. Status errors give the
/// status.
pub fn reason(error: &ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => format!("status {code}"),
        ureq::Error::Transport(transport) => {
            // The message and the address can both hold the query; the
            // underlying cause (refused, timed out, bad certificate) cannot.
            match std::error::Error::source(error) {
                Some(cause) => format!("{}: {cause}", transport.kind()),
                None => transport.kind().to_string(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    fn settings(vars: &[(&str, &str)]) -> ProxySettings {
        ProxySettings::from_lookup(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn each_scheme_takes_its_own_proxy_and_all_proxy_fills_the_gaps() {
        let set = settings(&[
            ("HTTPS_PROXY", "http://secure.proxy:3128"),
            ("http_proxy", "http://plain.proxy:8080"),
        ]);
        assert_eq!(
            set.proxy_for("https://search.radicle.xyz/api/query?q=x"),
            Some("http://secure.proxy:3128")
        );
        assert_eq!(
            set.proxy_for("http://example.org/"),
            Some("http://plain.proxy:8080")
        );
        let all = settings(&[("ALL_PROXY", "http://all.proxy:1"), ("HTTP_PROXY", "")]);
        assert_eq!(all.proxy_for("https://a.b/"), Some("http://all.proxy:1"));
        assert_eq!(all.proxy_for("http://a.b/"), Some("http://all.proxy:1"));
        assert_eq!(settings(&[]).proxy_for("https://a.b/"), None);
    }

    #[test]
    fn no_proxy_names_hosts_and_domains_reached_directly() {
        let set = settings(&[
            ("HTTPS_PROXY", "http://proxy:3128"),
            (
                "NO_PROXY",
                "localhost, .radicle.xyz,api.github.com:443,*.internal,[::1]",
            ),
        ]);
        assert_eq!(set.proxy_for("https://localhost:8080/x"), None);
        assert_eq!(set.proxy_for("https://search.radicle.xyz/api"), None);
        assert_eq!(set.proxy_for("https://radicle.xyz/"), None);
        assert_eq!(set.proxy_for("https://API.github.com/repos"), None);
        assert_eq!(set.proxy_for("https://build.internal/"), None);
        assert_eq!(set.proxy_for("https://[::1]:8080/"), None);
        // A longer name that only ends in the same letters still goes through.
        assert!(set.proxy_for("https://notradicle.xyz/").is_some());
        assert!(set.proxy_for("https://github.com/").is_some());
        let everything = settings(&[("https_proxy", "http://p:1"), ("no_proxy", "*")]);
        assert_eq!(everything.proxy_for("https://seed.radicle.xyz/"), None);
    }

    #[test]
    fn hosts_are_read_from_whole_addresses() {
        assert_eq!(
            host("https://search.radicle.xyz/api/query?q=a"),
            "search.radicle.xyz"
        );
        assert_eq!(host("http://user:pw@seed.example:8080/x"), "seed.example");
        assert_eq!(host("https://[::1]:443/"), "::1");
        assert_eq!(host("https://seed.example?q=1"), "seed.example");
    }

    /// A proxy on this computer that records the first line of the one
    /// request it gets and answers it.
    fn local_proxy(answer: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            (&stream).write_all(answer.as_bytes()).unwrap();
            first.trim_end().to_string()
        });
        (address, handle)
    }

    #[test]
    fn sends_a_request_through_a_local_proxy() {
        let (proxy, asked) =
            local_proxy("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        let net = Net::new(settings(&[("HTTP_PROXY", &proxy)]), tls_config(Vec::new()));
        // The host doesn't exist: only the proxy can answer.
        let body = net
            .get("http://radar.invalid/api/query?q=heartwood")
            .call()
            .unwrap()
            .into_string()
            .unwrap();
        assert_eq!(body, "ok");
        assert_eq!(
            asked.join().unwrap(),
            "GET http://radar.invalid/api/query?q=heartwood HTTP/1.1"
        );
    }

    #[test]
    fn an_https_request_asks_the_proxy_for_a_tunnel() {
        let (proxy, asked) = local_proxy("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        let net = Net::new(settings(&[("HTTPS_PROXY", &proxy)]), tls_config(Vec::new()));
        let error = net
            .get("https://radar.invalid/api/query?q=heartwood")
            .call();
        assert!(error.is_err());
        assert_eq!(asked.join().unwrap(), "CONNECT radar.invalid:443 HTTP/1.1");
    }

    #[test]
    fn a_host_in_no_proxy_skips_the_proxy() {
        let set = settings(&[
            ("HTTPS_PROXY", "http://127.0.0.1:9"),
            ("NO_PROXY", "seed.example"),
        ]);
        let net = Net::new(set, tls_config(Vec::new()));
        assert!(std::ptr::eq(
            net.agent_for("https://seed.example/api"),
            &net.direct
        ));
        assert!(!std::ptr::eq(
            net.agent_for("https://other.example/api"),
            &net.direct
        ));
    }

    #[test]
    fn every_request_shares_the_same_connections() {
        assert!(std::ptr::eq(shared(), shared()));
        let net = Net::new(ProxySettings::default(), tls_config(Vec::new()));
        assert!(std::ptr::eq(
            net.agent_for("https://a.example/1"),
            net.agent_for("https://b.example/2")
        ));
    }

    #[test]
    fn system_certificates_are_trusted_as_well_as_the_bundled_ones() {
        let bundled = webpki_roots::TLS_SERVER_ROOTS.len();
        assert_eq!(root_store(Vec::new()).len(), bundled);
        let system = CertificateDer::from(include_bytes!("testdata/test-root.der").to_vec());
        let roots = root_store(vec![system]);
        assert_eq!(roots.len(), bundled + 1);
        assert!(roots.roots.iter().any(|root| {
            root.subject
                .as_ref()
                .windows(15)
                .any(|w| w == b"Radar test root")
        }));
    }

    #[test]
    fn a_failed_request_names_the_kind_of_failure_but_not_the_address() {
        // Nothing listens on a port that was just freed.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let net = Net::new(ProxySettings::default(), tls_config(Vec::new()));
        let error = net
            .get(&format!(
                "http://127.0.0.1:{port}/api/query?q=private+words"
            ))
            .call()
            .unwrap_err();
        let reason = reason(&error);
        assert!(reason.starts_with("Connection Failed"), "{reason}");
        assert!(
            !reason.contains("private") && !reason.contains("q="),
            "{reason}"
        );
    }
}
