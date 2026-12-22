use crate::adapters::bancho_service;
use crate::api::context::RequestContext;
use crate::common::error::ServiceResult;
use crate::entities::dans::{Dan, DanAttemptFlaw, FinishedDanAttempt};
use crate::entities::mode::{Gamemode, ModdedGamemode};
use crate::entities::mods::Mods;
use crate::entities::scores::Score;
use crate::repositories::dans;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::time::{Instant, sleep, timeout};
use tracing::{error, info, warn};

/// They make a course easier, or a different one.
const DISALLOWED_MODS: Mods = Mods::from_bits_retain(
    Mods::NoFail.bits() | Mods::Easy.bits() | Mods::Halftime.bits() | Mods::Random.bits(),
);

/// The last frames that the bot has to see can reach bancho-service after the score reached us, usually by a second.
const FINISHED_ATTEMPT_DEADLINE: Duration = Duration::from_secs(60);
const FINISHED_ATTEMPT_INTERVAL: Duration = Duration::from_millis(500);

/// How long the results in the game may wait for a dan.
const RESULTS_DEADLINE: Duration = Duration::from_secs(4);

/// A dan that might be earned by a score, while that is still being found out.
pub struct PendingDan(oneshot::Receiver<Dan>);

impl PendingDan {
    /// Returns the dan if it was earned and that is known soon enough to show it with the results.
    pub async fn for_results(self) -> Option<Dan> {
        timeout(RESULTS_DEADLINE, self.0).await.ok()?.ok()
    }
}

/// Gives a player the dan that their score earns, in the background. If the results in the game can't show it, the
/// bot tells them.
pub fn award(ctx: &RequestContext, score: &Score) -> PendingDan {
    let (results, pending) = oneshot::channel();
    if score.mode == ModdedGamemode::Mania {
        let task_ctx = ctx.clone();
        let score = score.clone();
        ctx.spawn(async move {
            if let Err(e) = award_now(&task_ctx, &score, results).await {
                error!(score_id = score.score_id, "Failed to award a dan: {e:?}");
            }
        });
    }
    PendingDan(pending)
}

async fn award_now(
    ctx: &RequestContext,
    score: &Score,
    results: oneshot::Sender<Dan>,
) -> ServiceResult<()> {
    let Some(dan) = dans::fetch_earnable(ctx, &score.beatmap_md5).await? else {
        return Ok(());
    };
    if !is_good_enough(&dan, score) || dans::is_cleared(ctx, score.user_id, dan.id).await? {
        return Ok(());
    }

    let finished = wait_for_finished_attempt(score).await;
    info!(
        user_id = score.user_id,
        score_id = score.score_id,
        dan_id = dan.id,
        ?finished,
        "Checked a score that is good enough for a dan"
    );
    let refusal = match finished {
        Some(FinishedDanAttempt { flaw: None, .. }) => None,
        Some(FinishedDanAttempt {
            told_player: true, ..
        }) => return Ok(()),
        Some(FinishedDanAttempt {
            flaw: Some(flaw), ..
        }) => Some(flaw),
        None => Some(DanAttemptFlaw::NotVerified),
    };
    if let Some(flaw) = refusal {
        let message = refusal_message(&dan, flaw);
        return bancho_service::send_direct_message(score.user_id, &message).await;
    }

    dans::set_clear(ctx, score.user_id, dan.id, score.score_id).await?;
    match results.send(dan) {
        Ok(()) => Ok(()),
        // The results were shown already.
        Err(dan) => {
            let message = format!("Congratulations, you earned {}!", dan.full_name());
            bancho_service::send_direct_message(score.user_id, &message).await
        }
    }
}

fn is_good_enough(dan: &Dan, score: &Score) -> bool {
    !score.mods.has_any(DISALLOWED_MODS)
        && score.mods.contains(Mods::ScoreV2) == dan.needs_score_v2
        && score.accuracy.as_percent(Gamemode::Mania, score.mods) >= f32::from(dan.min_accuracy)
}

