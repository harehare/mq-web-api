use crate::query_cache::QueryCacheConfig;
use crate::rate_limiter::RateLimitConfig;
use std::{env, fmt, str::FromStr, time::Duration};

/// Server configuration.
#[derive(Debug, Clone)]
pub struct Config {
    /// Bind address.
    pub host: String,
    /// Listening port.
    pub port: u16,
    /// Tracing filter directive.
    pub log_level: String,
    /// Log output format.
    pub log_format: LogFormat,
    /// Allowed CORS origins.
    pub cors_origins: Vec<String>,
    /// Request rate limiting settings.
    pub rate_limit: RateLimitConfig,
    /// Export traces over OTLP. Set when an OTLP endpoint variable is present;
    /// the exporter reads the endpoint and headers from the environment itself.
    /// Requires the `otel` feature.
    pub otel_enabled: bool,
    /// Transport used by the OTLP exporter.
    pub otel_protocol: OtelProtocol,
    /// Service name reported to the OpenTelemetry collector.
    pub otel_service_name: String,
    /// Maximum duration a single query evaluation may run before it's aborted.
    pub query_timeout: Duration,
    /// Short-lived cache for repeated `{query, input, input_format, args}` combinations.
    pub query_cache: QueryCacheConfig,
    /// API key authentication settings.
    pub auth: AuthConfig,
    /// Maximum accepted size of an HTTP request body, in bytes. Requests whose
    /// `Content-Length` (or actual streamed size) exceeds this are rejected with
    /// `413 Payload Too Large` before a handler runs.
    pub max_request_body_size: usize,
    /// Maximum duration allowed to process a single HTTP request end-to-end
    /// (routing, auth, rate limiting, handler, response). Distinct from
    /// `query_timeout`, which only bounds query evaluation itself; a request
    /// that exceeds this is aborted with `408 Request Timeout`.
    pub request_timeout: Duration,
    /// Number of reverse proxies in front of the server that append to
    /// `X-Forwarded-For`. The client IP is read that many entries from the right
    /// of the header; `0` ignores forwarding headers and uses the TCP peer.
    pub trusted_proxy_count: usize,
    /// Maximum number of queries evaluated at the same time. Further queries
    /// wait up to `query_timeout` for a slot, then get `503 Service Unavailable`.
    pub max_concurrent_queries: usize,
    /// Wall-clock budget of one `POST /api/v1/batch` request. Documents still
    /// pending when it runs out are reported as failed.
    pub batch_timeout: Duration,
    /// Serve `GET /metrics` in the Prometheus text format.
    pub metrics_enabled: bool,
    /// Time between a shutdown signal and the listener closing, during which
    /// `/ready` already answers 503 so load balancers can drain the instance.
    pub shutdown_drain: Duration,
    /// Maximum time to wait for in-flight requests after the listener closed.
    pub shutdown_timeout: Duration,
}

/// OTLP transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtelProtocol {
    /// gRPC, as accepted by collectors on port 4317.
    Grpc,
    /// Protobuf over HTTP, as accepted by Sentry and collectors on port 4318.
    HttpProtobuf,
}

impl FromStr for OtelProtocol {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        // Case-insensitive like the SDK, which reads the same variables when the
        // exporter is built and fails if it disagrees with the chosen transport.
        if value.eq_ignore_ascii_case("grpc") {
            Ok(Self::Grpc)
        } else if value.eq_ignore_ascii_case("http/protobuf") {
            Ok(Self::HttpProtobuf)
        } else {
            Err(())
        }
    }
}

/// API key authentication settings.
#[derive(Clone, Default)]
pub struct AuthConfig {
    /// Whether requests must present an API key.
    pub enabled: bool,
    /// Raw API keys, each granted all scopes.
    pub keys: Vec<String>,
    /// Path to a JSON file defining keys with scopes and limits. Takes precedence over `keys`.
    pub keys_file: Option<String>,
}

// Hand-written so `{:?}` of the config never prints the raw API keys.
impl fmt::Debug for AuthConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthConfig")
            .field("enabled", &self.enabled)
            .field("keys", &format_args!("[{} redacted]", self.keys.len()))
            .field("keys_file", &self.keys_file)
            .finish()
    }
}

