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
        && score.accuracy.as_percent(Gamemode::Mania) >= f32::from(dan.min_accuracy)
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
            "Your score was good enough for {dan}, but the game was paused, so it doesn't count. \
            Switching to another window pauses the game too."
        ),
        DanAttemptFlaw::NotVerified => format!(
            "Your score was good enough for {dan}, but I couldn't watch all of it to check for pauses, \
            so it doesn't count. Dans have to be played outside of multiplayer, with a stable connection."
        ),
    }
}

impl Dan {
    /// Such as "4K LN 7th Dan" and "7K Gamma Dan"
    pub fn full_name(&self) -> String {
        let ladder = self.ladder.replace('_', " ").to_uppercase();
        let name = self.name.trim_end_matches(" Dan");
        format!("{ladder} {name} Dan")
    }

    /// Dans aren't medals, but the game can show them like one.
    pub fn osu_format(&self) -> String {
        let icon_file = format!("dan-{}-{}", self.ladder.replace('_', "-"), self.level);
        let name = self.full_name();
        format!("{icon_file}+{name}+Passed the course without pausing")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dan(ladder: &str, level: u8, name: &str) -> Dan {
        Dan {
            id: 1,
            ladder: ladder.to_owned(),
            level,
            name: name.to_owned(),
            min_accuracy: 96,
        }
    }

    #[test]
    fn the_game_shows_a_dan_like_a_medal() {
        assert_eq!(
            dan("4k_ln", 7, "7th Dan").osu_format(),
            "dan-4k-ln-7+4K LN 7th Dan+Passed the course without pausing"
        );
        assert_eq!(dan("7k", 12, "Gamma").full_name(), "7K Gamma Dan");
        assert_eq!(dan("4k", 1, "Intro 1").full_name(), "4K Intro 1 Dan");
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
