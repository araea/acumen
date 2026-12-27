//! Benchmark: in-process read-only SQLite query via the prepared-statement pool used by host
//! `db_query`, matching the query a conventional agent runs by spawning `sqlite3` per call.
//!
//! Usage:
//!   cargo run --release -p acumen-storage --example agent_db_bench -- \
//!     --db /path/to/acumen.db --rounds 50 \
//!     --sql "SELECT id, timestamp FROM messages WHERE login_id='red:1' AND group_id='1' ORDER BY timestamp DESC LIMIT 20"
use acumen_storage::Db;
use std::time::Instant;

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let db_path = arg(&args, "--db").expect("--db required");
    let rounds = arg(&args, "--rounds")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .max(1);
    let limit = arg(&args, "--limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(20)
        .max(1);
    let sql = arg(&args, "--sql").unwrap_or_else(|| {
        "SELECT id, platform, login_id, channel_id, group_id, user_id, message_id, substr(text, 1, 120) AS text, timestamp FROM messages ORDER BY id DESC LIMIT 20".into()
    });
    let db = Db::open_readonly(std::path::Path::new(&db_path)).expect("open readonly db");
    for _ in 0..10 {
        db.query_limited(&sql, &[], limit).expect("warmup query");
    }
    let mut samples = Vec::with_capacity(rounds);
    let mut rows = 0usize;
    let mut truncated = false;
    let mut columns = Vec::new();
    for _ in 0..rounds {
        let started = Instant::now();
        let out = db.query_limited(&sql, &[], limit).expect("query");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        rows = out.rows.len();
        truncated = out.truncated;
        columns = out.columns;
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = samples[samples.len() / 2];
    let p95 = samples[((samples.len() - 1) as f64 * 0.95).round() as usize];
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    let escape = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
    let cols: Vec<String> = columns
        .iter()
        .map(|c| format!("\"{}\"", escape(c)))
        .collect();
    println!(
        "{{\"db\":\"{}\",\"rounds\":{},\"rows\":{},\"truncated\":{},\"columns\":[{}],\"median_ms\":{:.3},\"mean_ms\":{:.3},\"p95_ms\":{:.3},\"min_ms\":{:.3},\"max_ms\":{:.3}}}",
        escape(&db_path),
        rounds,
        rows,
        truncated,
        cols.join(","),
        median,
        mean,
        p95,
        samples[0],
        samples[samples.len() - 1]
    );
}
