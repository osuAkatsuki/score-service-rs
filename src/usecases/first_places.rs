use crate::adapters::bancho_service;
use crate::api::context::RequestContext;
use crate::common::error::ServiceResult;
use crate::common::website;
use crate::entities::mode::{GamemodeMod, ModdedGamemode};
use crate::entities::mods::Mods;
use crate::entities::scores::Score;
use crate::models::beatmaps::Beatmap;
use crate::models::privileges::Privileges;
use crate::models::users::User;
use crate::repositories::{first_places, users};

/// The chat channel first places are announced in
const ANNOUNCEMENT_CHANNEL: &str = "#announce";

/// The player whose first place a new score took
pub struct PreviousFirstPlace {
    pub user_id: i64,
    pub username: String,
}

/// Makes the score the first place on the beatmap, and returns whose first place it took,
/// unless it was the player's own or that player is restricted.
pub async fn handle_first_place(
    ctx: &RequestContext,
    beatmap_md5: &str,
    mode: ModdedGamemode,
    score_id: i64,
    user_id: i64,
) -> ServiceResult<Option<PreviousFirstPlace>> {
    let previous_user_id = first_places::fetch_holder(ctx, beatmap_md5, mode).await?;
    first_places::replace_first_place(ctx, beatmap_md5, mode, score_id, user_id).await?;
    let Some(previous_user_id) = previous_user_id.filter(|&id| id != user_id) else {
        return Ok(None);
    };
    let previous = users::fetch_username_and_privileges(ctx, previous_user_id).await?;
    Ok(previous.and_then(|(username, privileges)| {
        publicly_named(
            previous_user_id,
            username,
            Privileges::from_bits_retain(privileges),
        )
    }))
}

/// Restricted players stay out of public announcements
fn publicly_named(
    user_id: i64,
    username: String,
    privileges: Privileges,
) -> Option<PreviousFirstPlace> {
    privileges
        .is_publicly_visible()
        .then_some(PreviousFirstPlace { user_id, username })
}

/// Builds the chat message that announces the score as the new first place on the beatmap
pub fn announcement(user: &User, beatmap: &Beatmap, score: &Score) -> String {
    format_announcement(
        score.mode.mode_mod(),
        &website::get_profile_link(user.user_id),
        &user.username,
        &beatmap.url(),
        &beatmap.song_name,
        score.mods,
        score.performance,
    )
}

fn format_announcement(
    mode_mod: GamemodeMod,
    user_url: &str,
    username: &str,
    beatmap_url: &str,
    song_name: &str,
    mods: Mods,
    performance: f32,
) -> String {
    let mode_mod = match mode_mod {
        GamemodeMod::Vanilla => "VN",
        GamemodeMod::Relax => "RX",
        GamemodeMod::Autopilot => "AP",
    };
    let mods = match mods.is_empty() {
        true => "+NM".to_owned(),
        false => mods.to_string(),
    };
    format!(
        "[{mode_mod}] User [{user_url} {username}] has submitted a #1 place \
        on [{beatmap_url} {song_name}] {mods} ({performance:.2}pp)"
    )
}

/// Adds whose first place the score took to its announcement
pub fn with_previous_first_place(announcement: String, previous: &PreviousFirstPlace) -> String {
    format_with_previous_first_place(
        announcement,
        &website::get_profile_link(previous.user_id),
        &previous.username,
    )
}

fn format_with_previous_first_place(
    announcement: String,
    previous_user_url: &str,
    previous_username: &str,
) -> String {
    format!("{announcement} (Previous #1: [{previous_user_url} {previous_username}])")
}

pub async fn announce(announcement: &str) -> ServiceResult<()> {
    bancho_service::send_message(ANNOUNCEMENT_CHANNEL, announcement).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announces_the_player_beatmap_mods_and_performance() {
        let announcement = format_announcement(
            GamemodeMod::Relax,
            "https://akatsuki.gg/u/1001",
            "cmyui",
            "https://osu.akatsuki.gg/beatmaps/75",
            "Kenji Ninuma - DISCO PRINCE [Normal]",
            Mods::Hidden | Mods::Relax,
            727.277,
        );
        assert_eq!(
            announcement,
            "[RX] User [https://akatsuki.gg/u/1001 cmyui] has submitted a #1 place on \
            [https://osu.akatsuki.gg/beatmaps/75 Kenji Ninuma - DISCO PRINCE [Normal]] +HDRX (727.28pp)"
        );
    }

    #[test]
    fn announces_plays_without_mods_as_nomod() {
        let announcement = format_announcement(
            GamemodeMod::Vanilla,
            "https://akatsuki.gg/u/1001",
            "cmyui",
            "https://osu.akatsuki.gg/beatmaps/75",
            "song",
            Mods::None,
            100.0,
        );
        assert!(announcement.starts_with("[VN] User"));
        assert!(announcement.ends_with("song] +NM (100.00pp)"));
    }

    #[test]
    fn names_a_publicly_visible_previous_holder() {
        let previous = publicly_named(1000, "peppy".to_owned(), Privileges::PubliclyVisible);
        assert_eq!(
            previous.map(|previous| previous.username).as_deref(),
            Some("peppy")
        );
    }

    #[test]
    fn keeps_a_restricted_previous_holder_out_of_the_announcement() {
        assert!(publicly_named(1000, "cheater".to_owned(), Privileges::empty()).is_none());
    }

    #[test]
    fn names_the_player_whose_first_place_was_taken() {
        let announcement = format_with_previous_first_place(
            "[RX] User [https://akatsuki.gg/u/1001 cmyui] has submitted a #1 place on \
            [https://osu.akatsuki.gg/beatmaps/75 song] +HDRX (727.28pp)"
                .to_owned(),
            "https://akatsuki.gg/u/1000",
            "peppy",
        );
        assert_eq!(
            announcement,
            "[RX] User [https://akatsuki.gg/u/1001 cmyui] has submitted a #1 place on \
            [https://osu.akatsuki.gg/beatmaps/75 song] +HDRX (727.28pp) \
            (Previous #1: [https://akatsuki.gg/u/1000 peppy])"
        );
    }
}
