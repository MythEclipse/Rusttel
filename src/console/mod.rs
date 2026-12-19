mod backup;
mod dashboards;
mod inspire;
pub mod telemetry;

use laravel::schedule::{self, Schedule};

async fn flush_tick() -> laravel::Result<()> {
    match telemetry::flush_all().await {
        Ok((blocks, logs, traces)) => {
            eprintln!("rusttel:flush result blocks={blocks} logs={logs} traces={traces}");
        }
        Err(error) => eprintln!("rusttel:flush failed: {error}"),
    }
    Ok(())
}

async fn scrape_tick() -> laravel::Result<()> {
    match crate::scrape::scrape_all(false).await {
        Ok(report) => {
            eprintln!(
                "rusttel:scrape result targets={} up={} down={} samples={} errors={:?}",
                report.targets, report.up, report.down, report.samples, report.errors
            );
        }
        Err(error) => eprintln!("rusttel:scrape failed: {error}"),
    }
    Ok(())
}

async fn tier_tick() -> laravel::Result<()> {
    let _ = telemetry::tier_sync().await;
    Ok(())
}

async fn compact_tick() -> laravel::Result<()> {
    let _ = telemetry::compact_all().await;
    Ok(())
}

async fn retain_tick() -> laravel::Result<()> {
    let _ = telemetry::retain_all().await;
    Ok(())
}

async fn alerts_tick() -> laravel::Result<()> {
    let _ = telemetry::evaluate_alerts().await;
    Ok(())
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("inspire").hourly();
    schedule
        .call(flush_tick)
        .every_five_seconds()
        .name("rusttel:flush")
        .on_one_runner();
    schedule
        .call(scrape_tick)
        .every_five_seconds()
        .name("rusttel:scrape")
        .on_one_runner();
    schedule
        .call(tier_tick)
        .every_five_minutes()
        .name("rusttel:tier")
        .on_one_runner()
        .without_overlapping();
    schedule
        .call(compact_tick)
        .hourly()
        .name("rusttel:compact")
        .on_one_runner();
    schedule
        .call(retain_tick)
        .hourly()
        .name("rusttel:retain")
        .on_one_runner();
    schedule
        .call(alerts_tick)
        .every_thirty_seconds()
        .name("rusttel:alerts")
        .on_one_runner();
}
