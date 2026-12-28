#!/usr/bin/env python3
"""同库 3M 级统计查询引擎对比：旧 15 条全表聚合 vs 新物化增量层。"""
import json, os, sqlite3, statistics, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DB = Path(os.environ.get('PREFIX', '/data/data/com.termux/files/usr')) / 'tmp' / 'stats-bench' / 'run' / 'data' / 'acumen.db'
OUT = ROOT / 'docs' / 'performance' / 'stats-2.0.0.json'
import sys
DAYS = int(sys.argv[1]) if len(sys.argv) > 1 else 7
now = int(time.time())
since = now - DAYS * 86400
LOGIN = 'red:3373167460'
GROUP = '88083853'
SELF = '3373167460'
D0, D1 = (since + 28800) // 86400, (now + 28800) // 86400
H0, H1 = (since + 28800) // 3600, (now + 28800) // 3600
W = f"timestamp >= ? AND timestamp < ? AND login_id = ? AND group_id = ? AND user_id != ?"
WA = [since, now, LOGIN, GROUP, SELF]
M = "ts >= ? AND ts < ? AND login_id = ? AND group_id = ? AND from_user != ? AND to_user != ?"
MA = [since, now, LOGIN, GROUP, SELF, SELF]
CHARS = "CASE WHEN msg_chars > 0 THEN msg_chars ELSE LENGTH(COALESCE(text,'')) END"
PURE = "CASE WHEN image_count = 0 AND is_anim = 0 AND msg_chars > 0 THEN 1 ELSE 0 END"

legacy = [
    ('total', f"SELECT COUNT(*) FROM messages WHERE {W}", WA),
    ('by_user', f"SELECT user_id, COUNT(*) FROM messages WHERE {W} GROUP BY user_id ORDER BY 2 DESC LIMIT 100", WA),
    ('by_day', f"SELECT date(timestamp,'unixepoch','+8 hours'), COUNT(*) FROM messages WHERE {W} GROUP BY 1", WA),
    ('by_hour', f"SELECT strftime('%H',timestamp,'unixepoch','+8 hours'), COUNT(*) FROM messages WHERE {W} GROUP BY 1", WA),
    ('users_detail', f"SELECT user_id, COUNT(*), SUM({CHARS}), SUM({PURE}), SUM(face_count+is_anim), SUM(CASE WHEN reply_user!='' THEN 1 ELSE 0 END) FROM messages WHERE {W} GROUP BY user_id ORDER BY COUNT(*) DESC LIMIT 100", WA),
    ('mention_given', f"SELECT from_user, COUNT(*) FROM message_mentions WHERE {M} GROUP BY 1 ORDER BY 2 DESC LIMIT 100", MA),
    ('mention_received', f"SELECT to_user, COUNT(*) FROM message_mentions WHERE {M} GROUP BY 1 ORDER BY 2 DESC LIMIT 100", MA),
    ('reply_given', f"SELECT user_id, COUNT(*) FROM messages WHERE {W} AND reply_user!='' GROUP BY 1 ORDER BY 2 DESC LIMIT 100", WA),
    ('reply_received', f"SELECT reply_user, COUNT(*) FROM messages WHERE {W} AND reply_user!='' GROUP BY 1 ORDER BY 2 DESC LIMIT 100", WA),
    ('types', f"SELECT SUM({PURE}), SUM(image_count-is_anim), SUM(is_voice), SUM(is_video), SUM(is_anim), SUM(face_count) FROM messages WHERE {W}", WA),
    ('trend', f"SELECT date(timestamp,'unixepoch','+8 hours'), COUNT(*), SUM({CHARS}), SUM({PURE}), SUM(face_count+is_anim) FROM messages WHERE {W} GROUP BY 1 ORDER BY 1", WA),
    ('trend_mentions', f"SELECT date(ts,'unixepoch','+8 hours'), COUNT(*) FROM message_mentions WHERE {M} GROUP BY 1", MA),
    ('trend_replies', f"SELECT date(timestamp,'unixepoch','+8 hours'), COUNT(*) FROM messages WHERE {W} AND reply_user!='' GROUP BY 1", WA),
    ('trend_types', f"SELECT date(timestamp,'unixepoch','+8 hours'), SUM({PURE}), SUM(image_count-is_anim), SUM(is_voice), SUM(is_video), SUM(is_anim), SUM(face_count) FROM messages WHERE {W} GROUP BY 1 ORDER BY 1", WA),
    ('bans_x5', "SELECT user_id, operator_id, time, duration FROM member_bans WHERE guild_id=? AND time>=? ORDER BY user_id, time LIMIT 20000", [GROUP, since - 7*86400]),
]
new = [
    ('agg_facts', "SELECT COALESCE(group_id,''),COALESCE(user_id,''),day,SUM(cnt),SUM(chars),SUM(text_cnt),SUM(image_cnt),SUM(voice_cnt),SUM(video_cnt),SUM(anim_cnt),SUM(face_cnt),SUM(reply_cnt) FROM stats_daily_agg WHERE login_id=? AND group_id=? AND user_id!=? AND day>=? AND day<=? GROUP BY 1,2,3", [LOGIN, GROUP, SELF, D0, D1]),
    ('agg_hour', "SELECT hour,SUM(cnt) FROM stats_hour_agg WHERE login_id=? AND group_id=? AND hour>=? AND hour<=? GROUP BY hour", [LOGIN, GROUP, H0, H1]),
    ('mentions', f"SELECT ts, COALESCE(group_id,''), COALESCE(message_id,''), from_user, to_user FROM message_mentions WHERE {M}", MA),
    ('reply_agg', "SELECT COALESCE(user_id,''), SUM(cnt) FROM stats_reply_agg WHERE login_id=? AND group_id=? AND day>=? AND day<=? GROUP BY 1", [LOGIN, GROUP, D0, D1]),
    ('bans', "SELECT user_id, operator_id, time, duration FROM member_bans WHERE guild_id=? AND time>=? AND time<? ORDER BY user_id, time LIMIT 20000", [GROUP, since - 7*86400, now]),
    ('boundary_day', f"SELECT COALESCE(group_id,''), COALESCE(user_id,''), COUNT(*), SUM({CHARS}) FROM messages WHERE {W} AND timestamp >= ? AND timestamp < ? GROUP BY 1,2", WA + [D1*86400-28800, now]),
]

