use crate::app::App;
use crate::instance::Instance;
use std::sync::atomic::Ordering;
use tokio::signal;

pub async fn run(instance: Instance) -> Result<(), String> {
    let app = App::new(instance)?;
    let _ = crate::util::atomic_write(
        &app.instance.run_dir().join("host.pid"),
        std::process::id().to_string().as_bytes(),
        0o600,
    );
    crate::coreupdate::on_start(&app)?;
    let _tx = app.start_pipeline();
    app.satori.clone().start(&app).await;
    app.reload_from_disk(true).await?;
    app.start_watcher().await;
    let sched_app = app.clone();
    tokio::spawn(async move {
        crate::scheduler::run_scheduler(sched_app).await;
    });
    let rec_app = app.clone();
    tokio::spawn(async move {
        crate::receipts::reconcile_loop(rec_app).await;
    });
    let retry_app = app.clone();
    tokio::spawn(async move {
        crate::receipts::retry_loop(retry_app).await;
    });
    let jobs_app = app.clone();
    tokio::spawn(async move {
        crate::jobs::run_job_runner(jobs_app).await;
    });
    let search_app = app.clone();
    tokio::spawn(async move {
        crate::search::index_loop(search_app).await;
    });
    let auto_app = app.clone();
    tokio::spawn(async move {
        crate::update::auto_loop(auto_app).await;
    });
    let matcher_app = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            if matcher_app.shutdown.load(Ordering::Relaxed) {
                break;
            }
            matcher_app.matcher.expire(&matcher_app);
        }
    });
    let bf_db = app.db.clone();
    tokio::spawn(async move {
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(error) = bf_db.backfill_stats_meta() {
                eprintln!("stats backfill failed: {error}");
            }
            if let Err(error) = bf_db.ensure_stats_agg() {
                eprintln!("stats aggregate rebuild failed: {error}");
            }
        })
        .await;
    });
    let console = crate::console::start(app.clone()).await?;
    app.log_line(&format!(
        "acumen {} started (pid {})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    ));

    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal as unix_signal};
        let mut sigterm = unix_signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let mut sigint = unix_signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
        tokio::select! {
            _ = sigterm.recv() => {}
            _ = sigint.recv() => {}
            _ = signal::ctrl_c() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = signal::ctrl_c().await;
    }
    app.log_line("shutdown requested");
    app.shutdown.store(true, Ordering::Relaxed);
    app.revoke_all_grants();
    app.supervisor.shutdown_all().await;
    crate::cdp_shot::shutdown().await;
    if let Some(console) = console {
        console.task.abort();
        let _ = std::fs::remove_file(app.instance.state_dir().join("console-url.txt"));
    }
    let _ = std::fs::remove_file(app.instance.run_dir().join("host.pid"));
    Ok(())
}
