use crate::adapters::beatmaps_service::AkatsukiBeatmap;
use crate::entities::mods::Mods;
use crate::settings::AppSettings;
use chrono::DateTime;

#[repr(u8)]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BeatmapGamemode {
    Any = 0,
    Taiko = 1,
    Catch = 2,
    Mania = 3,
}

impl From<u8> for BeatmapGamemode {
    fn from(value: u8) -> Self {
        match value {
            1 => BeatmapGamemode::Taiko,
            2 => BeatmapGamemode::Catch,
            3 => BeatmapGamemode::Mania,
            _ => BeatmapGamemode::Any,
        }
    }
}

#[repr(i8)]
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum RankedStatus {
    NotSubmitted = -1,
    Pending = 0,
    UpdateAvailable = 1,
    Ranked = 2,
    Approved = 3,
    Qualified = 4,
    Loved = 5,
}

impl From<i8> for RankedStatus {
    fn from(value: i8) -> Self {
        match value {
            0 => RankedStatus::Pending,
            1 => RankedStatus::UpdateAvailable,
            2 => RankedStatus::Ranked,
            3 => RankedStatus::Approved,
            4 => RankedStatus::Qualified,
            5 => RankedStatus::Loved,
            _ => RankedStatus::NotSubmitted,
        }
    }
}

#[derive(Debug)]
pub struct Beatmap {
    pub beatmap_id: i32,
    pub beatmap_set_id: i32,
    pub beatmap_md5: String,
    pub song_name: String,
    pub file_name: String,
    pub ar: f32,
    pub od: f32,
    pub mode: BeatmapGamemode,
    pub max_combo: i32,
    /// Seconds from the first object to the last, without the breaks
    pub hit_length: i32,
    /// Seconds from the start of the song to the last object
    pub total_length: i32,
    pub bpm: i32,
    pub status: RankedStatus,
    pub status_frozen: bool,
    pub latest_update: i64,
    pub playcount: i64,
    pub passcount: i64,
    pub rating: f32,
    pub bancho_ranked_status: Option<i8>,
    pub count_circles: Option<i32>,
    pub count_spinners: Option<i32>,
    pub count_sliders: Option<i32>,
    pub bancho_creator_id: Option<i32>,
    pub bancho_creator_name: Option<String>,
    /// How many keys a mania beatmap has. Beatmaps of other modes have none, also when they are
    /// played in mania.
    pub key_count: Option<u8>,
}

