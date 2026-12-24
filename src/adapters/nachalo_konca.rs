use crate::settings::AppSettings;
use axum::body::Bytes;
use serde::Deserialize;
use std::sync::LazyLock;
use std::time::Duration;

/// The player waits for this in the results screen, and it takes some milliseconds.
const TIMEOUT: Duration = Duration::from_secs(2);

/// It is asked so rarely that every request opens a connection of its own.
static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .pool_max_idle_per_host(0)
        .build()
        .expect("Failed to build the HTTP client")
});

#[derive(Deserialize)]
struct TouchCheck {
    is_touch: bool,
}

/// Whether a replay, as the client submits it, looks like it was made on a touchscreen.
/// None if nachalo-konca is not set up.
pub async fn is_touch(replay: Bytes) -> anyhow::Result<Option<bool>> {
    let Some(base_url) = &AppSettings::get().nachalo_konca_base_url else {
        return Ok(None);
    };
    let check: TouchCheck = CLIENT
        .post(format!("{base_url}/api/v1/touch"))
        .body(replay)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(Some(check.is_touch))
}
