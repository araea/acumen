"""SQLite model and report rules; all timestamps in storage are UTC, second precision."""
from contextlib import contextmanager
from datetime import date, datetime, time, timedelta, timezone
from decimal import Decimal
import json
from pathlib import Path
import re
import sqlite3
import stat
from zoneinfo import ZoneInfo

SH = ZoneInfo('Asia/Shanghai')
CATEGORIES = dict(zip(('door', 'rear-front', 'rear-rear', 'front-front', 'fog', 'unknown'),
                      ('门下装饰板', '后轮眉前段', '后轮眉后段', '前轮眉前段', '雾灯', '待归类')))
STATUSES = {'unconfirmed': '待确认排序', 'confirmed': '已确认排序', 'shipped': '仓库已出库',
            'pending': '仓库待出库', 'unverified': '仓库状态未核实'}
WAREHOUSE = {'pending': '仓库待出库', 'shipped': '仓库已出库', 'unverified': '仓库状态未核实'}
HEADER = {'doc_no': '单据号', 'kanban': '看板号', 'supplier': '供应商', 'kind': '看板类型',
          'created_at': '创建时间', 'demand_at': '需求时间'}
BASIS = {'created': '出单 · 按创建日期', 'confirmed': '实际排序 · 按确认日期', 'undated': '创建时间未提供'}
ACTIONS = {'create': '补录纸本', 'header': '修正单据头', 'line': '补录／修正明细', 'remove': '移除补录明细',
           'confirm': '确认实际排序', 'undo': '撤销排序确认', 'mapping': '维护分类映射'}
PAGE = 30


class Invalid(ValueError):
    pass


def now():
    return datetime.now(timezone.utc)


def stamp(dt):
    return dt.astimezone(timezone.utc).isoformat(timespec='seconds').replace('+00:00', 'Z')


def display_time(value, fmt='%Y-%m-%d %H:%M:%S'):
    return datetime.fromisoformat(value).astimezone(SH).strftime(fmt) if value else '未提供'


def local_stamp(value):
    if not value:
        return None
    try:
        if not re.fullmatch(r'20\d\d-\d\d-\d\dT\d\d:\d\d(?::\d\d)?', value):
            raise ValueError
        return stamp(datetime.fromisoformat(value).replace(tzinfo=SH))
    except ValueError:
        raise Invalid('请填写有效的上海时间（2000–2099 年）。') from None


def date_arg(s):
    try:
        if not re.fullmatch(r'20\d\d-\d\d-\d\d', s):
            raise ValueError
        return date.fromisoformat(s)
    except ValueError:
        raise Invalid('日期格式应为 YYYY-MM-DD（2000–2099 年）。') from None


def text(value, maxlen=128):
    value = value.strip()
    if len(value) > maxlen or any(ord(c) < 32 or 127 <= ord(c) < 160 for c in value):
        raise Invalid(f'字段最多 {maxlen} 字，且不能含控制字符。')
    return value or None


def private(path, is_dir=False):
    meta = Path(path).lstat()
    if not (stat.S_ISDIR(meta.st_mode) if is_dir else stat.S_ISREG(meta.st_mode)) or meta.st_mode & 0o077:
        raise Invalid('台账目录须私有（0700），文件须私有（0600），不接受符号链接。')


def checked_db(path):
    private(path.parent, True)
    private(path)
    return path


@contextmanager
def connect(path, write=False, version=True):
    # Never implicitly create a database. Start a snapshot for consistent counts and rows.
    db = sqlite3.connect(path.absolute().as_uri() + '?mode=rw', uri=True, timeout=5)
    db.row_factory = sqlite3.Row
    try:
        db.execute('PRAGMA foreign_keys=ON')
        db.execute('PRAGMA synchronous=FULL')
        if version and db.execute('PRAGMA user_version').fetchone()[0] != 1:
            raise Invalid('数据库版本不受支持；请先执行迁移说明。')
        db.execute('BEGIN IMMEDIATE' if write else 'BEGIN')
        yield db
        db.commit()
    finally:
        db.close()


def init(path):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    private(path.parent, True)
    if not path.exists():
        path.touch(mode=0o600, exist_ok=False)
    private(path)
    # Schema installation is transactional. Future upgrades add a new versioned migration here.
    db = sqlite3.connect(path)
    try:
        version = db.execute('PRAGMA user_version').fetchone()[0]
        if version == 0:
            db.execute('PRAGMA journal_mode=WAL')
            db.executescript(Path(__file__).with_name('schema.sql').read_text(encoding='utf-8'))
        elif version != 1:
            raise Invalid('数据库版本不受支持。')
    finally:
        db.close()


