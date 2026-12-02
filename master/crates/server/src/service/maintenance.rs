use super::{ext_traffic, resource_history};
use chrono::{DateTime, Datelike, Local, NaiveTime, TimeZone, Utc, Weekday};
use pikalot_core::{history::Store, storage::Database};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    Cleanup,
    Vacuum,
}

fn next_at<Tz: TimeZone>(
    now: &DateTime<Tz>,
    hour: u32,
    minute: u32,
    weekday: Option<Weekday>,
) -> DateTime<Tz> {
    let time = NaiveTime::from_hms_opt(hour, minute, 0).unwrap();
    for date in now.date_naive().iter_days() {
        if weekday.is_some_and(|weekday| date.weekday() != weekday) {
            continue;
        }
        if let Some(instant) = now
            .timezone()
            .from_local_datetime(&date.and_time(time))
            .earliest()
        {
            if instant > *now {
                return instant;
            }
        }
    }
    unreachable!("本地日期超出范围")
}

fn next_job<Tz: TimeZone>(now: &DateTime<Tz>) -> (DateTime<Tz>, Job) {
    let cleanup = next_at(now, 3, 30, None);
    let vacuum = next_at(now, 4, 0, Some(Weekday::Sun));
    if cleanup < vacuum {
        (cleanup, Job::Cleanup)
    } else {
        (vacuum, Job::Vacuum)
    }
}

pub(super) async fn run(
    database: Arc<Database>,
    history: Option<Arc<Store>>,
    stop: CancellationToken,
) {
    let mut next = next_job(&Local::now());
    loop {
        let delay = (next.0 - Local::now()).to_std().unwrap_or(Duration::ZERO);
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            () = tokio::time::sleep(delay.min(Duration::from_secs(60))) => (),
        }
        if Local::now() < next.0 {
            continue;
        }
        let job_stop = stop.clone();
        let result = match next.1 {
            Job::Cleanup => {
                let now = Utc::now().timestamp_millis();
                cleanup(&database, history.as_deref(), now, job_stop).await
            }
            Job::Vacuum => {
                let main_stop = job_stop.clone();
                let result = database
                    .vacuum_until(move || main_stop.is_cancelled())
                    .await;
                if let Some(history) = &history {
                    result.and(history.vacuum(move || job_stop.is_cancelled()).await)
                } else {
                    result
                }
            }
        };
        if let Err(error) = result {
            tracing::error!(job = ?next.1, %error, "数据库维护失败");
        }
        next = next_job(&next.0);
    }
}

async fn cleanup(
    database: &Database,
    history: Option<&Store>,
    now_ms: i64,
    stop: CancellationToken,
) -> pikalot_core::storage::Result<()> {
    let cleanup_stop = stop.clone();
    database
        .cleanup_p1_until(|| now_ms, move || cleanup_stop.is_cancelled())
        .await?;
    let probe_stop = stop.clone();
    database
        .cleanup_probes_until(now_ms, move || probe_stop.is_cancelled())
        .await?;
    ext_traffic::cleanup(database, now_ms, &stop).await?;
    pikalot_core::mcp_audit::cleanup(database, now_ms, || stop.is_cancelled()).await?;
    resource_history::cleanup(history, database, now_ms, &stop).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn daily_and_sunday_jobs_follow_local_wall_time() {
        let zone = FixedOffset::east_opt(8 * 3600).unwrap();
        let local = |day, hour, minute| {
            zone.with_ymd_and_hms(2026, 11, day, hour, minute, 0)
                .unwrap()
        };
        assert_eq!(next_job(&local(28, 4, 0)), (local(29, 3, 30), Job::Cleanup));
        assert_eq!(next_job(&local(29, 3, 30)), (local(29, 4, 0), Job::Vacuum));
        assert_eq!(next_job(&local(29, 4, 0)), (local(30, 3, 30), Job::Cleanup));
        assert_eq!(
            next_at(&local(29, 4, 1), 4, 0, Some(Weekday::Sun)).to_rfc3339(),
            "2026-12-06T04:00:00+08:00"
        );
    }
}