/// Log output format.
#[derive(Debug, Clone)]
pub enum LogFormat {
    /// Human-readable lines.
    Text,
    /// One JSON object per event.
    Json,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".to_string(),
            port: 8080,
            log_level: "mq_web_api=debug,tower_http=debug,opentelemetry=warn".to_string(),
            log_format: LogFormat::Json,
            cors_origins: vec!["*".to_string()],
            rate_limit: RateLimitConfig::default(),
            otel_enabled: false,
            otel_protocol: OtelProtocol::Grpc,
            otel_service_name: "mq-web-api".to_string(),
            query_timeout: Duration::from_secs(10),
            query_cache: QueryCacheConfig::default(),
            auth: AuthConfig::default(),
            max_request_body_size: 10 * 1024 * 1024,
            request_timeout: Duration::from_secs(30),
            trusted_proxy_count: 1,
            max_concurrent_queries: std::thread::available_parallelism().map_or(4, |n| n.get() * 2),
            batch_timeout: Duration::from_secs(20),
            metrics_enabled: false,
            shutdown_drain: Duration::ZERO,
            shutdown_timeout: Duration::from_secs(30),
        }
    }
}

/// Overwrites `target` with the parsed value of `name`, warning and keeping
/// the current value when it's set but unparsable.
fn env_override<T: FromStr + fmt::Debug>(name: &str, target: &mut T) {
    if let Ok(raw) = env::var(name) {
        match raw.parse::<T>() {
            Ok(value) => *target = value,
            Err(_) => eprintln!(
                "Warning: Invalid {} value '{}', using default {:?}",
                name, raw, target
            ),
        }
    }
}

/// Like [`env_override`], for whole-second [`Duration`]s.
fn env_override_seconds(name: &str, target: &mut Duration) {
    let mut seconds = target.as_secs();
    env_override(name, &mut seconds);
    *target = Duration::from_secs(seconds);
}