def date_range(preset, day):
    if preset == 'week':
        start = day - timedelta(days=day.weekday())
        return start, start + timedelta(days=6)
    if preset == 'month':
        start = day.replace(day=1)
        return start, (start + timedelta(days=32)).replace(day=1) - timedelta(days=1)
    return day, day


def filters(args, today, today_only=False):
    start = end = today.isoformat()
    preset = 'day' if today_only else args.get('preset', 'day')
    if preset not in ('day', 'week', 'month', 'custom'):
        raise Invalid('未知日期范围。')
    if not today_only:
        if preset == 'custom':
            start, end = args.get('start', start), args.get('end', end)
        else:
            anchor = date_arg(args.get('anchor', start))
            start, end = (d.isoformat() for d in date_range(preset, anchor))
    start_day, end_day = date_arg(start), date_arg(end)
    if not timedelta(0) <= end_day - start_day <= timedelta(days=3660):
        raise Invalid('日期范围无效，跨度最多约十年。')
    basis = 'created' if today_only else args.get('basis', 'created')
    category, status = args.get('category', ''), args.get('status', '')
    if basis not in BASIS or (category and category not in CATEGORIES) or (status and status not in STATUSES):
        raise Invalid('筛选条件无效。')
    try:
        page = int(args.get('page', '1'))
        if not 1 <= page <= 100000:
            raise ValueError
    except ValueError:
        raise Invalid('页码无效。') from None
    return dict(start=start, end=end, preset=preset, anchor=args.get('anchor', today.isoformat()),
                basis=basis, category=category, status=status, page=page,
                q=text(args.get('q', '')) or '', supplier=text(args.get('supplier', '')) or '')


def criteria(f):
    col = 'confirmed_at' if f['basis'] == 'confirmed' else 'shown_created_at'
    args = []
    if f['basis'] == 'undated':
        clauses = ['d.shown_created_at IS NULL']
    else:
        clauses = [f'd.{col} >= ?', f'd.{col} < ?']
        args = [stamp(datetime.combine(date.fromisoformat(v) + timedelta(days=offset), time(), SH))
                for v, offset in [(f['start'], 0), (f['end'], 1)]]
    if f['supplier']:
        clauses.append('d.shown_supplier=?')
        args.append(f['supplier'])
    if f['category'] == 'unknown':
        clauses.append("(EXISTS (SELECT 1 FROM effective_lines WHERE doc_id=d.id AND category='unknown') "
                       "OR NOT EXISTS (SELECT 1 FROM lines WHERE doc_id=d.id))")
    elif f['category']:
        clauses.append('EXISTS (SELECT 1 FROM effective_lines WHERE doc_id=d.id AND category=?)')
        args.append(f['category'])
    if f['q']:
        clauses.append('(' + ' OR '.join(['instr(lower(d.shown_doc_no),lower(?))>0',
                        'instr(lower(d.shown_kanban),lower(?))>0',
                        'EXISTS (SELECT 1 FROM lines WHERE doc_id=d.id AND instr(lower(code),lower(?))>0)']) + ')')
        args.extend([f['q']] * 3)
    status = f['status']
    if status in ('confirmed', 'unconfirmed'):
        clauses.append('d.confirmed_at IS ' + ('NOT NULL' if status == 'confirmed' else 'NULL'))
    if status:
        if status == 'unverified':
            clauses.append("coalesce(d.warehouse_state,'unverified')='unverified'")
        elif status in ('pending', 'shipped'):
            clauses.append('d.warehouse_state=?')
            args.append(status)
    return ' AND '.join(clauses), args, col


def summary(db, f):
    where, args, _ = criteria(f)
    result = {c: {'orders': 0, 'units': {}, 'missing_quantity': 0, 'missing_unit': 0} for c in CATEGORIES}
    total, pending, prior, seen = 0, 0, None, set()
    for row in db.execute(f'''SELECT d.id,d.confirmed_at,l.category,l.qty,l.unit FROM effective_docs d
                   LEFT JOIN effective_lines l ON l.doc_id=d.id WHERE {where} ORDER BY d.id''', args):
        if prior != row['id']:
            prior, seen = row['id'], set()
            total += 1
            pending += row['confirmed_at'] is None
        category = row['category'] or 'unknown'
        if f['category'] and category != f['category']:
            continue
        item = result[category]
        if category not in seen:
            item['orders'] += 1
            seen.add(category)
        if row['qty'] is None:
            item['missing_quantity'] += 1
        if not row['unit'] and row['qty'] is not None:
            item['missing_unit'] += 1
        if row['qty'] is not None and row['unit']:
            unit = row['unit']
            item['units'][unit] = item['units'].get(unit, Decimal(0)) + Decimal(row['qty'])
    for item in result.values():
        item['units'] = {u: number(v) for u, v in sorted(item['units'].items())}
    return dict(total=total, pending=pending, categories=result)


