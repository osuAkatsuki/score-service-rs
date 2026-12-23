use serde::Deserialize;

/// A dan that can be earned with a score.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Dan {
    pub id: u16,
    pub ladder: String,
    pub level: u8,
    pub name: String,
    pub min_accuracy: u8,
    /// Whether it has to be played with ScoreV2, or without it.
    pub needs_score_v2: bool,
}

impl Dan {
    /// Such as "4K LN 7th Dan" and "7K Gamma"
    pub fn full_name(&self) -> String {
        let ladder = self.ladder.replace('_', " ").to_uppercase();
        format!("{ladder} {}", self.name)
    }

    /// Dans aren't medals, but the game can show them like one.
    pub fn osu_format(&self) -> String {
        let icon_file = format!("dan-{}-{}", self.ladder.replace('_', "-"), self.level);
        let name = self.full_name();
        format!("{icon_file}+{name}+Passed the course")
    }
}

/// What bancho-service's bot saw when it spectated a player to the end of a dan course.
#[derive(Debug, Deserialize)]
pub struct FinishedDanAttempt {
    pub total_score: i64,
    /// Why it doesn't count, if it doesn't.
    pub flaw: Option<DanAttemptFlaw>,
    /// Whether the bot told the player about the flaw while they were still playing.
    #[serde(default)]
    pub told_player: bool,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DanAttemptFlaw {
    Paused,
    /// Any reason why it isn't known whether the player paused.
    #[serde(other)]
    NotVerified,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_shows_a_dan_like_a_medal() {
        let dan = Dan {
            id: 1,
            ladder: "4k_ln".to_owned(),
            level: 7,
            name: "7th Dan".to_owned(),
            min_accuracy: 97,
            needs_score_v2: true,
        };
        assert_eq!(
            dan.osu_format(),
            "dan-4k-ln-7+4K LN 7th Dan+Passed the course"
        );
    }
}
