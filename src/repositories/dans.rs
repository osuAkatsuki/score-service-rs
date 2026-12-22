use crate::api::context::RequestContext;
use crate::entities::dans::Dan;

/// Returns the dan that a course is for, unless only staff can give it.
pub async fn fetch_earnable(ctx: &RequestContext, beatmap_md5: &str) -> sqlx::Result<Option<Dan>> {
    sqlx::query_as(
        "SELECT id, CAST(ladder AS CHAR) AS ladder, level, name, min_accuracy, needs_score_v2
        FROM dans
        WHERE beatmap_md5 = ? AND min_accuracy IS NOT NULL",
    )
    .bind(beatmap_md5)
    .fetch_optional(&ctx.db)
    .await
}

/// A clear counts for as long as its score exists.
pub async fn is_cleared(ctx: &RequestContext, user_id: i64, dan_id: u16) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1
            FROM dan_clears
            INNER JOIN scores ON scores.id = dan_clears.score_id
            WHERE dan_clears.user_id = ? AND dan_clears.dan_id = ?
        )",
    )
    .bind(user_id)
    .bind(dan_id)
    .fetch_one(&ctx.db)
    .await
}

/// Replaces a clear whose score doesn't exist anymore.
pub async fn set_clear(
    ctx: &RequestContext,
    user_id: i64,
    dan_id: u16,
    score_id: i64,
) -> sqlx::Result<()> {
    sqlx::query("REPLACE INTO dan_clears (user_id, dan_id, score_id) VALUES (?, ?, ?)")
        .bind(user_id)
        .bind(dan_id)
        .bind(score_id)
        .execute(&ctx.db)
        .await?;
    Ok(())
}