def bench(con, queries, runs=5):
    totals = []
    detail = {}
    for _ in range(runs):
        t0 = time.perf_counter()
        for name, sql, args in queries:
            t = time.perf_counter()
            con.execute(sql, args).fetchall()
            detail[name] = round((time.perf_counter() - t) * 1000, 2)
        totals.append((time.perf_counter() - t0) * 1000)
    return {'median_ms': round(statistics.median(totals), 2), 'runs_ms': [round(x, 2) for x in totals], 'queries_ms': detail}

def main():
    con = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    count = con.execute('SELECT COUNT(*) FROM messages').fetchone()[0]
    agg = con.execute('SELECT COUNT(*), SUM(cnt) FROM stats_daily_agg').fetchone()
    l = bench(con, legacy)
    n = bench(con, new)
    # 冷缓存：清 SQLite page cache 后再各跑一次
    con.close()
    con = sqlite3.connect(f'file:{DB}?mode=ro', uri=True)
    con.execute('PRAGMA cache_size=1')
    lc = sum((lambda t, q, a: (con.execute(q, a).fetchall(), time.perf_counter() - t)[1])(time.perf_counter(), q, a) for _, q, a in legacy) * 1000
    nc = sum((lambda t, q, a: (con.execute(q, a).fetchall(), time.perf_counter() - t)[1])(time.perf_counter(), q, a) for _, q, a in new) * 1000
    con.close()
    result = {
        'messages': count, 'agg_rows': agg[0], 'agg_messages': agg[1], 'window_days': DAYS,
        'legacy_full_scan': l, 'aggregate_engine': n,
        'speedup_warm_x': round(l['median_ms'] / n['median_ms'], 1),
        'cold_cache': {'legacy_ms': round(lc, 2), 'aggregate_ms': round(nc, 2), 'speedup_x': round(lc / nc, 1)},
        'end_to_end_note': '端到端 !统计 7 另含事件分发、worker 往返与 news.items 依赖探测；物化引擎实测 host stats_query 76–92ms（日志 stats command: query）。',
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    print(json.dumps(result, ensure_ascii=False, indent=2))

if __name__ == '__main__':
    main()