async fn wait_for_finished_attempt(score: &Score) -> Option<FinishedDanAttempt> {
    let deadline = Instant::now() + FINISHED_ATTEMPT_DEADLINE;
    while Instant::now() < deadline {
        match bancho_service::fetch_finished_dan_attempt(score.user_id, &score.beatmap_md5).await {
            // Another score is from an attempt before this one.
            Ok(Some(finished)) if finished.total_score == score.score => return Some(finished),
            Ok(_) => {}
            Err(e) => warn!(
                score_id = score.score_id,
                "Failed to ask for a dan attempt: {e:?}"
            ),
        }
        sleep(FINISHED_ATTEMPT_INTERVAL).await;
    }
    None
}

fn refusal_message(dan: &Dan, flaw: DanAttemptFlaw) -> String {
    let dan = dan.full_name();
    match flaw {
        DanAttemptFlaw::Paused => format!(
            "Your score was good enough for {dan}, but the game was paused where the course doesn't allow it, \
            so it doesn't count. Switching to another window pauses the game too."
        ),
        DanAttemptFlaw::NotVerified => format!(
            "Your score was good enough for {dan}, but I couldn't watch all of it to check for pauses, \
            so it doesn't count. Dans have to be played outside of multiplayer, with a stable connection."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::accuracy::Accuracy;
    use crate::entities::scores::ScoreStatus;
    use chrono::DateTime;

    fn mania_score(mods: Mods, count_geki: u16, count_300: u16) -> Score {
        Score {
            score_id: 1,
            user_id: 1001,
            beatmap_md5: String::new(),
            mode: ModdedGamemode::Mania,
            score: 987_654,
            max_combo: 1000,
            perfect_combo: false,
            mods,
            accuracy: Accuracy {
                count_300,
                count_100: 0,
                count_50: 0,
                count_geki,
                count_katu: 0,
                count_miss: 20,
            },
            performance: 0.0,
            status: ScoreStatus::Best,
            score_md5: None,
            created_at: DateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn a_dan_needs_its_own_kind_of_accuracy() {
        let dan = |needs_score_v2| Dan {
            id: 1,
            ladder: "4k_ln".to_owned(),
            level: 1,
            name: "1st Dan".to_owned(),
            min_accuracy: 97,
            needs_score_v2,
        };
        for (needs_score_v2, mods, count_geki, count_300, expected) in [
            (false, Mods::None, 0, 980, true),
            (false, Mods::ScoreV2, 980, 0, false),
            (true, Mods::None, 980, 0, false),
            (true, Mods::ScoreV2, 980, 0, true),
            // Too few MAXes for 97% with ScoreV2, but 98% without it
            (true, Mods::ScoreV2, 0, 980, false),
            (true, Mods::ScoreV2 | Mods::NoFail, 980, 0, false),
        ] {
            assert_eq!(
                is_good_enough(
                    &dan(needs_score_v2),
                    &mania_score(mods, count_geki, count_300)
                ),
                expected,
                "needs ScoreV2: {needs_score_v2}, {mods:?}, {count_geki} MAX, {count_300} 300s"
            );
        }
    }

    #[test]
    fn unknown_flaws_dont_count_as_clean() {
        for (flaw, expected) in [
            ("null", None),
            ("\"paused\"", Some(DanAttemptFlaw::Paused)),
            ("\"part_not_seen\"", Some(DanAttemptFlaw::NotVerified)),
            ("\"added_later\"", Some(DanAttemptFlaw::NotVerified)),
        ] {
            let json = format!("{{\"total_score\": 5, \"flaw\": {flaw}}}");
            let finished: FinishedDanAttempt = serde_json::from_str(&json).unwrap();
            assert_eq!(finished.flaw, expected, "{flaw}");
        }
    }
}
