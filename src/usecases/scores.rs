use crate::adapters::performance_service::{PerformanceRequest, SubmittedHits};
use crate::adapters::{bancho_service, discord, performance_service};
use crate::api::context::RequestContext;
use crate::common::error::{AppError, ServiceResult};
use crate::common::redis_lock::RedisLock;
use crate::common::website;
use crate::entities::accuracy::Accuracy;
use crate::entities::match_game_scores::CreateMatchGameScoreArgs;
use crate::entities::mode::{Gamemode, GamemodeMod, ModdedGamemode};
use crate::entities::mods::Mods;
use crate::entities::scores::{
    CreateScoreArgs, LeaderboardFilter, Score, ScoreRankingMetric, ScoreStatus, SubmissionEvent,
};
use crate::entities::stats::{Stats, UpdateStats};
use crate::models::achievements::Achievement;
use crate::models::beatmaps::{Beatmap, ModsRanking, RankedStatus};
use crate::models::osu::leaderboards::{
    FetchLeaderboardArgs, LeaderboardType, UserLeaderboardScoresView, UserLeaderboardView,
};
use crate::models::osu::score_submission::{
    ScoreFlags, ScoreStatistics, ScoreSubmissionError, ScoreSubmissionResult, SubmissionCharts,
    SubmitScoreArgs,
};
use crate::repositories::{match_game_scores, scores};
use crate::settings::AppSettings;
use crate::usecases::{
    beatmaps, charts, dans, first_places, performance_caps, replays, stats, touch_device, users,
};
use tracing::{error, info, warn};

pub async fn fetch_one(ctx: &RequestContext, score_id: i64) -> ServiceResult<Score> {
    match scores::fetch_one(ctx, score_id).await? {
        Some(score) => Ok(score),
        None => Err(AppError::ScoresNotFound),
    }
}

pub async fn fetch_total_count(ctx: &RequestContext) -> ServiceResult<i64> {
    let total_count = scores::fetch_total_count(ctx).await?;
    Ok(total_count)
}

const CURRENT_LBS_VERSION: i32 = 4;
pub async fn fetch_leaderboard_view(
    ctx: &RequestContext,
    args: FetchLeaderboardArgs,
) -> ServiceResult<UserLeaderboardView> {
    let user = users::fetch_one_and_auth(ctx, &args.username, &args.password_md5).await?;
    if args.leaderboard_version != CURRENT_LBS_VERSION {
        let task_ctx = ctx.clone();
        ctx.spawn(async move {
            _ = users::restrict_user(
                &task_ctx,
                user.user_id,
                "osu! stable leaderboard version mismatch.",
            )
            .await;
        });
    }

    let beatmap = match beatmaps::fetch_by_md5(&args.beatmap_md5).await {
        Ok(beatmap) => beatmap,
        Err(AppError::BeatmapsNotFound) => {
            return match beatmaps::file_name_exists(ctx, &args.file_name).await? {
                true => Ok(UserLeaderboardView::Status(RankedStatus::UpdateAvailable)),
                false => Ok(UserLeaderboardView::Status(RankedStatus::NotSubmitted)),
            };
        }
        Err(e) => return Err(e),
    };

    if !beatmap.has_leaderboards() || args.leaderboard_type == LeaderboardType::Local {
        return Ok(UserLeaderboardView::Status(beatmap.status));
    }

    // The editor is only interested in the beatmap itself
    if args.requesting_from_editor_song_select {
        return Ok(UserLeaderboardView::Beatmap(beatmap));
    }

    // Remove any invalid mods for this game mode (e.g. Relax on Mania)
    let sanitized_mods = args.mods.sanitize_for_mode(args.mode);
    let modded_gamemode = ModdedGamemode::from_mode_and_mods(args.mode, sanitized_mods);
    let display_pp_as_score =
        modded_gamemode.mode_mod() != GamemodeMod::Vanilla || user.vanilla_pp_leaderboards;

    let filter = match args.leaderboard_type {
        LeaderboardType::Global | LeaderboardType::Local => LeaderboardFilter::None,
        LeaderboardType::Mods => LeaderboardFilter::Mods(sanitized_mods),
        LeaderboardType::Friends => {
            let friends = users::fetch_user_friends(ctx, user.user_id).await?;
            LeaderboardFilter::Friends(friends)
        }
        LeaderboardType::Country => LeaderboardFilter::Country(&user.country),
    };

    let leaderboard_size = user
        .privileges
        .is_donor()
        .then_some(user.leaderboard_size)
        .flatten()
        .unwrap_or_else(|| AppSettings::get().leaderboard_size);
    let leaderboard_scores = scores::fetch_leaderboard_view(
        ctx,
        user.user_id,
        &beatmap.beatmap_md5,
        modded_gamemode,
        display_pp_as_score,
        &filter,
        leaderboard_size,
    )
    .await?;

    // Fewer scores than requested means there is nothing left that has not been fetched already
    let is_complete = leaderboard_scores.len() < leaderboard_size as usize;
    let personal_best = leaderboard_scores
        .iter()
        .find(|score| score.user_id == user.user_id)
        .cloned();

    let personal_best = match personal_best {
        None if !is_complete => {
            scores::fetch_leaderboard_personal_best(
                ctx,
                user.user_id,
                &beatmap.beatmap_md5,
                modded_gamemode,
                display_pp_as_score,
                &filter,
            )
            .await?
        }
        personal_best => personal_best,
    };

    let total_scores = match is_complete {
        true => leaderboard_scores.len() as _,
        false => {
            scores::fetch_leaderboard_scores_count(
                ctx,
                user.user_id,
                &beatmap.beatmap_md5,
                modded_gamemode,
                display_pp_as_score,
                &filter,
            )
            .await?
        }
    };

    Ok(UserLeaderboardView::ScoresView(UserLeaderboardScoresView {
        beatmap,
        total_scores,
        personal_best,
        display_pp_as_score,
        user_id: user.user_id,
        scores: leaderboard_scores,
    }))
}