impl Config {
    /// Builds the configuration from environment variables, falling back to defaults.
    pub fn from_env() -> Self {
        let mut config = Self::default();

        if let Ok(host) = env::var("HOST") {
            config.host = host;
        }

        if let Ok(port_str) = env::var("PORT") {
            if let Ok(port) = port_str.parse::<u16>() {
                config.port = port;
            } else {
                eprintln!(
                    "Warning: Invalid PORT value '{}', using default {}",
                    port_str, config.port
                );
            }
        }

        if let Ok(log_level) = env::var("RUST_LOG") {
            config.log_level = log_level;
        }

        if let Ok(log_format) = env::var("LOG_FORMAT") {
            config.log_format = match log_format.to_lowercase().as_str() {
                "text" | "plain" => LogFormat::Text,
                "json" => LogFormat::Json,
                _ => {
                    eprintln!(
                        "Warning: Invalid MQ_LOG_FORMAT value '{}', using default JSON",
                        log_format
                    );
                    LogFormat::Json
                }
            };
        }

        if let Ok(cors_origins) = env::var("CORS_ORIGINS") {
            config.cors_origins = cors_origins
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }

        // Rate limiting configuration
        if let Ok(requests_str) = env::var("RATE_LIMIT_REQUESTS_PER_WINDOW") {
            if let Ok(requests) = requests_str.parse::<i64>() {
                config.rate_limit.requests_per_window = requests;
            } else {
                eprintln!(
                    "Warning: Invalid RATE_LIMIT_REQUESTS_PER_WINDOW value '{}', using default {}",
                    requests_str, config.rate_limit.requests_per_window
                );
            }
        }

        if let Ok(window_str) = env::var("RATE_LIMIT_WINDOW_SIZE_SECONDS") {
            if let Ok(window) = window_str.parse::<i64>() {
                config.rate_limit.window_size_seconds = window;
            } else {
                eprintln!(
                    "Warning: Invalid RATE_LIMIT_WINDOW_SIZE_SECONDS value '{}', using default {}",
                    window_str, config.rate_limit.window_size_seconds
                );
            }
        }

        if let Ok(cleanup_str) = env::var("RATE_LIMIT_CLEANUP_INTERVAL_SECONDS") {
            if let Ok(cleanup) = cleanup_str.parse::<i64>() {
                config.rate_limit.cleanup_interval_seconds = cleanup;
            } else {
                eprintln!(
                    "Warning: Invalid RATE_LIMIT_CLEANUP_INTERVAL_SECONDS value '{}', using default {}",
                    cleanup_str, config.rate_limit.cleanup_interval_seconds
                );
            }
        }

        config.otel_enabled = [
            "OTEL_EXPORTER_OTLP_ENDPOINT",
            "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
        ]
        .iter()
        .any(|name| env::var(name).is_ok_and(|value| !value.is_empty()));

        // The signal-specific variable wins over the general one.
        env_override("OTEL_EXPORTER_OTLP_PROTOCOL", &mut config.otel_protocol);
        env_override(
            "OTEL_EXPORTER_OTLP_TRACES_PROTOCOL",
            &mut config.otel_protocol,
        );

        if let Ok(service_name) = env::var("OTEL_SERVICE_NAME")
            && !service_name.is_empty()
        {
            config.otel_service_name = service_name;
        }

        if let Ok(timeout_str) = env::var("QUERY_TIMEOUT_SECONDS") {
            if let Ok(timeout) = timeout_str.parse::<u64>() {
                config.query_timeout = Duration::from_secs(timeout);
            } else {
                eprintln!(
                    "Warning: Invalid QUERY_TIMEOUT_SECONDS value '{}', using default {:?}",
                    timeout_str, config.query_timeout
                );
            }
        }

        if let Ok(enabled_str) = env::var("QUERY_CACHE_ENABLED") {
            match enabled_str.parse::<bool>() {
                Ok(enabled) => config.query_cache.enabled = enabled,
                Err(_) => eprintln!(
                    "Warning: Invalid QUERY_CACHE_ENABLED value '{}', using default {}",
                    enabled_str, config.query_cache.enabled
                ),
            }
        }

        if let Ok(ttl_str) = env::var("QUERY_CACHE_TTL_SECONDS") {
            if let Ok(ttl) = ttl_str.parse::<u64>() {
                config.query_cache.ttl = Duration::from_secs(ttl);
            } else {
                eprintln!(
                    "Warning: Invalid QUERY_CACHE_TTL_SECONDS value '{}', using default {:?}",
                    ttl_str, config.query_cache.ttl
                );
            }
        }

        if let Ok(max_entries_str) = env::var("QUERY_CACHE_MAX_ENTRIES") {
            if let Ok(max_entries) = max_entries_str.parse::<usize>() {
                config.query_cache.max_entries = max_entries;
            } else {
                eprintln!(
                    "Warning: Invalid QUERY_CACHE_MAX_ENTRIES value '{}', using default {}",
                    max_entries_str, config.query_cache.max_entries
                );
            }
        }

        if let Ok(max_entry_bytes_str) = env::var("QUERY_CACHE_MAX_ENTRY_BYTES") {
            if let Ok(max_entry_bytes) = max_entry_bytes_str.parse::<usize>() {
                config.query_cache.max_entry_bytes = max_entry_bytes;
            } else {
                eprintln!(
                    "Warning: Invalid QUERY_CACHE_MAX_ENTRY_BYTES value '{}', using default {}",
                    max_entry_bytes_str, config.query_cache.max_entry_bytes
                );
            }
        }

        if let Ok(max_total_bytes_str) = env::var("QUERY_CACHE_MAX_TOTAL_BYTES") {
            if let Ok(max_total_bytes) = max_total_bytes_str.parse::<usize>() {
                config.query_cache.max_total_bytes = max_total_bytes;
            } else {
                eprintln!(
                    "Warning: Invalid QUERY_CACHE_MAX_TOTAL_BYTES value '{}', using default {}",
                    max_total_bytes_str, config.query_cache.max_total_bytes
                );
            }
        }

        if let Ok(enabled_str) = env::var("AUTH_ENABLED") {
            match enabled_str.parse::<bool>() {
                Ok(enabled) => config.auth.enabled = enabled,
                Err(_) => eprintln!(
                    "Warning: Invalid AUTH_ENABLED value '{}', using default {}",
                    enabled_str, config.auth.enabled
                ),
            }
        }

        if let Ok(keys) = env::var("API_KEYS") {
            config.auth.keys = keys
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }

        if let Ok(keys_file) = env::var("API_KEYS_FILE")
            && !keys_file.is_empty()
        {
            config.auth.keys_file = Some(keys_file);
        }

        if let Ok(size_str) = env::var("MAX_REQUEST_BODY_SIZE") {
            if let Ok(size) = size_str.parse::<usize>() {
                config.max_request_body_size = size;
            } else {
                eprintln!(
                    "Warning: Invalid MAX_REQUEST_BODY_SIZE value '{}', using default {}",
                    size_str, config.max_request_body_size
                );
            }
        }

        if let Ok(timeout_str) = env::var("REQUEST_TIMEOUT_SECONDS") {
            if let Ok(timeout) = timeout_str.parse::<u64>() {
                config.request_timeout = Duration::from_secs(timeout);
            } else {
                eprintln!(
                    "Warning: Invalid REQUEST_TIMEOUT_SECONDS value '{}', using default {:?}",
                    timeout_str, config.request_timeout
                );
            }
        }

        env_override("TRUSTED_PROXY_COUNT", &mut config.trusted_proxy_count);
        env_override("MAX_CONCURRENT_QUERIES", &mut config.max_concurrent_queries);
        config.max_concurrent_queries = config.max_concurrent_queries.max(1);
        env_override_seconds("BATCH_TIMEOUT_SECONDS", &mut config.batch_timeout);
        env_override("METRICS_ENABLED", &mut config.metrics_enabled);
        env_override_seconds("SHUTDOWN_DRAIN_SECONDS", &mut config.shutdown_drain);
        env_override_seconds("SHUTDOWN_TIMEOUT_SECONDS", &mut config.shutdown_timeout);

        config
    }