impl From<AkatsukiBeatmap> for Beatmap {
    fn from(value: AkatsukiBeatmap) -> Self {
        Self {
            beatmap_id: value.beatmap_id,
            beatmap_set_id: value.beatmapset_id,
            beatmap_md5: value.beatmap_md5,
            song_name: value.song_name,
            file_name: value.file_name,
            ar: value.ar,
            od: value.od,
            mode: BeatmapGamemode::from(value.mode),
            max_combo: value.max_combo,
            hit_length: value.hit_length,
            total_length: value.total_length,
            bpm: value.bpm,
            status: RankedStatus::from(value.ranked),
            status_frozen: value.ranked_status_freezed,
            latest_update: value.latest_update,
            playcount: value.playcount,
            passcount: value.passcount,
            rating: value.rating,
            bancho_ranked_status: value.bancho_ranked_status,
            count_circles: value.count_circles,
            count_spinners: value.count_spinners,
            count_sliders: value.count_sliders,
            bancho_creator_id: value.bancho_creator_id,
            bancho_creator_name: value.bancho_creator_name,
            key_count: value.key_count,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ModsRanking {
    Ranked,
    /// The pass is kept, but it never counts for leaderboards, performance or achievements. It
    /// still counts as activity, see [`Beatmap::counts_for_activity`].
    Unranked,
    Refused,
}

/// The key counts of mania that have a leaderboard of their own.
const RANKED_KEY_COUNTS: [u8; 2] = [4, 7];

impl Beatmap {
    const LEADERBOARD_STATUSES: &'static [RankedStatus] = &[
        RankedStatus::Ranked,
        RankedStatus::Approved,
        RankedStatus::Qualified,
        RankedStatus::Loved,
    ];
    const RANKED_STATUSES: &'static [RankedStatus] =
        &[RankedStatus::Ranked, RankedStatus::Approved];
    const ACTIVITY_STATUSES: &'static [RankedStatus] = &[
        RankedStatus::Ranked,
        RankedStatus::Approved,
        RankedStatus::Loved,
    ];

    pub fn can_submit(&self) -> bool {
        self.status != RankedStatus::NotSubmitted && self.status != RankedStatus::UpdateAvailable
    }

    pub fn has_leaderboards(&self) -> bool {
        Self::LEADERBOARD_STATUSES.contains(&self.status)
    }

    pub fn is_ranked(&self) -> bool {
        Self::RANKED_STATUSES.contains(&self.status)
    }

    /// Whether a pass on this beatmap keeps its player on the global and country leaderboards,
    /// also when it gains no pp.
    pub fn counts_for_activity(&self) -> bool {
        Self::ACTIVITY_STATUSES.contains(&self.status)
    }

    /// The key count whose leaderboard the plays on this beatmap count towards.
    pub fn ranked_key_count(&self) -> Option<u8> {
        self.key_count
            .filter(|key_count| self.is_ranked() && RANKED_KEY_COUNTS.contains(key_count))
    }

    /// The key count whose leaderboard a pass on this beatmap keeps its player on, also when it
    /// gains no pp.
    pub fn activity_key_count(&self) -> Option<u8> {
        self.key_count
            .filter(|key_count| self.counts_for_activity() && RANKED_KEY_COUNTS.contains(key_count))
    }

    pub fn object_count(&self) -> i32 {
        self.count_circles.unwrap_or(0)
            + self.count_sliders.unwrap_or(0)
            + self.count_spinners.unwrap_or(0)
    }

    /// How many seconds of play time a play counts for: as on osu!, the time it took, but at most
    /// the length of the beatmap.
    /// <https://github.com/ppy/osu-queue-score-statistics/blob/1344328c6a9e8db36fcb8708195923b8a88976b5/osu.Server.Queues.ScoreStatisticsProcessor/Helpers/PlayValidityHelper.cs#L83-L101>
    ///
    /// `elapsed_seconds` is how long the client says the play took. It's real time, so Double Time
    /// makes it shorter, and it includes the intro, the breaks and any pauses.
    pub fn playtime(&self, elapsed_seconds: i32, mods: Mods) -> i32 {
        // We could be more accurate than osu! by leaving out the intro and the breaks:
        // - a pass: hit_length / speed
        // - a fail or quit: elapsed_seconds - (total_length - hit_length) / speed, but at least 0
        //   and at most what a pass counts for
        let length = self.total_length as f32 / mods.speed();
        // A modified client can send a negative time
        elapsed_seconds.min(length as i32).max(0)
    }

    /// What becomes of a pass with these mods.
    pub fn mods_ranking(&self, mods: Mods) -> ModsRanking {
        // osu! ranks neither 1K, 2K and 3K nor co-op
        let unranked = Mods::Autoplay
            | Mods::Cinema
            | Mods::TargetPractice
            | Mods::Key1
            | Mods::Keys2
            | Mods::Keys3
            | Mods::Coop;
        if mods.has_any(unranked) {
            return ModsRanking::Refused;
        }

        let has_score_v2 = mods.contains(Mods::ScoreV2);
        match self.mode {
            BeatmapGamemode::Any | BeatmapGamemode::Catch
                if (self.object_count() >= 7000) != has_score_v2 =>
            {
                ModsRanking::Refused
            }
            BeatmapGamemode::Taiko if has_score_v2 => ModsRanking::Refused,
            // Some dans are earned with it
            BeatmapGamemode::Mania if has_score_v2 => ModsRanking::Unranked,
            _ => ModsRanking::Ranked,
        }
    }

    /// The beatmap pages of the osu! website are served from a subdomain of the frontend
    fn osu_base_url() -> String {
        let settings = AppSettings::get();
        let server_url = settings
            .frontend_base_url
            .replace("https://", "")
            .replace("http://", "");
        format!("https://osu.{server_url}")
    }

    pub fn url(&self) -> String {
        format!("{}/beatmaps/{}", Self::osu_base_url(), self.beatmap_id)
    }

    pub fn set_url(&self) -> String {
        format!(
            "{}/beatmapsets/{}",
            Self::osu_base_url(),
            self.beatmap_set_id
        )
    }

    pub fn osu_format(&self) -> String {
        let timestamp =
            DateTime::from_timestamp_secs(self.latest_update).expect("Invalid Timestamp");
        let fmt_ts = timestamp.format("%Y-%m-%d %H:%M:%S");
        format!(
            "beatmapId:{}|beatmapSetId:{}|beatmapPlaycount:{}|beatmapPasscount:{}|approvedDate:{}",
            self.beatmap_id, self.beatmap_set_id, self.playcount, self.passcount, fmt_ts,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Beatmap, BeatmapGamemode, ModsRanking, RankedStatus};
    use crate::entities::mods::Mods;

    fn converted_map() -> Beatmap {
        Beatmap {
            beatmap_id: 75,
            beatmap_set_id: 1,
            beatmap_md5: "a5b99395a42bd55bc5eb1d2411cbdf8b".to_owned(),
            song_name: "Kenji Ninuma - DISCO PRINCE [Normal]".to_owned(),
            file_name: "Kenji Ninuma - DISCOPRINCE (peppy) [Normal].osu".to_owned(),
            ar: 6.0,
            od: 6.0,
            mode: BeatmapGamemode::Any,
            max_combo: 314,
            hit_length: 142,
            total_length: 160,
            bpm: 120,
            status: RankedStatus::Ranked,
            status_frozen: false,
            latest_update: 0,
            playcount: 10,
            passcount: 5,
            rating: 10.0,
            bancho_ranked_status: None,
            count_circles: Some(160),
            count_spinners: Some(4),
            count_sliders: Some(30),
            bancho_creator_id: None,
            bancho_creator_name: None,
            key_count: None,
        }
    }

    #[test]
    fn playtime_is_at_most_the_length_of_the_beatmap() {
        // 160 seconds long
        let map = converted_map();
        let none = Mods::None;
        let double_time = Mods::Doubletime | Mods::Nightcore;

        for (what, elapsed_seconds, mods, expected) in [
            ("a quit", 100, none, 100),
            ("a pass with a skipped intro", 150, none, 150),
            ("a long pause", 900, none, 160),
            ("a quit at 1.5x", 100, double_time, 100),
            ("a long pause at 1.5x", 900, double_time, 106),
            ("a pass at 0.75x", 210, Mods::Halftime, 210),
            ("a long pause at 0.75x", 900, Mods::Halftime, 213),
            ("a negative time", -100, none, 0),
        ] {
            let playtime = map.playtime(elapsed_seconds, mods);
            assert_eq!(playtime, expected, "{what}");
        }
    }

    #[test]
    fn key_mods_below_four_keys_and_coop_are_unranked() {
        let map = converted_map();

        for mods in [Mods::Key1, Mods::Keys2, Mods::Keys3, Mods::Coop] {
            assert_eq!(map.mods_ranking(mods), ModsRanking::Refused, "{mods:?}");
        }
        for mods in [Mods::Keys4, Mods::Keys7, Mods::Keys9] {
            assert_eq!(map.mods_ranking(mods), ModsRanking::Ranked, "{mods:?}");
        }
    }

    #[test]
    fn plays_count_towards_4k_and_7k_on_ranked_mania_beatmaps_with_that_many_keys() {
        let ranked_key_count = |key_count, status| {
            Beatmap {
                key_count,
                status,
                ..converted_map()
            }
            .ranked_key_count()
        };
        for status in [RankedStatus::Ranked, RankedStatus::Approved] {
            assert_eq!(ranked_key_count(Some(4), status), Some(4));
            assert_eq!(ranked_key_count(Some(7), status), Some(7));
            assert_eq!(ranked_key_count(Some(5), status), None);
            assert_eq!(ranked_key_count(None, status), None);
        }
        assert_eq!(ranked_key_count(Some(4), RankedStatus::Loved), None);
    }

    #[test]
    fn passes_on_ranked_approved_and_loved_beatmaps_count_for_activity() {
        for (status, expected) in [
            (RankedStatus::Ranked, true),
            (RankedStatus::Approved, true),
            (RankedStatus::Loved, true),
            (RankedStatus::Qualified, false),
            (RankedStatus::Pending, false),
            (RankedStatus::UpdateAvailable, false),
            (RankedStatus::NotSubmitted, false),
        ] {
            let map = Beatmap {
                status,
                ..converted_map()
            };
            assert_eq!(map.counts_for_activity(), expected, "{status:?}");
        }
    }

    #[test]
    fn passes_keep_players_on_4k_and_7k_on_ranked_approved_and_loved_mania_beatmaps() {
        let activity_key_count = |key_count, status| {
            Beatmap {
                key_count,
                status,
                ..converted_map()
            }
            .activity_key_count()
        };
        for status in [
            RankedStatus::Ranked,
            RankedStatus::Approved,
            RankedStatus::Loved,
        ] {
            assert_eq!(activity_key_count(Some(4), status), Some(4), "{status:?}");
            assert_eq!(activity_key_count(Some(7), status), Some(7), "{status:?}");
            assert_eq!(activity_key_count(Some(5), status), None, "{status:?}");
            assert_eq!(activity_key_count(None, status), None, "{status:?}");
        }
        for status in [
            RankedStatus::Qualified,
            RankedStatus::Pending,
            RankedStatus::UpdateAvailable,
            RankedStatus::NotSubmitted,
        ] {
            assert_eq!(activity_key_count(Some(4), status), None, "{status:?}");
            assert_eq!(activity_key_count(Some(7), status), None, "{status:?}");
        }
    }

    #[test]
    fn score_v2_is_only_kept_where_something_uses_it() {
        let map_of = |mode, count_circles| Beatmap {
            mode,
            count_circles: Some(count_circles),
            ..converted_map()
        };
        for (mode, count_circles, expected) in [
            (BeatmapGamemode::Any, 160, ModsRanking::Refused),
            (BeatmapGamemode::Any, 7000, ModsRanking::Ranked),
            (BeatmapGamemode::Taiko, 160, ModsRanking::Refused),
            (BeatmapGamemode::Mania, 160, ModsRanking::Unranked),
            (BeatmapGamemode::Mania, 7000, ModsRanking::Unranked),
        ] {
            let map = map_of(mode, count_circles);
            assert_eq!(
                map.mods_ranking(Mods::ScoreV2),
                expected,
                "{:?} with {count_circles} circles",
                map.mode
            );
        }
        let mania_map = map_of(BeatmapGamemode::Mania, 7000);
        assert_eq!(mania_map.mods_ranking(Mods::None), ModsRanking::Ranked);
    }
}