def number(d):
    s = format(d, 'f')
    return s.rstrip('0').rstrip('.') if '.' in s else s


def order_rows(db, f, paged=True):
    where, args, col = criteria(f)
    query = f'''SELECT d.*, (SELECT group_concat(category,',') FROM
             (SELECT DISTINCT category FROM effective_lines WHERE doc_id=d.id)) AS categories
             FROM effective_docs d WHERE {where}'''
    if paged and f['basis'] == 'created' and f.get('today_only'):
        query += ' ORDER BY d.confirmed_at IS NOT NULL,'
    else:
        query += ' ORDER BY '
    query += f'd.{col} DESC,d.id DESC'
    if paged:
        query += ' LIMIT ? OFFSET ?'
        args.extend([PAGE, (f['page'] - 1) * PAGE])
    return db.execute(query, args)


def public_doc(row):
    fields = json.loads(row['manual_fields'] or '{}')
    shown = {k: row['shown_' + k] for k in HEADER}
    return {**shown, **{k: row[k] for k in ('id', 'source', 'server_id', 'first_seen_at', 'last_seen_at',
                                            'warehouse_state', 'outbound_code', 'confirmed_at', 'confirmed_by')},
            'manual_fields': list(HEADER if row['source'] == 'manual' else fields)}


def fetch_doc(db, doc_id):
    return db.execute('SELECT * FROM effective_docs WHERE id=?', (doc_id,)).fetchone()


def lines(db, doc_id):
    return [dict(row) for row in db.execute('SELECT * FROM effective_lines WHERE doc_id=? ORDER BY line_id', (doc_id,))]


def history(db, doc_id):
    return [dict(row) for row in db.execute('SELECT * FROM audit WHERE doc_id IS ? ORDER BY id DESC LIMIT 100', (doc_id,))]


def audit(db, actor, doc_id, action, before, after, at):
    encode = lambda v: json.dumps(v, ensure_ascii=False) if v is not None else None
    db.execute('INSERT INTO audit(doc_id,at,actor,action,before,after) VALUES(?,?,?,?,?,?)',
               (doc_id, at, actor, action, encode(before), encode(after)))


def header(form):
    h = {k: (local_stamp(form.get(k, '')) if k.endswith('_at') else text(form.get(k, ''))) for k in HEADER}
    if h['kind'] not in (None, 'SOG', 'SOO'):
        raise Invalid('看板类型仅支持 SOG / SOO。')
    return h


def create(db, form, actor, at):
    ref = text(form.get('ref', ''))
    if not ref:
        raise Invalid('请填写纸本唯一编号，用于防止重复补录。')
    h = header(form)
    if not (h['doc_no'] or h['kanban']):
        raise Invalid('单据号和看板号至少填写一项。')
    cur = db.execute('''INSERT INTO docs(source,source_key,doc_no,kanban,supplier,kind,created_at,demand_at,first_seen_at)
                      VALUES('manual',?,?,?,?,?,?,?,?) ON CONFLICT(source_key) DO NOTHING''', ('paper:' + ref, *h.values(), at))
    if not cur.rowcount:
        raise Invalid('这个纸本编号已经存在。请在历史里查找原单，不要重复录入。')
    audit(db, actor, cur.lastrowid, 'create', None, {'ref': ref, **h}, at)
    return cur.lastrowid


def correct(db, doc_id, form, actor, at):
    old = json.loads(fetch_doc(db, doc_id)['manual_fields'] or '{}')
    new = {k: v for k, v in header(form).items() if v is not None}
    if new == old:
        return False
    db.execute('''INSERT INTO header_edits(doc_id,fields) VALUES(?,?)
                  ON CONFLICT(doc_id) DO UPDATE SET fields=excluded.fields''', (doc_id, json.dumps(new, ensure_ascii=False)))
    audit(db, actor, doc_id, 'header', old, new, at)
    return True