    /// Returns `host:port`.
    pub fn bind_address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Returns the base HTTP(S) URL of the server.
    pub fn server_url(&self) -> String {
        if self.port == 80 {
            format!("http://{}", self.host)
        } else if self.port == 443 {
            format!("https://{}", self.host)
        } else {
            format!("http://{}:{}", self.host, self.port)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn test_bind_address() {
        let config = Config {
            host: "localhost".to_string(),
            port: 3000,
            ..Default::default()
        };
        assert_eq!(config.bind_address(), "localhost:3000");
    }

    #[test]
    fn test_server_url() {
        let config = Config {
            host: "example.com".to_string(),
            port: 8080,
            ..Default::default()
        };
        assert_eq!(config.server_url(), "http://example.com:8080");

        let config_80 = Config {
            host: "example.com".to_string(),
            port: 80,
            ..Default::default()
        };
        assert_eq!(config_80.server_url(), "http://example.com");

        let config_443 = Config {
            host: "example.com".to_string(),
            port: 443,
            ..Default::default()
        };
        assert_eq!(config_443.server_url(), "https://example.com");
    }

    #[test]
    fn test_debug_output_redacts_api_keys() {
        let config = Config {
            auth: AuthConfig {
                enabled: true,
                keys: vec!["sk_live_super_secret".to_string()],
                keys_file: None,
            },
            ..Default::default()
        };
        let debug = format!("{:?}", config);
        assert!(!debug.contains("sk_live_super_secret"), "{debug}");
        assert!(debug.contains("1 redacted"), "{debug}");
    }

    #[rstest]
    #[case("grpc", Ok(OtelProtocol::Grpc))]
    #[case("GRPC", Ok(OtelProtocol::Grpc))]
    #[case("gRPC", Ok(OtelProtocol::Grpc))]
    #[case("http/protobuf", Ok(OtelProtocol::HttpProtobuf))]
    #[case("HTTP/PROTOBUF", Ok(OtelProtocol::HttpProtobuf))]
    #[case("Http/Protobuf", Ok(OtelProtocol::HttpProtobuf))]
    #[case("http/json", Err(()))]
    #[case("", Err(()))]
    fn test_otel_protocol_from_str(
        #[case] value: &str,
        #[case] expected: Result<OtelProtocol, ()>,
    ) {
        assert_eq!(value.parse::<OtelProtocol>(), expected);
    }

    #[test]
    fn test_default_request_limits() {
        let config = Config::default();
        assert_eq!(config.max_request_body_size, 10 * 1024 * 1024);
        assert_eq!(config.request_timeout, Duration::from_secs(30));
    }
}
