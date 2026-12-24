pub mod bancho_service;
pub mod beatmaps_service;
pub mod discord;
pub mod nachalo_konca;
pub mod performance_service;
pub mod s3;

use std::time::Duration;

/// How long another service gets to answer, unless a request asks for more time
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a connection to one of our services stays open without requests. Each of them keeps idle connections for
/// longer, so this side always closes first, and a request never goes out on a connection that the service is closing.
const SERVICE_IDLE_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// A client that gives up on a service that does not answer, instead of waiting on it forever
fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(DEFAULT_TIMEOUT)
        .build()
        .expect("Failed to build the HTTP client")
}

/// Like `http_client`, for one of our own services: it keeps idle connections much longer than reqwest's 90 seconds,
/// so that the requests after a quiet minute don't each open a new one
fn service_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(DEFAULT_TIMEOUT)
        .pool_idle_timeout(SERVICE_IDLE_TIMEOUT)
        .build()
        .expect("Failed to build the HTTP client")
}
