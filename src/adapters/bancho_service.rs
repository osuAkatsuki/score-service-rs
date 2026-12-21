use crate::common::error::ServiceResult;
use crate::entities::dans::FinishedDanAttempt;
use crate::settings::AppSettings;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use std::time::Duration;

fn make_url(endpoint: &str) -> String {
    let settings = AppSettings::get();
    format!("{}{endpoint}", settings.bancho_service_base_url)
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(super::service_client);

#[derive(Deserialize)]
pub struct BaseSuccessData {
    pub message: String,
    pub status: u16,
}

#[derive(Serialize)]
pub struct FetchPlayerMatchDetailsArgs {
    #[serde(rename = "id")]
    pub user_id: i64,
}

#[derive(Deserialize)]
pub struct PlayerMatchDetails {
    pub match_name: String,
    pub match_id: i64,
    pub slot_id: u8,
    pub game_id: i64,
    pub team: u8,
}

#[derive(Deserialize)]
pub struct PlayerMatchDetailsResponse {
    #[serde(flatten)]
    pub base: BaseSuccessData,
    pub result: Option<PlayerMatchDetails>,
}

#[derive(Serialize)]
struct SendMessageArgs<'a> {
    #[serde(rename = "k")]
    key: &'a str,
    #[serde(rename = "to")]
    target: &'a str,
    #[serde(rename = "msg")]
    message: &'a str,
}

#[derive(Serialize)]
struct SendDirectMessageArgs<'a> {
    #[serde(rename = "k")]
    key: &'a str,
    #[serde(rename = "to")]
    user_id: i64,
    #[serde(rename = "msg")]
    message: &'a str,
}

#[derive(Serialize)]
struct FetchFinishedDanAttemptArgs<'a> {
    #[serde(rename = "k")]
    key: &'a str,
    #[serde(rename = "id")]
    user_id: i64,
    beatmap_md5: &'a str,
}

#[derive(Deserialize)]
struct FinishedDanAttemptResponse {
    result: Option<FinishedDanAttempt>,
}

#[derive(Serialize)]
struct IsOnlineArgs {
    #[serde(rename = "id")]
    user_id: i64,
}

#[derive(Deserialize)]
struct IsOnlineResponse {
    result: bool,
}

/// Sends a chat message to a channel or user on behalf of the bot
pub async fn send_message(target: &str, message: &str) -> ServiceResult<()> {
    let settings = AppSettings::get();
    let url = make_url("/api/v1/fokabotMessage");
    let args = SendMessageArgs {
        key: &settings.app_ci_key,
        target,
        message,
    };
    CLIENT
        .get(url)
        .query(&args)
        .timeout(Duration::from_secs(15))
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

/// Sends a chat message to a user on behalf of the bot, if they are online
pub async fn send_direct_message(user_id: i64, message: &str) -> ServiceResult<()> {
    let settings = AppSettings::get();
    let url = make_url("/api/v1/fokabotDirectMessage");
    let args = SendDirectMessageArgs {
        key: &settings.app_ci_key,
        user_id,
        message,
    };
    CLIENT
        .get(url)
        .query(&args)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

/// Returns the last time that the bot saw a player reach the end of a dan course, if that was a few minutes ago
pub async fn fetch_finished_dan_attempt(
    user_id: i64,
    beatmap_md5: &str,
) -> ServiceResult<Option<FinishedDanAttempt>> {
    let settings = AppSettings::get();
    let url = make_url("/api/v1/finishedDanAttempt");
    let args = FetchFinishedDanAttemptArgs {
        key: &settings.app_ci_key,
        user_id,
        beatmap_md5,
    };
    let response: FinishedDanAttemptResponse = CLIENT
        .get(url)
        .query(&args)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(response.result)
}

/// Bancho keeps track of the sessions of every user that is logged into the game
pub async fn is_online(user_id: i64) -> ServiceResult<bool> {
    let url = make_url("/api/v1/isOnline");
    let response: IsOnlineResponse = CLIENT
        .get(url)
        .query(&IsOnlineArgs { user_id })
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(response.result)
}

pub async fn fetch_player_match_details(user_id: i64) -> ServiceResult<Option<PlayerMatchDetails>> {
    let url = make_url("/api/v1/playerMatchDetails");
    let response = CLIENT
        .get(url)
        .query(&FetchPlayerMatchDetailsArgs { user_id })
        .send()
        .await?;
    let response: PlayerMatchDetailsResponse = response.json().await?;
    Ok(response.result)
}
