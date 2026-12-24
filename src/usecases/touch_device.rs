use crate::adapters::nachalo_konca;
use crate::api::context::RequestContext;
use crate::entities::mode::ModdedGamemode;
use crate::entities::mods::Mods;
use crate::repositories::touch_players;
use axum::body::Bytes;
use tracing::{error, info};

/// Whether a pass needs the TD mod that osu! did not give it: staff confirmed that the user plays on a touchscreen,
/// and this play looks like it.
///
/// Without an answer, the play is submitted as it is. performance-service gives it TD later, but until then its
/// performance is too high, and may restrict the user.
pub async fn is_missing(
    ctx: &RequestContext,
    user_id: i64,
    mode: ModdedGamemode,
    mods: Mods,
    replay: Option<&Bytes>,
) -> bool {
    let Some(replay) = replay else {
        return false;
    };
    if !can_be_missing(mode, mods) {
        return false;
    }

    match looks_like_touch(ctx, user_id, replay).await {
        Ok(false) => false,
        Ok(true) => {
            info!(user_id, "Giving a play the TD mod that osu! left out");
            true
        }
        Err(e) => {
            error!(
                user_id,
                "Failed to find out whether a play needs the TD mod: {e:?}"
            );
            false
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

async fn looks_like_touch(
    ctx: &RequestContext,
    user_id: i64,
    replay: &Bytes,
) -> anyhow::Result<bool> {
    if !touch_players::is_confirmed(ctx, user_id).await? {
        return Ok(false);
    }
    Ok(nachalo_konca::is_touch(replay.clone())
        .await?
        .unwrap_or(false))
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
