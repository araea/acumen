"""Server-rendered UI. Escape all data at the point it enters the page."""
from html import escape
from urllib.parse import urlencode
import json

import store as s

E = lambda v: escape(str(v), quote=True) if v is not None else ''
D = lambda v: E(v) if v not in (None, '') else '未提供'
ICONS = {
    'today': '<rect x="4" y="6" width="16" height="15" rx="3"/><path d="M8 3v5m8-5v5M4 11h16m-12 4h3"/>',
    'history': '<path d="M3 11a9 9 0 1 1 2.7 7.4M3 5v6h6m3-4v6l4 2"/>',
    'maintain': '<path d="m14 7 3 3 4-4c1 5-2 8-6 8l-7 7-4-4 7-7c0-4 3-7 7-6Z"/>',
    'brand': '<rect x="4" y="3" width="16" height="18" rx="3"/><path d="M8 8h8m-8 4h8m-8 4h5"/>',
    'right': '<path d="m9 6 6 6-6 6"/>', 'back': '<path d="m11 5-7 7 7 7m-7-7h16"/>',
    'sync': '<path d="M3 12a9 9 0 0 1 16-5l2 2m0-6v6h-6m6 3a9 9 0 0 1-16 5l-2-2m0 6v-6h6"/>',
    'check': '<path d="m5 12 4 4L19 6"/>',
}


def icon(name):
    return ('<svg class="icon" aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" '
            'stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">' + ICONS[name] + '</svg>')


def link(path, arg=None, fragment=''):
    q = urlencode({k: v for k, v in (arg or {}).items() if v not in ('', None)})
    return path + ('?' + q if q else '') + fragment


def form_open(path, csrf, back='', extra=''):
    return f'<form method="post" action="{E(path)}" {extra}>{hidden("csrf", csrf)}{hidden("back", back) if back else ""}'


def hidden(name, value):
    return f'<input type="hidden" name="{E(name)}" value="{E(value)}">'


def btn(label, cls='tonal', attrs=''):
    return f'<button type="submit" class="button {cls}" {attrs}>{E(label)}</button>'


def input_field(label, name, value='', *, type='text', attrs='', hint=''):
    return (f'<label class="field"><span>{E(label)}</span><input type="{E(type)}" name="{E(name)}" value="{E(value)}" {attrs}>'
            + (f'<small>{E(hint)}</small>' if hint else '') + '</label>')


def select(label, name, opts, value='', attrs=''):
    rows = ''.join(f'<option value="{E(key)}"{" selected" if key == value else ""}>{E(v)}</option>' for key, v in opts.items())
    return f'<label class="field"><span>{E(label)}</span><select name="{E(name)}" {attrs}>{rows}</select></label>'


def layout(title, body, session=None, tab='', notice=''):
    nav = ''
    account = ''
    if session:
        tabs = {'today': ('/', '今日'), 'history': ('/history', '历史')}
        if session.role == 'maintainer':
            tabs['maintain'] = ('/maintain', '维护')
        current = ' aria-current="page"'
        nav = '<nav aria-label="主导航" class="nav">' + ''.join(
            f'<a href="{path}"{current if name == tab else ""}>'
            f'<span class="nav-mark">{icon(name)}</span><span>{label}</span></a>'
            for name, (path, label) in tabs.items()) + '</nav>'
        account = (f'<span class="account">{E(session.user)} · {"维护者" if session.role == "maintainer" else "只读"}</span>'
                   + form_open('/logout', session.csrf) + btn('退出', 'text') + '</form>')
    return f'''<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>{E(title)} · 排序单台账</title><meta name="theme-color" content="#f6f9ff" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#111827" media="(prefers-color-scheme: dark)">
<link rel="stylesheet" href="/assets/app.css"><link rel="manifest" href="/manifest.webmanifest"><link rel="icon" href="/assets/icon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/assets/icon-192.png"><script src="/assets/app.js" defer></script></head>
<body{' data-private' if session else ''}><a class="skip" href="#main">跳到主要内容</a>
<header class="app-bar"><div class="bar-inner"><a class="brand" href="/">{icon('brand')}<span>排序单台账</span></a><div class="bar-actions">{account}</div></div></header>
<div class="shell">{nav}<main id="main" tabindex="-1">{f'<p class="notice" role="status">{E(notice)}</p>' if notice else ''}{body}</main></div></body></html>'''