pub async fn submit(
    ctx: RequestContext,
    args: SubmitScoreArgs,
) -> ServiceResult<ScoreSubmissionResult> {
    let user = users::fetch_one_and_auth(&ctx, &args.score.username, &args.password_md5).await?;
    // Until circles is released, only admins may submit scores with it
    let is_admin_using_circles =
        ctx.user_agent.as_deref() == Some("circles") && user.privileges.is_admin();

    // circles has no token to send
    if args.anticheat_token.is_none() && !is_admin_using_circles {
        warn!(user_id = user.user_id, "Anticheat Token is missing");
        ctx.spawn(async move {
            let profile_link = website::get_profile_link(user.user_id);
            _ = discord::send_ac_purple_embed(
                "Anticheat token missing",
                "Submitted score without anticheat token (anticheat disabled, or a custom or outdated client).",
                Some(&profile_link),
            )
                .await;
        });
    }

    if ctx.user_agent.as_deref() != Some("osu!") && !is_admin_using_circles {
        let reason = format!(
            "Submitted score with unexpected user agent: {}.",
            ctx.user_agent.as_deref().unwrap_or("none")
        );
        users::restrict_user(&ctx, user.user_id, &reason).await?;
        return Ok(ScoreSubmissionResult::Err(
            ScoreSubmissionError::UserRestricted,
        ));
    }

    // Honestly no idea where the 24 comes from
    // Just using it to match https://github.com/osuAkatsuki/score-service/blob/master/app/api/score_sub.py#L348
    if !args.quit
        && args.score.stats.passed
        && args
            .replay_data
            .as_ref()
            .is_none_or(|replay| replay.len() < 24)
    {
        users::restrict_user(&ctx, user.user_id, "Submitted score without replay.").await?;
        return Ok(ScoreSubmissionResult::Err(
            ScoreSubmissionError::UserRestricted,
        ));
    }

    let uninstall_md5 = md5::compute(&args.unique_ids.uninstall_md5);
    let uninstall_id_hash = format!("{:x}", uninstall_md5);
    if uninstall_id_hash != args.client_info.uninstall_md5 {
        warn!(
            user_id = user.user_id,
            client_hash_uninstall_hash = args.client_info.uninstall_md5,
            submitted_uninstall_hash = uninstall_id_hash,
            "Submitted score with uninstall hash mismatch"
        );
        let embed_title = format!("{} ({})", user.username, user.user_id);
        ctx.spawn(async move {
            let profile_link = website::get_profile_link(user.user_id);
            _ = discord::send_hw_purple_embed(
                &embed_title,
                "Submitted score with mismatching uninstall hashes.",
                Some(&profile_link),
            )
            .await;
        });
        // TODO: this is disabled for testing
        /*users::restrict_user(
            ctx,
            user.user_id,
            "Submitted score with uninstall id hash mismatch.",
        )
        .await?;
        return Ok(ScoreSubmissionResult::Err(
            ScoreSubmissionError::UserRestricted,
        ));*/
    }

    // A mismatching disk signature is not reliable enough to restrict for. The client asks Windows
    // for it again with every score and may get another answer than the one in its client hash.
    let disk_signature_md5 = md5::compute(&args.unique_ids.disk_signature_md5);
    let disk_signature_hash = format!("{:x}", disk_signature_md5);
    if disk_signature_hash != args.client_info.disk_signature_md5 {
        warn!(
            user_id = user.user_id,
            client_hash_disk_signature = args.client_info.disk_signature_md5,
            submitted_disk_signature = disk_signature_hash,
            "Submitted score with disk signature mismatch"
        );
        let embed_title = format!("{} ({})", user.username, user.user_id);
        ctx.spawn(async move {
            let profile_link = website::get_profile_link(user.user_id);
            _ = discord::send_hw_purple_embed(
                &embed_title,
                "Submitted score with mismatching disk signatures.",
                Some(&profile_link),
            )
            .await;
        });
    }

    if args.beatmap_md5 != args.score.beatmap_md5 {
        users::restrict_user(
            &ctx,
            user.user_id,
            "Submitted score with beatmap hash mismatch (edited .osu file).",
        )
        .await?;
        return Ok(ScoreSubmissionResult::Err(
            ScoreSubmissionError::UserRestricted,
        ));
    }

    if args.score_md5() != args.score.score_md5 {
        users::restrict_user(
            &ctx,
            user.user_id,
            "Submitted score with score hash mismatch.",
        )
        .await?;
        return Ok(ScoreSubmissionResult::Err(
            ScoreSubmissionError::UserRestricted,
        ));
    }

    if args.score.stats.mods.is_illegal_combination() {
        let reason = format!(
            "Submitted score with illegal mod combination: {}.",
            args.score.stats.mods
        );
        users::restrict_user(&ctx, user.user_id, &reason).await?;
        return Ok(ScoreSubmissionResult::Err(
            ScoreSubmissionError::UserRestricted,
        ));
    }

    // Very old osu! anticheat flags
    if args.score.stats.score_flags != ScoreFlags::Clean {
        let flags: Vec<_> = args
            .score
            .stats
            .score_flags
            .iter_names()
            .map(|(name, _)| name)
            .collect();
        warn!(user_id = user.user_id, "Found flags {flags:?} on score.");
    }

    let task_ctx = ctx.clone();
    ctx.spawn(async move {
        _ = users::handle_pending_username_change(&task_ctx, user.user_id).await;
    });
    let mut beatmap = beatmaps::fetch_by_md5(&args.beatmap_md5).await?;
    let mods_ranking = beatmap.mods_ranking(args.score.stats.mods);
    if mods_ranking == ModsRanking::Refused || !beatmap.can_submit() {
        return Ok(ScoreSubmissionResult::Err(ScoreSubmissionError::Disallowed));
    }

    // Remove any invalid mods for this game mode (e.g. Relax on Mania)
    let sanitized_mods = args
        .score
        .stats
        .mods
        .sanitize_for_mode(args.score.stats.mode);
    let modded_gamemode = ModdedGamemode::from_mode_and_mods(args.score.stats.mode, sanitized_mods);

    // Clients retry requests they did not get a response for in time.
    // The lock makes the retry wait until it can be recognised as a duplicate.
    let submission_lock_key = format!("score_submission:{}", args.score.score_md5);
    let _submission_lock = RedisLock::acquire(&ctx, submission_lock_key).await?;

    let duplicate = scores::checksum_exists(&ctx, modded_gamemode, &args.score.score_md5).await?;
    if duplicate {
        warn!(
            user_id = user.user_id,
            score_md5 = args.score.score_md5,
            "User submitted duplicate score"
        );
        return Ok(ScoreSubmissionResult::Ok);
    }

    let is_ranked_pass =
        args.score.stats.passed && !args.quit && mods_ranking == ModsRanking::Ranked;
    let touch_detection = match is_ranked_pass {
        true => {
            touch_device::detect_missing(
                &ctx,
                user.user_id,
                modded_gamemode,
                sanitized_mods,
                args.replay_data.as_ref(),
            )
            .await
        }
        false => None,
    };
    let sanitized_mods = match touch_detection {
        Some(_) => sanitized_mods | Mods::TouchDevice,
        None => sanitized_mods,
    };

    // The counts the client gets to see include this play
    beatmap.playcount += 1;
    beatmap.passcount += args.score.stats.passed as i64;

    let task_ctx = ctx.clone();
    let task_bm_md5 = beatmap.beatmap_md5.clone();
    ctx.spawn(async move {
        _ = users::update_latest_activity(&task_ctx, user.user_id).await;
        _ = users::increment_beatmap_playcount(
            &task_ctx,
            user.user_id,
            &task_bm_md5,
            modded_gamemode,
        )
        .await;
        _ = beatmaps::increment_playcount(&task_ctx, &task_bm_md5, args.score.stats.passed).await;
        _ = associate_multiplayer_score(
            &task_ctx,
            user.user_id,
            MultiplayerScore {
                mode: args.score.stats.mode,
                accuracy: args.score.stats.accuracy,
                score: args.score.stats.score,
                max_combo: args.score.stats.max_combo as _,
                mods: sanitized_mods,
                passed: args.score.stats.passed,
            },
        )
        .await;
    });

    let sent_total_score = i64::from(args.score.stats.score);
    let old_stats = stats::fetch_one(&ctx, user.user_id, modded_gamemode).await?;
    let mut update_stats = UpdateStats::default();
    update_stats.increment_play_count();
    // Anyone can upload a beatmap that is easy to farm these on, so they only count on beatmaps
    // that made it to a leaderboard
    if beatmap.has_leaderboards() {
        update_stats.increment_total_hits(
            args.score
                .stats
                .accuracy
                .successful_hits(args.score.stats.mode),
        );
        update_stats.increment_total_score(sent_total_score.max(0));
    }
    update_stats.increment_playtime(beatmap.playtime(args.score_time / 1000, sanitized_mods));

    if args.quit || !args.score.stats.passed {
        let status = match args.quit {
            true => ScoreStatus::Quit,
            false => ScoreStatus::Failed,
        };
        scores::create(
            &ctx,
            CreateScoreArgs {
                user_id: user.user_id,
                beatmap_md5: &beatmap.beatmap_md5,
                mode: modded_gamemode,
                score: sent_total_score,
                accuracy: args.score.stats.accuracy,
                max_combo: args.score.stats.max_combo,
                perfect_combo: args.score.stats.perfect_combo,
                mods: sanitized_mods,
                performance: 0.0,
                score_md5: &args.score.score_md5,
                status,
                touch_detection,
            },
        )
        .await?;
        stats::update(&ctx, user.user_id, modded_gamemode, &update_stats).await?;
        return Ok(ScoreSubmissionResult::Ok);
    }

    if is_ranked_pass
        && beatmap.has_leaderboards()
        && args.score.stats.max_combo as u32 > old_stats.max_combo
    {
        update_stats.update_max_combo(args.score.stats.max_combo);
    }

    let performance = match is_ranked_pass {
        true => performance_service::calculate(performance_request(
            beatmap.beatmap_id,
            &beatmap.beatmap_md5,
            &args.score.stats,
            sanitized_mods,
        ))
        .await
        .ok(),
        false => None,
    };

    // Skip stats calculation if performance calc fails.
    // The score is kept as a pass that is worth nothing until its performance is recalculated,
    // which never happens to an unranked one.
    let Some(performance) = performance else {
        let status = match is_ranked_pass {
            true => ScoreStatus::Completed,
            false => ScoreStatus::Unranked,
        };
        let score = scores::create(
            &ctx,
            CreateScoreArgs {
                user_id: user.user_id,
                beatmap_md5: &beatmap.beatmap_md5,
                mode: modded_gamemode,
                score: sent_total_score,
                accuracy: args.score.stats.accuracy,
                max_combo: args.score.stats.max_combo,
                perfect_combo: args.score.stats.perfect_combo,
                mods: sanitized_mods,
                performance: 0.0,
                score_md5: &args.score.score_md5,
                status,
                touch_detection,
            },
        )
        .await?;
        // The client submits the replay only once, so it is stored even though the score is worth nothing yet
        store_replay_and_publish(&ctx, args, score.score_id, user.user_id, modded_gamemode);
        if user.privileges.is_publicly_visible() {
            count_pass_as_activity(&ctx, user.user_id, &beatmap, &mut update_stats);
        }
        stats::update(&ctx, user.user_id, modded_gamemode, &update_stats).await?;

        // Restricted users do not earn any dans
        let dan = match user.privileges.is_publicly_visible() && beatmap.has_leaderboards() {
            true => dans::award(&ctx, &score).for_results().await,
            false => None,
        };
        return Ok(ScoreSubmissionResult::EmptyCharts {
            beatmap: Box::new(beatmap),
            score_id: score.score_id,
            performance: None,
            dan,
        });
    };
    let total_score = performance.total_score.unwrap_or(sent_total_score);
    if total_score < 0 {
        // None of the scores it can stand for is close to what the play's hits and combo are worth
        warn!(
            user_id = user.user_id,
            beatmap_id = beatmap.beatmap_id,
            total_score,
            "Counting a play with a negative total score as 0",
        );
    }
    if beatmap.has_leaderboards() {
        update_stats.increment_total_score(total_score.max(0));
    }
    let personal_best =
        scores::fetch_user_best(&ctx, user.user_id, &beatmap.beatmap_md5, modded_gamemode).await?;

    let calculated_grade = args
        .score
        .stats
        .accuracy
        .grade(args.score.stats.mode, sanitized_mods);
    // Loved and qualified beatmaps have leaderboards, but do not count towards the stats of a user
    let is_ranked = beatmap.is_ranked();
    let status = match &personal_best {
        None => {
            if is_ranked {
                update_stats.adjust_ranked_score(total_score.max(0));
                update_stats.increment_grade(calculated_grade);
            }
            ScoreStatus::Best
        }
        Some(pb)
            if pb.performance < performance.pp
                || (pb.performance == performance.pp && pb.score < total_score) =>
        {
            scores::set_to_completed(&ctx, pb.score_id, modded_gamemode).await?;
            let pb_calculated_grade = pb.accuracy.grade(pb.mode.as_gamemode(), pb.mods);
            if is_ranked {
                let ranked_score_change = total_score.max(0) - pb.score.max(0);
                update_stats.adjust_ranked_score(ranked_score_change);
            }
            if is_ranked && calculated_grade != pb_calculated_grade {
                update_stats.decrement_grade(pb_calculated_grade);
                update_stats.increment_grade(calculated_grade);
            }
            ScoreStatus::Best
        }
        Some(_) => ScoreStatus::Completed,
    };

    let score = scores::create(
        &ctx,
        CreateScoreArgs {
            user_id: user.user_id,
            beatmap_md5: &beatmap.beatmap_md5,
            mode: modded_gamemode,
            score: total_score,
            accuracy: args.score.stats.accuracy,
            max_combo: args.score.stats.max_combo,
            perfect_combo: args.score.stats.perfect_combo,
            mods: sanitized_mods,
            performance: performance.pp,
            score_md5: &args.score.score_md5,
            status,
            touch_detection,
        },
    )
    .await?;
    info!(
        user_id = user.user_id,
        score_id = score.score_id,
        beatmap_md5 = beatmap.beatmap_md5,
        score_md5 = score.score_md5,
        "{} has submitted a score",
        user.username,
    );

    store_replay_and_publish(&ctx, args, score.score_id, user.user_id, modded_gamemode);

    // Without leaderboards there is nothing to place the score on. Its performance does not count
    // towards anything either, so it is only shown to the user and never too high to be legit.
    if !beatmap.has_leaderboards() {
        stats::update(&ctx, user.user_id, modded_gamemode, &update_stats).await?;
        return Ok(ScoreSubmissionResult::EmptyCharts {
            beatmap: Box::new(beatmap),
            score_id: score.score_id,
            performance: Some(score.performance),
            dan: None,
        });
    }

    let mut restricted = !user.privileges.is_publicly_visible();
    let performance_autorestrict_cap =
        performance_caps::fetch_one(&ctx, modded_gamemode, sanitized_mods).await?;
    if !restricted
        && is_ranked
        && !user.whitelist.is_whitelisted_for(modded_gamemode)
        && score.performance >= performance_autorestrict_cap
    {
        let reason = format!(
            "Achieved performance exceeds autorestrict limit: {:.2}pp with {:?} on {} (score id {}).",
            score.performance, sanitized_mods, beatmap.song_name, score.score_id,
        );
        users::restrict_user(&ctx, user.user_id, &reason).await?;
        restricted = true;
    }

    if !restricted {
        count_pass_as_activity(&ctx, user.user_id, &beatmap, &mut update_stats);
    }

    // Restricted users do not earn any dans
    let pending_dan = (!restricted).then(|| dans::award(&ctx, &score));

    // The leaderboards of vanilla modes are ordered by score, all others by performance
    let ranking_metric = |score: &Score| match modded_gamemode.mode_mod() {
        GamemodeMod::Vanilla => ScoreRankingMetric::Score(score.score),
        _ => ScoreRankingMetric::Performance(score.performance),
    };

    let mut new_rank = None;
    let old_rank = stats::fetch_global_rank(&ctx, user.user_id, modded_gamemode).await?;
    let pb_rank = match &personal_best {
        Some(pb) => Some(
            scores::find_rank(
                &ctx,
                user.user_id,
                &beatmap.beatmap_md5,
                modded_gamemode,
                ranking_metric(pb),
            )
            .await?,
        ),
        None => None,
    };
    let score_rank = scores::find_rank(
        &ctx,
        user.user_id,
        &beatmap.beatmap_md5,
        modded_gamemode,
        ranking_metric(&score),
    )
    .await?;
    if status == ScoreStatus::Best {
        if is_ranked {
            let (new_pp, new_avg_acc) =
                stats::recalculate_weighted(&ctx, user.user_id, modded_gamemode, None).await?;
            update_stats.update_avg_accuracy(new_avg_acc);
            if old_stats.pp != new_pp {
                update_stats.update_pp(new_pp);
            }

            // The stats of restricted users stay up to date, they are just not ranked
            if old_stats.pp != new_pp && !restricted {
                new_rank =
                    stats::update_rank(&ctx, user.user_id, modded_gamemode, &user.country, new_pp)
                        .await?;
            }
        }

        if let Some(key_count) = beatmap.ranked_key_count() {
            let task_ctx = ctx.clone();
            ctx.spawn(async move {
                if let Err(e) =
                    stats::update_mania_key_stats(&task_ctx, user.user_id, key_count).await
                {
                    error!(
                        user.user_id,
                        key_count, "Failed to update the mania key stats: {e:?}"
                    );
                }
            });
        }

        // The best play on this beatmap
        if score_rank == 1 && !restricted {
            let task_ctx = ctx.clone();
            let task_bm_md5 = beatmap.beatmap_md5.clone();
            let announcement = first_places::announcement(&user, &beatmap, &score);
            ctx.spawn(async move {
                let announcement = match first_places::handle_first_place(
                    &task_ctx,
                    &task_bm_md5,
                    modded_gamemode,
                    score.score_id,
                    user.user_id,
                )
                .await
                {
                    Ok(Some(replaced)) => {
                        first_places::with_replaced_first_place(announcement, &replaced)
                    }
                    _ => announcement,
                };
                _ = first_places::announce(&announcement).await;
            });
        }
    }

    let new_stats = update_stats.apply(&old_stats);
    let task_ctx = ctx.clone();
    ctx.spawn(async move {
        _ = stats::update(&task_ctx, user.user_id, modded_gamemode, &update_stats).await;
    });

    // Restricted users do not unlock any achievements
    let achievements = match restricted {
        true => Vec::new(),
        false => {
            let global_rank = new_rank.or(old_rank);
            unlock_achievements(&ctx, &score, &new_stats, performance.stars, global_rank).await?
        }
    };

    let beatmap_ranking_chart =
        charts::beatmap_ranking(&beatmap, &personal_best, &score, pb_rank, score_rank);
    let overall_ranking_chart =
        charts::overall_ranking(user.user_id, old_stats, new_stats, old_rank, new_rank);
    /*let clan_ranking_chart = Chart {
        chart_id: "clan",
        chart_url: "https://akatsuki.gg/c/1".to_string(),
        chart_name: "Clan Ranking",
        entries: vec![
            ChartEntry::new_int(
                "rank",
                Some(2),
                1,
            ),
            ChartEntry::new_int(
                "rankedScore",
                Some(old_stats.ranked_score as _),
                new_stats.ranked_score as _,
            ),
            ChartEntry::new_int(
                "totalScore",
                Some(old_stats.total_score as _),
                new_stats.total_score as _,
            ),
            ChartEntry::new_int(
                "maxCombo",
                Some(old_stats.max_combo as _),
                new_stats.max_combo as _,
            ),
            ChartEntry::new_float(
                "accuracy",
                Some(old_stats.avg_accuracy as _),
                new_stats.avg_accuracy as _,
            ),
            ChartEntry::new_int("pp", Some(old_stats.pp as _), new_stats.pp as _),
        ],
    };*/

    let dan = match pending_dan {
        Some(pending_dan) => pending_dan.for_results().await,
        None => None,
    };

    Ok(ScoreSubmissionResult::Charts(Box::new(SubmissionCharts {
        beatmap,
        achievements,
        dan,
        score_id: score.score_id,
        beatmap_ranking: beatmap_ranking_chart,
        overall_ranking: overall_ranking_chart,
    })))
}

