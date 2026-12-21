use crate::api::context::RequestContext;
use crate::entities::mode::ModdedGamemode;

/// Returns the id of the player holding the first place on the beatmap, if anyone does
pub async fn fetch_holder(
    ctx: &RequestContext,
    beatmap_md5: &str,
    mode: ModdedGamemode,
) -> sqlx::Result<Option<i64>> {
    let user_id: Option<i32> = sqlx::query_scalar(
        "SELECT userid FROM scores_first WHERE beatmap_md5 = ? AND mode = ? AND rx = ?",
    )
    .bind(beatmap_md5)
    .bind(mode.as_gamemode() as u8)
    .bind(mode.mode_mod() as u8)
    .fetch_optional(&ctx.db)
    .await?;
    Ok(user_id.map(i64::from))
}

pub async fn replace_first_place(
    ctx: &RequestContext,
    beatmap_md5: &str,
    mode: ModdedGamemode,
    score_id: i64,
    user_id: i64,
) -> sqlx::Result<()> {
    sqlx::query(
        "REPLACE INTO scores_first (beatmap_md5, mode, rx, scoreid, userid) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(beatmap_md5)
    .bind(mode.as_gamemode() as u8)
    .bind(mode.mode_mod() as u8)
    .bind(score_id)
    .bind(user_id)
    .execute(&ctx.db)
    .await?;
    Ok(())
}