def login(message=''):
    return layout('登录', f'''<section class="panel login"><p class="eyebrow">仓库 · 排序记录</p><h1>登录台账</h1>
<p class="muted">仅限获准人员。请使用台账账号，不要输入仓库网页账号。</p>
{f'<p role="alert" class="notice warning">{E(message)}</p>' if message else ''}
<form method="post" action="/login" class="fields one">
{input_field('账号', 'user', attrs='autocomplete="username" required maxlength="48"')}
{input_field('密码', 'password', type='password', attrs='autocomplete="current-password" required maxlength="256"')}
{btn('登录', 'filled')}</form></section>''')


def sync_badge(state, refresh):
    at = s.display_time(state['success_at']) if state['success_at'] else '还没有成功同步'
    msg = '数据可能不是最新' if state['stale'] else '最近一轮分页查询已完成'
    if state['stale'] and state['success_at']:
        msg += '，下方保留已同步记录。'
    issue = f'<div>{E(state["issue"])}</div>' if state['issue'] else ''
    skipped = (f'<div>最近一轮有 {int(state["skipped"])} 条无稳定 ID 或内容冲突，未入账。</div>'
               if state['skipped'] else '')
    return (f'<aside class="sync {"warning" if state["stale"] or skipped else ""}" aria-label="仓库同步状态">{icon("sync")}<div>'
            f'<strong>{msg}</strong><div>最近成功同步：{at}（上海时间）</div>{issue}{skipped}</div>'
            f'<a class="button text sync-refresh" href="{E(refresh)}" aria-label="刷新页面数据">刷新</a></aside>')


def quantities(item):
    values = [f'{E(q)} <span>{E(u)}</span>' for u, q in item['units'].items()]
    if item['missing_quantity']:
        values.append('数量未提供' + ('（部分）' if item['units'] else ''))
    if item['missing_unit']:
        values.append('另有单位未提供' if len(values) else '单位未提供')
    return ' · '.join(values) if values else '—'


def category_cards(result, path, args):
    cards = []
    for code, name in s.CATEGORIES.items():
        item = result['categories'][code]
        active = args.get('category') == code
        url = link(path, {**args, 'category': '' if active else code, 'page': None}, '#orders')
        cards.append(f'''<a class="category {'chosen' if active else ''}" href="{E(url)}"{' aria-current="true"' if active else ''}>
<span class="category-name">{name}{' <small>已筛选</small>' if active else ''}</span><span class="category-number">{item['orders']} <small>单</small></span>
<span class="category-quantity">{quantities(item)}</span>{icon('right')}</a>''')
    return '<div class="category-grid">' + ''.join(cards) + '</div>'


def today(result, confirmed, shown, state, date, rows, f, args, session, notice):
    count = str(result['total']) if not state['stale'] or result['total'] else '—'
    pending = str(result['pending']) if not state['stale'] or result['total'] else '—'
    pending_link = link('/', {'status': None if f['status'] == 'unconfirmed' else 'unconfirmed'}, '#orders')
    confirmed_url = link('/history', {'basis': 'confirmed', 'anchor': date})
    body = f'''<section class="page-heading"><p class="eyebrow">仓库 · 排序记录</p><h1>今日</h1><p>{E(date)} <span class="muted">· 上海时间</span></p></section>
{sync_badge(state, link('/', args))}
<div class="metric-grid">
<section class="metric total"><span>今日已记录总单数</span><strong>{count}</strong><span>出单 · 按创建日期</span></section>
<a class="metric pending" href="{E(pending_link)}"{' aria-current="true"' if f['status'] == 'unconfirmed' else ''}><span>待确认排序 {icon('right')}</span><strong>{pending}</strong><span>今日出单中尚未确认</span></a>
<a class="metric" href="{E(confirmed_url)}"><span>今日确认排序 {icon('right')}</span><strong>{confirmed['total']}</strong><span>实际排序 · 按确认日期</span></a></div>
<section class="section" aria-labelledby="parts"><div class="section-title"><h2 id="parts">零件分类</h2><span class="muted">今日出单 · 按创建日期</span></div>
<p class="hint">跨类单可出现在多类，总单数只计一次。按单位分别汇总已知数量。</p>{category_cards(result, '/', args)}</section>
{order_list('/', rows, shown, f, args, session, state=state)}'''
    return layout('今日', body, session, 'today', notice)