/// Keeps the player on the leaderboards of the mode and of the beatmap's key count, also when the
/// pass gains no pp
fn count_pass_as_activity(
    ctx: &RequestContext,
    user_id: i64,
    beatmap: &Beatmap,
    update_stats: &mut UpdateStats,
) {
    if !beatmap.counts_for_activity() {
        return;
    }
    update_stats.update_latest_pp_awarded();
    if let Some(key_count) = beatmap.activity_key_count() {
        let task_ctx = ctx.clone();
        ctx.spawn(async move {
            if let Err(e) =
                stats::update_mania_key_latest_pp_awarded(&task_ctx, user_id, key_count).await
            {
                error!(
                    user_id,
                    key_count, "Failed to update the mania key activity: {e:?}"
                );
            }
        });
    }
}

/// Stores the replay of a passed score and tells the other services about the submission.
/// The response to the client depends on neither, so both happen in the background.
fn store_replay_and_publish(
    ctx: &RequestContext,
    args: SubmitScoreArgs,
    score_id: i64,
    user_id: i64,
    mode: ModdedGamemode,
) {
    let event = SubmissionEvent {
        score_data: &args.event_data.score_data,
        exited_out: args.quit,
        fail_time: args.fail_time,
        visual_settings_b64: &args.event_data.visual_settings_b64,
        updated_beatmap_hash: &args.beatmap_md5,
        storyboard_md5: args.storyboard_md5.as_deref(),
        iv_b64: &args.event_data.iv_b64,
        unique_ids: &args.event_data.unique_ids,
        score_time: args.score_time,
        osu_version: &args.osu_version,
        client_hash_b64: &args.event_data.client_hash_b64,
        score_id,
        user_id,
        osu_auth_token: args.anticheat_token.as_deref(),
        mode_vn: mode.as_gamemode() as u8,
        relax: mode.mode_mod() as u8,
    };
    let event_payload = serde_json::to_string(&event);

    let task_ctx = ctx.clone();
    ctx.spawn(async move {
        _ = replays::save_replay(&task_ctx, score_id, args.replay_data.unwrap()).await;
        if let Err(e) = scores::publish_score_event(&task_ctx, event_payload).await {
            error!(score_id, "Failed to publish the score submission: {e}");
        }
    });
}

