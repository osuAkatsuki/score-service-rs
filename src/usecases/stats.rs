use crate::api::context::RequestContext;
use crate::common::error::ServiceResult;
use crate::entities::mode::ModdedGamemode;
use crate::entities::stats::{Stats, UpdateStats};
use crate::repositories::{scores, stats};

pub async fn fetch_one(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
) -> ServiceResult<Stats> {
    let stats = stats::fetch_one(ctx, user_id, mode).await?;
    Ok(stats)
}

pub async fn update(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
    update: &UpdateStats,
) -> ServiceResult<()> {
    stats::update(ctx, user_id, mode, update).await?;
    stats::publish_update_event(ctx, user_id).await?;
    Ok(())
}

pub async fn increment_replays_watched(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
) -> ServiceResult<()> {
    stats::increment_replays_watched(ctx, user_id, mode).await?;
    Ok(())
}

pub async fn fetch_global_rank(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
) -> ServiceResult<Option<usize>> {
    let rank = stats::fetch_global_rank(ctx, user_id, mode).await?;
    Ok(rank)
}

pub async fn update_rank(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
    user_country: &str,
    performance: u32,
) -> ServiceResult<Option<usize>> {
    let updated_rank = stats::update_rank(ctx, user_id, mode, user_country, performance).await?;
    Ok(updated_rank)
}

/// Recalculates the users' weighted stats (e.g. pp, accuracy), from all plays or from those on
/// beatmaps with this many keys
pub async fn recalculate_weighted(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
    key_count: Option<u8>,
) -> ServiceResult<(u32, f64)> {
    let (top_plays, bonus_pp) = tokio::try_join!(
        async { Ok(scores::fetch_user_top_plays(ctx, user_id, mode, key_count).await?) },
        calculate_bonus_pp(ctx, user_id, mode, key_count),
    )?;
    if top_plays.is_empty() {
        return Ok((0, 100.0));
    }

    let top_plays: Vec<_> = top_plays
        .iter()
        .map(|score| {
            let accuracy = score
                .accuracy
                .as_percent(score.mode.as_gamemode(), score.mods);
            (score.performance as f64, accuracy as f64)
        })
        .collect();
    let (weighted_pp, weighted_acc) = weigh_top_plays(&top_plays);

    let total_pp = (weighted_pp + bonus_pp).round() as u32;
    Ok((total_pp, weighted_acc))
}

/// Recalculates the user's pp and accuracy on mania beatmaps with this many keys
pub async fn update_mania_key_stats(
    ctx: &RequestContext,
    user_id: i64,
    key_count: u8,
) -> ServiceResult<()> {
    let (pp, avg_accuracy) =
        recalculate_weighted(ctx, user_id, ModdedGamemode::Mania, Some(key_count)).await?;
    stats::save_mania_key_stats(ctx, user_id, key_count, pp, avg_accuracy).await?;
    Ok(())
}

/// Only moves the time of users who already have stats for this key count
pub async fn update_mania_key_latest_pp_awarded(
    ctx: &RequestContext,
    user_id: i64,
    key_count: u8,
) -> ServiceResult<()> {
    stats::update_mania_key_latest_pp_awarded(ctx, user_id, key_count).await?;
    Ok(())
}

/// Weighs the performance and accuracy of scores that are sorted by their performance.
/// Every score is worth 5% less than the one before it.
fn weigh_top_plays(top_plays: &[(f64, f64)]) -> (f64, f64) {
    let mut weighted_pp = 0.0;
    let mut weighted_acc = 0.0;
    for (i, (performance, accuracy)) in top_plays.iter().enumerate() {
        let weighting = 0.95f64.powi(i as _);
        weighted_pp += performance * weighting;
        weighted_acc += accuracy * weighting;
    }

    // Normalizes the accuracy, as the weights of less than 100 scores do not add up to 20
    let total_weight = 20.0 * (1.0 - 0.95f64.powi(top_plays.len() as _));
    (weighted_pp, weighted_acc / total_weight)
}

/// Bonus pp grows by less than 0.0001 in total past this many ranked scores
/// (416.6667 * 0.995^3500 is about 0.00001), so counting further only makes
/// the count slower for players with very many scores.
const BONUS_PP_RANKED_SCORES_LIMIT: i64 = 3500;

pub async fn calculate_bonus_pp(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
    key_count: Option<u8>,
) -> ServiceResult<f64> {
    let ranked_scores_count = scores::fetch_user_ranked_scores_count(
        ctx,
        user_id,
        mode,
        key_count,
        BONUS_PP_RANKED_SCORES_LIMIT,
    )
    .await?;
    Ok(bonus_pp(ranked_scores_count))
}

fn bonus_pp(ranked_scores_count: i64) -> f64 {
    416.6667 * (1.0 - 0.995f64.powi(ranked_scores_count as _))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_score_is_worth_all_of_its_performance_and_accuracy() {
        let (pp, accuracy) = weigh_top_plays(&[(250.0, 97.5)]);
        assert!((pp - 250.0).abs() < 1e-9);
        assert!((accuracy - 97.5).abs() < 1e-9);
    }

    #[test]
    fn scores_are_worth_less_the_further_down_they_are() {
        let (pp, accuracy) = weigh_top_plays(&[(300.0, 100.0), (200.0, 90.0), (100.0, 80.0)]);
        assert!((pp - (300.0 + 190.0 + 90.25)).abs() < 1e-9);
        // (100 + 85.5 + 72.2) / (1 + 0.95 + 0.9025)
        assert!((accuracy - 90.341805).abs() < 1e-5);
    }

    #[test]
    fn counting_ranked_scores_up_to_the_limit_gives_all_of_the_bonus_pp() {
        let bonus_pp_at_limit = bonus_pp(BONUS_PP_RANKED_SCORES_LIMIT);
        assert!((bonus_pp(159_000) - bonus_pp_at_limit).abs() < 1e-4);
    }
}