def history(result, rows, suppliers, f, args, session, notice):
    status_opts = {'': '全部状态', **s.STATUSES}
    export = ''
    if session.role == 'maintainer':
        export = f'<a class="button tonal" href="{E(link("/export.csv", args))}">导出筛选结果 CSV</a>'
    category_stats = ''.join(f'<li><span>{name}</span><strong>{item["orders"]} 单</strong><span>{quantities(item)}</span></li>'
                             for code, name in s.CATEGORIES.items() if (item := result['categories'][code])['orders'])
    body = f'''<section class="page-heading"><p class="eyebrow">按日期与单据查找</p><h1>历史</h1><p class="muted">所有日期使用上海时间。</p></section>
<form method="get" action="/history" class="panel fields filters" aria-label="历史筛选">
{select('统计口径', 'basis', s.BASIS, f['basis'])}
{select('日期范围', 'preset', {'day':'按日','week':'按周（周一至周日）','month':'按月','custom':'自选日期'}, f['preset'], 'data-preset')}
{input_field('选择日期', 'anchor', f['anchor'], type='date', attrs='data-anchor')}
{input_field('开始日期', 'start', f['start'], type='date', attrs='data-custom')}{input_field('结束日期', 'end', f['end'], type='date', attrs='data-custom')}
{input_field('搜索单据号、看板号或物料编码', 'q', f['q'], type='search', attrs='maxlength="128"')}
{select('零件分类', 'category', {'': '全部分类', **s.CATEGORIES}, f['category'])}
{select('供应商', 'supplier', {'': '全部供应商', **{x: x for x in suppliers}}, f['supplier'])}
{select('状态', 'status', status_opts, f['status'])}
<div class="form-actions">{btn('查询', 'filled')}<a class="button text" href="/history">重置</a></div></form>
<section class="section report"><div class="section-title"><div><h2>{E(s.BASIS[f['basis']])}</h2>
<p class="muted">{E(f['start'] + (' 至 ' + f['end'] if f['start'] != f['end'] else '')) if f['basis'] != 'undated' else '包含历史中所有缺少创建时间的单据'} · {result['total']} 单（已去重）</p></div>{export}</div>
{f'<ul class="report-list">{category_stats}</ul>' if category_stats else ''}</section>
{order_list('/history', rows, result, f, args, session)}'''
    return layout('历史', body, session, 'history', notice)


def states(row):
    confirmed = bool(row['confirmed_at'])
    wh = row['warehouse_state'] or 'unverified'
    return (f'<span class="badge {"ok" if confirmed else "wait"}">{"已确认排序" if confirmed else "待确认排序"}</span> '
            f'<span class="badge {"ok" if wh == "shipped" else ""}">{s.WAREHOUSE[wh]}</span>')