/// The part of a submitted score that is stored for the multiplayer match it was set in
struct MultiplayerScore {
    mode: Gamemode,
    accuracy: Accuracy,
    score: i32,
    max_combo: i32,
    mods: Mods,
    passed: bool,
}

async fn associate_multiplayer_score(
    ctx: &RequestContext,
    user_id: i64,
    score: MultiplayerScore,
) -> ServiceResult<()> {
    let Some(user_match) = bancho_service::fetch_player_match_details(user_id).await? else {
        return Ok(());
    };

    match_game_scores::create(
        ctx,
        CreateMatchGameScoreArgs {
            user_id: user_id as _,
            team: user_match.team as _,
            game_id: user_match.game_id as _,
            match_id: user_match.match_id as _,
            mode: score.mode,
            mods: score.mods,
            score: score.score,
            passed: score.passed,
            accuracy: score.accuracy,
            max_combo: score.max_combo,
        },
    )
    .await?;
    Ok(())
}

async fn unlock_achievements(
    ctx: &RequestContext,
    score: &Score,
    stats: &Stats,
    star_rating: f32,
    global_rank: Option<usize>,
) -> ServiceResult<Vec<Achievement>> {
    let user_achievements = users::fetch_achievements(ctx, score.user_id, score.mode).await?;
    let mut new_achievements = Vec::new();
    for achievement in ctx.achievements.iter() {
        if user_achievements.contains(&achievement.id) {
            continue;
        }

        if achievement
            .mode
            .is_some_and(|mode| mode != score.mode.as_gamemode())
        {
            continue;
        }

        if (achievement.condition)(score, stats, star_rating, global_rank) {
            new_achievements.push(achievement.as_model());
        }
    }

    // Unlock Achievements
    let task_ctx = ctx.clone();
    let user_id = score.user_id;
    let mode = score.mode;
    let new_achievement_ids: Vec<i32> = new_achievements
        .iter()
        .map(|achievement| achievement.id)
        .collect();
    ctx.spawn(async move {
        for new_achievement in new_achievement_ids {
            _ = users::unlock_achievement(&task_ctx, new_achievement, user_id, mode).await;
        }
    });

    Ok(new_achievements)
}

