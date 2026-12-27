use crate::api::context::RequestContext;

/// Whether staff confirmed that the user plays on a touchscreen.
pub async fn is_confirmed(ctx: &RequestContext, user_id: i64) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM touch_players WHERE user_id = ?)")
        .bind(user_id)
        .fetch_one(&ctx.db)
        .await
}
