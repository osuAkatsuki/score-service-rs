use crate::adapters::nachalo_konca;
use crate::api::context::RequestContext;
use crate::entities::mode::ModdedGamemode;
use crate::entities::mods::Mods;
use crate::entities::scores::TouchDetection;
use crate::repositories::touch_players;
use axum::body::Bytes;
use tracing::{error, info};

/// Finds a pass that needs the TD mod that osu! did not give it: staff confirmed that the user plays on a touchscreen,
/// and this play looks like it.
///
/// Without an answer, the play is submitted as it is. performance-service gives it TD later, but until then its
/// performance is too high, and may restrict the user.
pub async fn detect_missing(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
    mods: Mods,
    replay: Option<&Bytes>,
) -> Option<TouchDetection> {
    let replay = replay?;
    if !can_be_missing(mode, mods) {
        return None;
    }

    match detect_of_touch_player(ctx, user_id, replay).await {
        Ok(None) => None,
        Ok(Some(detection)) => {
            info!(user_id, "Giving a play the TD mod that osu! left out");
            Some(detection)
        }
        Err(e) => {
            error!(
                user_id,
                "Failed to find out whether a play needs the TD mod: {e:?}"
            );
            None
        }
    }
}

/// Only osu!standard has aiming, and autopilot does it for the user.
fn can_be_missing(mode: ModdedGamemode, mods: Mods) -> bool {
    matches!(
        mode,
        ModdedGamemode::Standard | ModdedGamemode::StandardRelax
    ) && !mods.contains(Mods::TouchDevice)
}

async fn detect_of_touch_player(
    ctx: &RequestContext,
    user_id: i64,
    replay: &Bytes,
) -> anyhow::Result<Option<TouchDetection>> {
    if !touch_players::is_confirmed(ctx, user_id).await? {
        return Ok(None);
    }
    nachalo_konca::detect_touch(replay.clone()).await
}

#[cfg(test)]
mod tests {
    use super::can_be_missing;
    use crate::entities::mode::ModdedGamemode;
    use crate::entities::mods::Mods;

    #[test]
    fn only_plays_that_the_user_aimed_can_miss_the_mod() {
        assert!(can_be_missing(ModdedGamemode::Standard, Mods::Hidden));
        assert!(can_be_missing(ModdedGamemode::StandardRelax, Mods::Relax));
        assert!(!can_be_missing(
            ModdedGamemode::StandardAutopilot,
            Mods::Autopilot
        ));
        assert!(!can_be_missing(ModdedGamemode::Mania, Mods::empty()));
    }

    #[test]
    fn plays_that_osu_gave_the_mod_do_not_miss_it() {
        let mods = Mods::Hidden | Mods::TouchDevice;
        assert!(!can_be_missing(ModdedGamemode::Standard, mods));
    }
}