/// A submitted play as performance-service takes it: its accuracy, and its own hit counts and
/// total score. Each calculator there uses the ones it needs.
fn performance_request<'a>(
    beatmap_id: i32,
    beatmap_md5: &'a str,
    stats: &ScoreStatistics,
    mods: Mods,
) -> PerformanceRequest<'a> {
    let hits = stats.accuracy;
    PerformanceRequest {
        beatmap_id,
        beatmap_md5,
        mode: stats.mode as _,
        mods: mods.bits(),
        max_combo: stats.max_combo as _,
        accuracy: hits.as_percent(stats.mode, mods),
        miss_count: hits.count_miss as _,
        hits: Some(SubmittedHits {
            count_300: hits.count_300.into(),
            count_100: hits.count_100.into(),
            count_50: hits.count_50.into(),
            count_geki: hits.count_geki.into(),
            count_katu: hits.count_katu.into(),
            total_score: stats.score.into(),
        }),
    }
}

#[cfg(test)]
mod performance_request_tests {
    use super::performance_request;
    use crate::models::osu::score_submission::ScoreStatistics;
    use std::str::FromStr;

    #[test]
    fn submitted_plays_send_their_hit_counts_and_total_score() {
        let stats = ScoreStatistics::from_str(
            "300:10:5:20:3:1:1234567:512:True:A:72:True:0:231114221320:20231111",
        )
        .unwrap();

        let request =
            serde_json::to_value(performance_request(75, "md5", &stats, stats.mods)).unwrap();

        for (field, value) in [
            ("count_300", 300),
            ("count_100", 10),
            ("count_50", 5),
            ("count_geki", 20),
            ("count_katu", 3),
            ("miss_count", 1),
            ("total_score", 1_234_567),
        ] {
            assert_eq!(request[field], value, "{field}");
        }
        assert!(request["accuracy"].is_number());
    }
}