def order_list(path, rows, result, f, args, session, state=None):
    active = [s.CATEGORIES[f['category']] if f['category'] else '', s.STATUSES[f['status']] if f['status'] else '']
    back = link(path, args, '#orders')
    can_write = session.role == 'maintainer'
    can_batch = can_write and any(r['confirmed_at'] is None for r in rows)
    selection = (form_open('/confirm', session.csrf, back, 'id="batch" class="form-actions"')
                 + btn('确认选中的单', 'filled') + '<span class="muted">仅确认实物已完成排序的单。</span></form>') if can_batch else ''
    clear = (f'<a class="button text" href="{E(link(path, {**args, "category": None, "status": None, "page": None}, "#orders"))}">清除分类和状态筛选</a>'
             if any(active) else '')
    count = '无已记录结果' if state and state['stale'] and not result['total'] else f'{result["total"]} 单'
    out = [f'<section class="section" id="orders" tabindex="-1" aria-labelledby="orders-title"><div class="section-title"><h2 id="orders-title">单据 · {count}</h2>{clear}</div>']
    if any(active):
        out.append(f'<p class="selected-label">当前筛选：{E(" / ".join(x for x in active if x))}</p>')
    if rows:
        out.append('<p class="hint">仓库状态为单据最后一次核实的结果；不因单据从列表消失而改变。</p>')
    out.append(selection)
    if not rows:
        msg = '此页没有单据。' if f['page'] > 1 else '没有符合条件的已记录单据。'
        if state and not state['success_at']:
            msg = '尚未得到仓库的完整同步结果；不能判断今天是否有出单。'
        elif state and state['stale']:
            msg += ' 数据可能不是最新。'
        out.append(f'<p class="panel empty">{msg}</p>')
    else:
        pick = '<th scope="col" class="pick" aria-label="选择单据">选</th>' if can_batch else ''
        out.append(f'''<table class="orders" role="table" aria-label="单据清单"><thead role="rowgroup"><tr role="row">{pick}
<th scope="col">单据 / 看板号</th><th scope="col">供应商</th><th scope="col">分类</th><th scope="col">{('确认时间' if f['basis']=='confirmed' else '创建时间')}</th><th scope="col">状态</th></tr></thead>''')
        previous = None
        for row in rows:
            id_ = row['id']
            col = 'confirmed_at' if f['basis'] == 'confirmed' else 'shown_created_at'
            day = s.display_time(row[col], '%Y-%m-%d')
            group = ('待确认排序' if not row['confirmed_at'] else '已确认排序') if path == '/' else day
            if group != previous:
                n = 6 if can_batch else 5
                out.append(('</tbody>' if previous else '') + f'<tbody role="rowgroup"><tr class="group" role="row"><th role="cell" colspan="{n}">{E(group)}</th></tr>')
                previous = group
            labels = set((row['categories'] or 'unknown').split(','))
            cats = '、'.join(name for key, name in s.CATEGORIES.items() if key in labels)
            number = row['shown_doc_no'] or row['shown_kanban'] or (f'服务端 ID {row["server_id"]}' if row['server_id'] else '未提供编号')
            second = f'<span class="muted">看板号：{D(row["shown_kanban"])}</span>' if row['shown_doc_no'] else ''
            detail = link(f'/doc/{id_}', {'back': back})
            control = f'<input type="checkbox" form="batch" name="id" value="{id_}" aria-label="选择 {E(number)}">' if not row['confirmed_at'] else ''
            out.append(f'''<tr role="row" class="order">
{f'<td role="cell" class="pick">{control}</td>' if can_batch else ''}
<td role="cell" class="order-id"><a href="{E(detail)}">{E(number)} {icon('right')}</a>{second}</td>
<td role="cell">{D(row['shown_supplier'])}</td><td role="cell">{E(cats)}</td>
<td role="cell" class="date">{E(s.display_time(row[col], '%m-%d %H:%M:%S' if path == '/' else '%Y-%m-%d %H:%M:%S'))}</td>
<td role="cell" class="order-state">{states(row)}</td></tr>''')
        out.append('</tbody></table>')
    page = f['page']
    prev = f'<a class="button tonal" href="{E(link(path, {**args, "page": page-1}, "#orders"))}">上一页</a>' if page > 1 else ''
    nxt = f'<a class="button tonal" href="{E(link(path, {**args, "page": page+1}, "#orders"))}">下一页</a>' if page*s.PAGE < result['total'] else ''
    if prev or nxt:
        out.append(f'<nav class="pagination" aria-label="单据分页">{prev}<span>第 {page} 页</span>{nxt}</nav>')
    return ''.join(out) + '</section>'


def props(pairs):
    return '<dl class="props">' + ''.join(f'<div><dt>{E(k)}</dt><dd>{v}</dd></div>' for k, v in pairs) + '</dl>'


def header_fields(fields=None):
    fields = fields or {}
    def t(key):
        return s.display_time(fields[key], '%Y-%m-%dT%H:%M:%S') if fields.get(key) else ''
    return (''.join(input_field(s.HEADER[k], k, fields.get(k), attrs='maxlength="128"') for k in ('doc_no', 'kanban', 'supplier'))
            + select('看板类型', 'kind', {'': '未提供 / 不覆盖', 'SOG': 'SOG', 'SOO': 'SOO'}, fields.get('kind') or '')
            + ''.join(input_field(s.HEADER[k]+'（上海时间）', k, t(k), type='datetime-local', attrs='step="1"') for k in ('created_at', 'demand_at')))