def put_line(db, doc_id, form, actor, at, remove=False):
    line_id = text(form.get('line_id', ''), 72)
    if not line_id:
        raise Invalid('请填写不变的明细行号。')
    before = db.execute('SELECT * FROM lines WHERE doc_id=? AND line_id=?', (doc_id, line_id)).fetchone()
    old = dict(before) if before else None
    if old and old['source'] != 'manual':
        raise Invalid('不能改写自动采集的明细。')
    if remove:
        if old is None:
            return False
        db.execute('DELETE FROM lines WHERE doc_id=? AND line_id=?', (doc_id, line_id))
        audit(db, actor, doc_id, 'remove', old, None, at)
        return True
    code, name, unit = [text(form.get(k, ''), 24 if k == 'unit' else 128) for k in ('code', 'name', 'unit')]
    qty = text(form.get('qty', ''), 24)
    if not (code or name):
        raise Invalid('物料编码和物料名称至少填写一项。')
    if qty is not None:
        if not re.fullmatch(r'[0-9]{1,12}(\.[0-9]{1,6})?', qty):
            raise Invalid('数量应为非负数，最多 12 位整数及 6 位小数。')
        qty = number(Decimal(qty))
    override = form.get('category_override') or None
    if override is not None and override not in CATEGORIES:
        raise Invalid('分类无效。')
    new = dict(doc_id=doc_id, line_id=line_id, source='manual', code=code, name=name, qty=qty, unit=unit,
               category_override=override)
    if old == new:
        return False
    db.execute('''INSERT INTO lines VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(doc_id,line_id) DO UPDATE SET
                 code=excluded.code,name=excluded.name,qty=excluded.qty,unit=excluded.unit,
                 category_override=excluded.category_override''', tuple(new.values()))
    audit(db, actor, doc_id, 'line', old, new, at)
    return True


def map_category(db, form, actor, at):
    value = text(form.get('value', ''))
    kind, category = form.get('kind'), form.get('category') or None
    if not value or kind not in ('code', 'alias') or (category is not None and category not in CATEGORIES.keys() - {'unknown'}):
        raise Invalid('请填写精确映射值和有效分类。')
    row = db.execute('SELECT category FROM mappings WHERE kind=? AND value=?', (kind, value)).fetchone()
    before = row[0] if row else None
    if before == category:
        return False
    if category:
        db.execute('INSERT INTO mappings VALUES(?,?,?) ON CONFLICT(kind,value) DO UPDATE SET category=excluded.category',
                   (kind, value, category))
    else:
        db.execute('DELETE FROM mappings WHERE kind=? AND value=?', (kind, value))
    to_info = lambda c: dict(mapping_kind=kind, value=value, category=c) if c else None
    audit(db, actor, None, 'mapping', to_info(before), to_info(category), at)
    return True


def confirmation_revision(db, doc_id):
    return db.execute("SELECT max(id) FROM audit WHERE doc_id=? AND action IN ('confirm','undo')", (doc_id,)).fetchone()[0]


def confirm(db, ids, actor, at, undo=False, expected=None):
    if not ids or len(ids) > 50 or (undo and (len(ids) != 1 or not expected)):
        raise Invalid('请选择 1–50 张要确认的单；撤销请从单据详情操作。')
    count = 0
    for doc_id in set(ids):
        row = fetch_doc(db, doc_id)
        if row is None:
            raise Invalid('所选单据已不可用，请刷新后重试。')
        previous = row['confirmed_at']
        if undo and (not previous or str(confirmation_revision(db, doc_id)) != expected):
            raise Invalid('该确认已变化，请刷新详情后再操作。')
        if bool(previous) == (not undo):
            continue
        after = None if undo else {'confirmed_at': at, 'confirmed_by': actor}
        db.execute('UPDATE docs SET confirmed_at=?,confirmed_by=? WHERE id=?',
                   (at if after else None, actor if after else None, doc_id))
        before = {'confirmed_at': previous, 'confirmed_by': row['confirmed_by']} if previous else None
        audit(db, actor, doc_id, 'undo' if undo else 'confirm', before, after, at)
        count += 1
    return count


def sync_info(db, at, stale_seconds):
    row = db.execute('SELECT through,success_at,attempt_at,issue,skipped FROM sync').fetchone()
    result = dict(row)
    last = row['success_at']
    through = row['through']
    # A list ending before Shanghai midnight has not checked today's orders, even if recent.
    checked_today = bool(through and datetime.fromisoformat(through).astimezone(SH).date() == at.astimezone(SH).date())
    result['stale'] = (not last or bool(row['issue']) or not checked_today
                       or at - datetime.fromisoformat(last) > timedelta(seconds=stale_seconds))
    return result
