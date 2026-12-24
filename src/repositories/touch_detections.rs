use crate::entities::mode::ModdedGamemode;
use crate::entities::scores::TouchDetection;
use sqlx::MySqlConnection;

/// nachalo-konca stores those of plays that it finds after their submission.
pub async fn create(
    connection: &mut MySqlConnection,
    mode: ModdedGamemode,
    score_id: i64,
    detection: TouchDetection,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO touch_detections (playstyle, score_id, rule_version, signs) VALUES (?, ?, ?, ?)",
    )
    .bind(mode.mode_mod() as u8)
    .bind(score_id)
    .bind(detection.rule_version)
    .bind(detection.signs)
    .execute(connection)
    .await?;
    Ok(())
}