def line_fields(line=None):
    line = line or {}
    return (input_field('稳定明细行号', 'line_id', line.get('line_id'), attrs='maxlength="72" required' + (' readonly' if line else ''), hint='同一张单中相同行号会更新原明细。')
            + input_field('物料编码', 'code', line.get('code'), attrs='maxlength="128"')
            + input_field('物料名称', 'name', line.get('name'), attrs='maxlength="128"')
            + input_field('数量', 'qty', line.get('qty'), attrs='inputmode="decimal" maxlength="24"', hint='未知请留空，不要填 0。')
            + input_field('单位', 'unit', line.get('unit'), attrs='maxlength="24"')
            + select('本行分类', 'category_override', {'': '按精确映射自动归类', **s.CATEGORIES}, line.get('category_override') or ''))


def records(audit):
    out = []
    fields = {'confirmed_at':'确认时间','confirmed_by':'确认人','ref':'纸本编号','code':'物料编码','name':'物料名称',
              'qty':'数量','unit':'单位','line_id':'行号','category_override':'本行分类','category':'分类',
              'mapping_kind':'映射方式','value':'映射值', **s.HEADER}
    def description(raw):
        if not raw:
            return '—'
        values = json.loads(raw)
        pairs = []
        for k, v in values.items():
            if k not in fields or v is None:
                continue
            if k.endswith('_at'):
                v = s.display_time(v)
            elif k in ('category', 'category_override'):
                v = s.CATEGORIES.get(v, v)
            elif k == 'mapping_kind':
                v = '物料编码' if v == 'code' else '确认别名'
            pairs.append(f'{fields[k]}：{v}')
        return E('；'.join(pairs)) or '—'
    for row in audit:
        out.append(f'''<li><strong>{s.ACTIONS[row['action']]}</strong> · {E(row['actor'])} · <time datetime="{E(row['at'])}">{s.display_time(row['at'])}</time>
<div>原记录：{description(row['before'])}</div><div>变更后：{description(row['after'])}</div></li>''')
    return '<ol class="audit">' + ''.join(out) + '</ol>' if out else '<p class="muted">还没有人工操作记录。</p>'


def detail(row, lines, audit, revision, back, session, notice):
    doc = s.public_doc(row)
    id_ = row['id']
    path = f'/doc/{id_}'
    current = link(path, {'back': back})
    can_write = session.role == 'maintainer'
    confirm = ''
    if can_write:
        if row['confirmed_at']:
            confirm = (form_open('/undo', session.csrf, current) + hidden('id', id_) + hidden('expected', revision)
                       + btn('撤销排序确认', 'tonal') + '</form>')
        else:
            confirm = (form_open('/confirm', session.csrf, current) + hidden('id', id_)
                       + btn('确认实物已排序', 'filled') + '</form>')
    pairs = []
    for k, label in s.HEADER.items():
        v = doc[k]
        value = E(s.display_time(v)) if k.endswith('_at') else D(v)
        if k in ('doc_no', 'kanban') and v:
            value += f' <button type="button" class="button text copy" data-copy="{E(v)}" hidden>复制<span class="sr-only">{label}</span></button>'
        tag = ' <span class="badge">人工</span>' if v and k in doc['manual_fields'] else ''
        pairs.append((label, value + tag))
    pairs += [('服务端单据 ID', D(doc['server_id'])), ('仓库状态（最后核实）', s.WAREHOUSE[doc['warehouse_state'] or 'unverified']), ('首次记录', s.display_time(doc['first_seen_at'])),
              ('最后一次在仓库列表看到', s.display_time(doc['last_seen_at'])), ('列表最近一次状态码', D(doc['outbound_code']))]
    body = f'''<div class="form-actions"><a class="button text" href="{E(back)}">{icon('back')} 返回单据列表</a></div>
<section class="page-heading"><p class="eyebrow">单据详情</p><h1>{D(doc['doc_no'] or doc['kanban'] or doc['server_id'])}</h1>
<div class="badges">{states(row)}</div></section>
<section class="panel section"><div class="section-title"><h2>实际排序</h2>{confirm}</div>
{props([('确认人', D(row['confirmed_by'])), ('确认时间（上海）', s.display_time(row['confirmed_at']))])}<p class="hint">排序确认只记台账，不会修改仓库；与是否已出库相互独立。</p></section>
<section class="panel section"><h2>单据信息</h2><p>来源：{'仓库只读列表' if doc['source'] == 'warehouse' else '人工 · 纸本补录'}</p>{props(pairs)}</section>
<section class="section" aria-labelledby="lines-title"><h2 id="lines-title">物料明细</h2>'''
    if not lines:
        body += '<p class="panel empty">物料、数量和单位未提供。获准的仓库接口目前仅提供单据头。</p>'
    for line in lines:
        body += f'''<article class="panel line"><div class="section-title"><h3>{D(line['name'] or line['code'])}</h3><span class="badge">{s.CATEGORIES[line['category']]}</span></div>
{props([('物料编码', D(line['code'])), ('物料名称', D(line['name'])), ('数量', D(line['qty'])), ('单位', D(line['unit'])), ('稳定行号', D(line['line_id'])), ('数据来源', '人工补录' if line['source']=='manual' else '仓库')])}'''
        if can_write and line['source'] == 'manual':
            body += ('<details><summary>修正这条明细</summary>' + form_open(path+'/line', session.csrf, current, 'class="fields"')
                     + line_fields(line) + f'<div class="form-actions">{btn("保存明细", "filled")}'
                     + btn('移除这条明细', 'text', f'formaction="{E(path+"/remove")}" data-remove') + '</div></form></details>')
        body += '</article>'
    if can_write:
        body += ('<details class="panel section" id="add-line"><summary>补录物料明细</summary>'
                 + form_open(path+'/line', session.csrf, current+'#add-line', 'class="fields"') + line_fields()
                 + btn('保存明细', 'filled') + '</form></details>')
        body += ('<details class="panel section"><summary>修正单据头</summary><p class="hint">只填写需要覆盖的值。清空一项并保存，会恢复首次纸本值或最新仓库值，修正有留痕。</p>'
                 + form_open(path+'/header', session.csrf, current, 'class="fields"') + header_fields(json.loads(row['manual_fields'] or '{}'))
                 + btn('保存人工修正', 'filled') + '</form></details>')
    body += '</section><section class="section"><h2>确认与纠正记录</h2><p class="hint">显示最近 100 条；旧记录仍保留在数据库。</p>' + records(audit) + '</section>'
    return layout('单据详情', body, session, 'history' if back.startswith('/history') else ('maintain' if back.startswith('/maintain') else 'today'), notice)


