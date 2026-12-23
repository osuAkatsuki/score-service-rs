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

#[derive(Deserialize, Clone)]
pub struct PerformanceResult {
    pub max_combo: i32,
    pub stars: f32,
    pub pp: f32,
    pub ar: f32,
    pub od: f32,
    /// The total scores the play can really have, since osu! sends them wrapped to 32 bits.
    /// Only known for vanilla osu!standard plays.
    pub possible_total_scores: Option<Vec<i64>>,
}

impl PerformanceResult {
    /// The play's real total score, or the one osu! sent when it can't be told.
    pub fn total_score(&self, sent: i64) -> i64 {
        match self.possible_total_scores.as_deref() {
            Some([real]) => *real,
            _ => sent,
        }
    }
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
    let mut results = calculate_many(&[args]).await?;
    Ok(results.remove(0))
}

#[cfg(test)]
mod tests {
    use super::{PerformanceRequest, PerformanceResult, SubmittedHits};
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

    #[test]
    fn plays_get_their_real_total_score_when_there_is_only_one() {
        let total_score = |possible_total_scores: serde_json::Value| {
            let result: PerformanceResult = serde_json::from_value(json!({
                "max_combo": 1, "stars": 1.0, "pp": 1.0, "ar": 9.0, "od": 8.0,
                "possible_total_scores": possible_total_scores,
            }))
            .unwrap();
            result.total_score(-1_883_561_163)
        };

        assert_eq!(total_score(json!([2_411_406_133_i64])), 2_411_406_133);
        assert_eq!(total_score(json!([])), -1_883_561_163);
        assert_eq!(total_score(json!([1, 2])), -1_883_561_163);
        assert_eq!(total_score(json!(null)), -1_883_561_163);
    }
}
