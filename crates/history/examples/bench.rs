//! 长期记忆检索基准：冷查询（FTS5）对比热点结果缓存。
//! 用法：cargo run --offline --release -p acumen-history --example bench

use acumen_history::{SearchIndex, SearchParams};
use acumen_storage::{Db, SqlVal};
use serde_json::json;
use std::time::Instant;

fn main() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("acumen-search-bench-{nanos}"));
    let _ = std::fs::create_dir_all(&dir);
    let main_path = dir.join("main.db");
    let index_path = dir.join("search.db");
    let db = Db::open(&main_path).expect("open main db");
    let rows = 80_000usize;
    db.transaction(|tx| {
        for i in 0..rows {
            let text = format!(
                "第{i}条群聊消息 今天天气不错 服务器迁移记录 猫猫表情包 深圳工厂订单 {}",
                if i % 97 == 0 { "历史记忆关键词" } else { "普通对话" }
            );
            tx.execute(
                "INSERT INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at, msg_chars, image_count, is_anim, is_voice, is_video, face_count, mention_count, reply_user) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    SqlVal::Text(format!("bench:{i}")),
                    SqlVal::Text("red".into()),
                    SqlVal::Text("satori-qq".into()),
                    SqlVal::Text("red:bot".into()),
                    SqlVal::Text("bot".into()),
                    SqlVal::Text(format!("group-{}", i % 40)),
                    SqlVal::Text(format!("group-{}", i % 40)),
                    SqlVal::Text(format!("u{}", i % 500)),
                    SqlVal::Text(format!("m{i}")),
                    SqlVal::Text(text),
                    SqlVal::Text("{}".into()),
                    SqlVal::Int(1_798_000_000 + i as i64),
                    SqlVal::Int(1_798_000_000_000 + i as i64),
                    SqlVal::Int(1),
                    SqlVal::Int(0),
                    SqlVal::Int(0),
                    SqlVal::Int(0),
                    SqlVal::Int(0),
                    SqlVal::Int(0),
                    SqlVal::Int(0),
                    SqlVal::Text(String::new()),
                ],
            )?;
        }
        Ok(())
    })
    .expect("seed messages");
    let index = SearchIndex::open_at(&index_path).expect("open search index");
    let started = Instant::now();
    let report = index.sync_pending(&db, 0).expect("sync index");
    let index_ms = started.elapsed().as_secs_f64() * 1000.0;
    let params = SearchParams {
        query: "服务器 迁移".into(),
        limit: 20,
        ..Default::default()
    };
    let cold_start = Instant::now();
    let cold = index.search(&params).expect("cold search");
    let cold_ms = cold_start.elapsed().as_secs_f64() * 1000.0;
    let hot_rounds = 500;
    let hot_start = Instant::now();
    let mut hot_count = 0;
    for _ in 0..hot_rounds {
        let value = index.search(&params).expect("hot search");
        hot_count = value.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    }
    let hot_total_ms = hot_start.elapsed().as_secs_f64() * 1000.0;
    let hot_avg_ms = hot_total_ms / hot_rounds as f64;
    let uniq_seed_start = Instant::now();
    let _ = index
        .search(&SearchParams {
            query: "历史记忆关键词".into(),
            limit: 20,
            ..Default::default()
        })
        .expect("cold unique");
    let _cold_unique_ms = uniq_seed_start.elapsed().as_secs_f64() * 1000.0;
    let out = json!({
        "rows": rows,
        "indexed": report.indexed,
        "index_build_ms": (index_ms * 100.0).round() / 100.0,
        "cold_ms": (cold_ms * 1000.0).round() / 1000.0,
        "hot_avg_ms": (hot_avg_ms * 1000.0).round() / 1000.0,
        "hot_rounds": hot_rounds,
        "speedup_x": if hot_avg_ms > 0.0 { (cold_ms / hot_avg_ms * 10.0).round() / 10.0 } else { 0.0 },
        "count": hot_count,
        "cache": index.search_cache_stats(),
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = cold;
}