def maintain(mappings, audit, session, notice):
    mapping_kind = {'code': '物料编码', 'alias': '确认别名（名称全等）'}
    category = {'': '删除该映射', **{k: v for k, v in s.CATEGORIES.items() if k != 'unknown'}}
    cards = ''.join(f'''<li><strong>{E(row['value'])}</strong><span>{mapping_kind[row['kind']]} · {s.CATEGORIES[row['category']]}</span>
{form_open('/maintain/mapping', session.csrf)}{hidden('kind',row['kind'])}{hidden('value',row['value'])}{hidden('category','')}{btn('删除映射','text', 'data-remove')}</form></li>''' for row in mappings)
    body = f'''<section class="page-heading"><p class="eyebrow">维护者工作区</p><h1>维护</h1><p>人工操作只保存到本机台账，不回写仓库。</p></section>
<div class="maintenance">
<section class="panel"><h2>补录纸本单据</h2><p class="hint">先保存单据头，再补录物料。时间和数量未知时请留空；不要重复补录已经采集的单据。</p>
{form_open('/maintain/new',session.csrf, extra='class="fields"')}{input_field('纸本唯一编号', 'ref', attrs='required maxlength="128"')}
{header_fields()}{btn('保存纸本单据','filled')}</form></section>
<section class="panel"><h2>零件分类映射</h2><p class="hint">匹配顺序：单行指定、物料编码、确认别名。精确匹配，不做前后段猜测；更新会重新分类历史明细。</p>
{form_open('/maintain/mapping',session.csrf, extra='class="fields"')}{select('精确匹配字段','kind',mapping_kind)}
{input_field('编码或确认别名','value',attrs='required maxlength="128"')}{select('归入分类','category',category,'door')}
{btn('保存映射','filled')}</form>
{f'<ul class="report-list map-list">{cards}</ul>' if cards else '<p class="muted">尚未维护映射。</p>'}</section></div>
<section class="section"><h2>最近分类修正记录</h2>{records(audit)}</section>'''
    return layout('维护', body, session, 'maintain', notice)
