mod backup;
mod dashboards;
mod inspire;
pub mod telemetry;

use laravel::schedule::{self, Schedule};

async fn scrape_tick() -> laravel::Result<()> {
    if let Err(error) = crate::scrape::scrape_all(false).await {
        eprintln!("rusttel:scrape failed: {error}");
    }
    Ok(())
}

async fn tier_tick() -> laravel::Result<()> {
    if let Err(error) = telemetry::tier_sync().await {
        eprintln!("rusttel:tier failed: {error}");
    }
    Ok(())
}

async fn compact_tick() -> laravel::Result<()> {
    if let Err(error) = telemetry::compact_all().await {
        eprintln!("rusttel:compact failed: {error}");
    }
    Ok(())
}

async fn retain_tick() -> laravel::Result<()> {
    if let Err(error) = telemetry::retain_all().await {
        eprintln!("rusttel:retain failed: {error}");
    }
    Ok(())
}

async fn alerts_tick() -> laravel::Result<()> {
    if let Err(error) = telemetry::evaluate_alerts().await {
        eprintln!("rusttel:alerts failed: {error}");
    }
    Ok(())
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    // Head/WAL flushing runs in-process inside the HTTP server (`src/app.rs`)
    // so a separate scheduler process cannot race the live server's WAL.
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
