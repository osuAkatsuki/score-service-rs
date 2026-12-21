use serde::Deserialize;

/// A dan that can be earned with a score.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Dan {
    pub id: u16,
    pub ladder: String,
    pub level: u8,
    pub name: String,
    pub min_accuracy: u8,
}

/// What bancho-service's bot saw when it spectated a player to the end of a dan course.
#[derive(Debug, Deserialize)]
pub struct FinishedDanAttempt {
    pub total_score: i32,
    /// Why it doesn't count, if it doesn't.
    pub flaw: Option<DanAttemptFlaw>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DanAttemptFlaw {
    Paused,
    /// Any reason why it isn't known whether the player paused.
    #[serde(other)]
    NotVerified,
}
