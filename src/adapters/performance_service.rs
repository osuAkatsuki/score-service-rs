use crate::common::error::{AppError, ServiceResult};
use crate::settings::AppSettings;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

fn make_url(endpoint: &str) -> String {
    let settings = AppSettings::get();
    format!("{}{endpoint}", settings.performance_service_base_url)
}

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(super::service_client);

#[derive(Serialize)]
pub struct PerformanceRequest<'a> {
    pub beatmap_id: i32,
    pub beatmap_md5: &'a str,
    pub mode: i32,
    pub mods: u32,
    pub max_combo: i32,
    pub accuracy: f32,
    pub miss_count: i32,
    /// Present for a submitted play, absent for a play imagined at some accuracy
    #[serde(flatten)]
    pub hits: Option<SubmittedHits>,
}

/// A submitted play's own hit counts and osu!stable total score
#[derive(Serialize)]
pub struct SubmittedHits {
    pub count_300: i32,
    pub count_100: i32,
    pub count_50: i32,
    pub count_geki: i32,
    pub count_katu: i32,
    pub total_score: i64,
}

#[derive(Deserialize, Copy, Clone)]
pub struct PerformanceResult {
    pub max_combo: i32,
    pub stars: f32,
    pub pp: f32,
    pub ar: f32,
    pub od: f32,
    /// The play's real total score, since osu! sends it wrapped to 32 bits.
    /// Only known when the request had the play's own hits.
    pub total_score: Option<i64>,
}

/// Calculates the performance of multiple scores at once.
/// The results are in the order of the requested scores.
pub async fn calculate_many(
    args: &[PerformanceRequest<'_>],
) -> ServiceResult<Vec<PerformanceResult>> {
    let url = make_url("/api/v1/calculate");
    let response = CLIENT.post(url).json(args).send().await?;
    if response.status() != StatusCode::OK {
        return Err(AppError::PerformanceFailedCalculating);
    }

    let results: Vec<PerformanceResult> = response.json().await?;
    match results.len() == args.len() {
        true => Ok(results),
        false => Err(AppError::PerformanceFailedCalculating),
    }
}

pub async fn calculate(args: PerformanceRequest<'_>) -> ServiceResult<PerformanceResult> {
    let results = calculate_many(&[args]).await?;
    Ok(results[0])
}

#[cfg(test)]
mod tests {
    use super::{PerformanceRequest, SubmittedHits};
    use serde_json::json;

    fn request(hits: Option<SubmittedHits>) -> serde_json::Value {
        serde_json::to_value(PerformanceRequest {
            beatmap_id: 1,
            beatmap_md5: "md5",
            mode: 3,
            mods: 1 << 15,
            max_combo: 500,
            accuracy: 98.5,
            miss_count: 2,
            hits,
        })
        .unwrap()
    }

    #[test]
    fn submitted_play_sends_its_accuracy_hit_counts_and_total_score() {
        let hits = SubmittedHits {
            count_300: 400,
            count_100: 20,
            count_50: 3,
            count_geki: 350,
            count_katu: 15,
            total_score: 1_234_567,
        };

        assert_eq!(
            request(Some(hits)),
            json!({
                "beatmap_id": 1, "beatmap_md5": "md5", "mode": 3, "mods": 32768, "max_combo": 500,
                "accuracy": 98.5, "miss_count": 2,
                "count_300": 400, "count_100": 20, "count_50": 3, "count_geki": 350, "count_katu": 15,
                "total_score": 1_234_567,
            })
        );
    }

    #[test]
    fn imagined_play_sends_only_its_accuracy() {
        assert_eq!(
            request(None),
            json!({
                "beatmap_id": 1, "beatmap_md5": "md5", "mode": 3, "mods": 32768, "max_combo": 500,
                "accuracy": 98.5, "miss_count": 2,
            })
        );
    }
}
