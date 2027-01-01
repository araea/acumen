/* 插件详情弹层：配置工作台（搜索/分区定位/只看已修改/高级设置/保存与撤销）、面板、指令速查、管理与高级信息。 */
import { h, Fragment, memo, useState, useRef, useEffect, useLayoutEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy, touchRecent, recentPlugins } from '../core/store.js';
import { openSheet, closeSheet, go } from '../core/router.js';
import { refreshState, pluginById, updateEntries, sectionOf, sectionLabel, sectionIcon, permLabel, catalogById } from '../core/data.js';
import { api } from '../core/api.js';
import { norm, queryTerms, fmtSize, relTime, highlightParts } from '../core/util.js';
import {
  clone, stable, getPath, fieldLabel, choiceLabel, widgetType, fieldIsWide, groupFields, featureDirtyKeys, validateFeature,
  diffSummary, draftConfig, evalDeps,
} from '../domain/schema.js';
import { setFeatureEnabled, installOrUpdate, lockPlugin, rollbackPlugin, removePlugin, permConfirmLines } from '../domain/actions.js';
import { Icon } from '../ui/icons.js';
import { Btn, IconBtn, Chip, Dot, Switch, SearchBox, Empty, Alert, Loading, CopyBtn, Spinner, useMedia } from '../ui/primitives.js';
import { CmdList, extractPoints } from '../ui/cmd.js';
import { FieldCtl, WelcomeGallery } from './config-fields.js';
import { openPanel } from './panel.js';

/* ---------- 草稿生命周期 ---------- */
export function initDrafts(pkg, force) {
  const S = getS();
  const drafts = { ...(S.drafts || {}) }, base = { ...(S.base || {}) };
  const pkgD = { ...(drafts[pkg.id] || {}) }, pkgB = { ...(base[pkg.id] || {}) };
  for (const f of pkg.features || []) {
    const existing = pkgD[f.id], prevBase = pkgB[f.id];
    const dirty = existing !== undefined && prevBase !== undefined && stable(existing) !== stable(prevBase);
    if (!existing || !dirty || force) {
      const merged = draftConfig(pkg, f);
      pkgD[f.id] = clone(merged);
      pkgB[f.id] = clone(merged);
    }
  }
  drafts[pkg.id] = pkgD; base[pkg.id] = pkgB;
  const patch = { drafts, base };
  if (S.fieldErrors) {
    const fe = { ...S.fieldErrors }; let changed = false;
    for (const k of Object.keys(fe)) if (k.startsWith(pkg.id + ':')) { delete fe[k]; changed = true; }
    if (changed) patch.fieldErrors = fe;
  }
  setS(patch);
}

export function openPlugin(id, opts = {}) {
  const data = getS().data;
  const pkg = pluginById(data, id);
  if (!pkg) { toast('没有找到这个插件，可能刚被卸载', 'err'); return; }
  initDrafts(pkg, false);
  setS({ cfg: { q: '', terms: [], dirtyOnly: false, active: '' } });
  touchRecent(id, opts.panel ? { panel: opts.panel } : {});
  openSheet({ type: 'plugin', id, focus: opts.focus || '' });
}

function dirtyKeyOf(pkg, S) {
  const out = [];
  for (const f of pkg.features || []) {
    const ks = featureDirtyKeys(pkg, f.id, S.drafts[pkg.id] && S.drafts[pkg.id][f.id], S.base[pkg.id] && S.base[pkg.id][f.id]);
    if (ks.length) out.push(f.id + ':' + ks.join(','));
  }
  return out.join('|');
}

function scrollToFieldKey(errKey) {
  const key = String(errKey).split(':').pop();
  const el = document.querySelector('[data-field-error="' + (window.CSS && CSS.escape ? CSS.escape(key) : key) + '"]');
  if (el && el.scrollIntoView) el.scrollIntoView({ block: 'center', behavior: 'smooth' });
}

export async function saveDrafts(pkg) {
  const S = getS();
  const pkgId = pkg.id;
  const fids = (pkg.features || []).map((f) => f.id).filter((fid) => featureDirtyKeys(pkg, fid, S.drafts[pkgId] && S.drafts[pkgId][fid], S.base[pkgId] && S.base[pkgId][fid]).length > 0);
  if (!fids.length) { toast('没有需要保存的修改'); return; }
  const errors = {}, workings = {}; let bad = false;
  for (const fid of fids) {
    const r = validateFeature(pkg, fid, S.drafts[pkgId][fid], S.base[pkgId][fid]);
    for (const k of Object.keys(r.errors)) { errors[pkgId + ':' + fid + ':' + k] = r.errors[k]; bad = true; }
    workings[fid] = r.working;
  }
  if (bad) {
    setS({ fieldErrors: { ...(S.fieldErrors || {}), ...errors } });
    const first = Object.keys(errors)[0];
    toast('请先修正标出的字段：' + errors[first], 'err');
    setTimeout(() => scrollToFieldKey(first), 60);
    return;
  }
  const before = {};
  let lastReport = null;
  for (const fid of fids) {
    const working = workings[fid];
    const replace_keys = Object.keys(working).filter((k) => Array.isArray(working[k]) || (working[k] && typeof working[k] === 'object'));
    const feat = (pkg.features || []).find((f) => f.id === fid);
    before[fid] = clone((feat && feat.config) || {});
    let res;
    try { res = await withBusy(() => api('/api/plugins/' + encodeURIComponent(fid) + '/config', { method: 'POST', body: { config: working, replace_keys } })); }
    catch (e) { toast('保存失败：' + (e.message || e), 'err'); return; }
    lastReport = res && res.report;
    if (res && res.ok === false) {
      const fe = { ...(getS().fieldErrors || {}) };
      const list = (res.report && res.report.errors) || [];
      for (const er of list) fe[pkgId + ':' + fid + ':' + er.key] = er.message;
      setS({ fieldErrors: fe });
      toast('配置校验未通过，未保存' + (list[0] ? '：' + list[0].message : ''), 'err');
      return;
    }
  }
  await refreshState(true);
  // 同步基线 + 乐观合并：保存期间用户继续改过的键保持为新草稿
  const freshPkg = pluginById(getS().data, pkgId);
  const S2 = getS();
  const drafts = { ...(S2.drafts || {}) }, base = { ...(S2.base || {}) };
  const pkgD = { ...(drafts[pkgId] || {}) }, pkgB = { ...(base[pkgId] || {}) };
  for (const f of (freshPkg && freshPkg.features) || []) {
    const fresh = draftConfig(freshPkg, f);
    pkgB[f.id] = clone(fresh);
    const sub = workings[f.id];
    const cur = pkgD[f.id];
    if (!sub || !cur) { pkgD[f.id] = clone(fresh); continue; }
    const merged = clone(fresh);
    for (const k of Array.from(new Set(Object.keys(cur).concat(Object.keys(fresh))))) {
      if (stable(cur[k]) !== stable(sub[k])) { if (cur[k] === undefined) delete merged[k]; else merged[k] = clone(cur[k]); }
    }
    pkgD[f.id] = merged;
  }
  drafts[pkgId] = pkgD; base[pkgId] = pkgB;
  const fe = { ...(getS().fieldErrors || {}) };
  for (const k of Object.keys(fe)) if (k.startsWith(pkgId + ':')) delete fe[k];
  setS({ drafts, base, fieldErrors: fe });
  const warns = (lastReport && lastReport.warnings) || [];
  toast('配置已保存并热加载' + (warns.length ? '（' + warns.length + ' 条提醒）' : ''), 'ok', { action: { label: '撤销', fn: () => undoSave(pkgId, before) } });
}

async function undoSave(pkgId, before) {
  try {
    await withBusy(async () => {
      for (const fid of Object.keys(before)) {
        const snap = before[fid];
        const rk = Object.keys(snap).filter((k) => Array.isArray(snap[k]) || (snap[k] && typeof snap[k] === 'object'));
        await api('/api/plugins/' + encodeURIComponent(fid) + '/config', { method: 'POST', body: { config: snap, replace_keys: rk } });
      }
      await refreshState(true);
    });
    const fresh = pluginById(getS().data, pkgId);
    if (fresh) initDrafts(fresh, true);
    toast('已撤销刚才的保存', 'ok');
  } catch (e) { toast('撤销失败：' + (e.message || e), 'err'); }
}

export function discardDrafts(pkg) {
  const S = getS();
  const drafts = { ...(S.drafts || {}) }, base = { ...(S.base || {}) };
  const pkgD = { ...(drafts[pkg.id] || {}) }, pkgB = { ...(base[pkg.id] || {}) };
  for (const f of pkg.features || []) {
    if (pkgB[f.id] !== undefined) pkgD[f.id] = clone(pkgB[f.id]);
  }
  drafts[pkg.id] = pkgD; base[pkg.id] = pkgB;
  setS({ drafts, base });
  toast('已放弃未保存的修改', 'default');
}

export async function resetFeatureDefaults(pkg, featureId) {
  const ok = await confirmDialog({ title: '载入默认配置？', body: '所有配置项会恢复为默认值（不会立即保存，点「保存」后才生效）。', confirmLabel: '载入默认值' });
  if (!ok) return;
  const feat = (pkg.features || []).find((f) => f.id === featureId);
  if (!feat) return;
  const fresh = draftConfig(pkg, feat);
  const S = getS();
  const cur = (S.drafts[pkg.id] && S.drafts[pkg.id][featureId]) || {};
  const known = new Set((pkg.config_schema || []).map((f) => f.key));
  for (const k of Object.keys(cur)) if (!known.has(k)) fresh[k] = clone(cur[k]);
  const drafts = { ...(S.drafts || {}) };
  drafts[pkg.id] = { ...(drafts[pkg.id] || {}), [featureId]: fresh };
  setS({ drafts });
  toast('已载入默认值，点击「保存」后生效', 'default');
}

async function syncField(pkg, feature, key, direction) {
  const body = { key, feature };
  if (direction) body.direction = direction;
  try {
    const r = await withBusy(() => api('/api/plugins/' + encodeURIComponent(feature) + '/config/sync-field', { method: 'POST', body }));
    await refreshState(true);
    // 只同步并写回被更新的目标字段，保留其它未保存草稿。
    const freshData = getS().data;
    if (r && r.feature && r.key) {
      const owner = ((freshData && freshData.plugins) || []).find((p) => p.id === r.feature || (p.features || []).some((f) => f.id === r.feature));
      const feat = owner && ((owner.features || []).find((f) => f.id === r.feature) || (owner.features || [])[0]);
      const saved = feat && feat.config ? feat.config[r.key] : undefined;
      if (owner && feat && saved !== undefined) {
        const S = getS();
        const drafts = { ...(S.drafts || {}) }, base = { ...(S.base || {}) };
        const pkgD = { ...(drafts[owner.id] || {}) }, pkgB = { ...(base[owner.id] || {}) };
        const fid = feat.id;
        if (pkgD[fid]) pkgD[fid] = { ...pkgD[fid], [r.key]: clone(saved) };
        if (pkgB[fid]) pkgB[fid] = { ...pkgB[fid], [r.key]: clone(saved) };
        drafts[owner.id] = pkgD; base[owner.id] = pkgB;
        setS({ drafts, base });
      }
    }
    toast(r.message || (r.synced ? (r.changed === false ? '两边已一致，无需更改' : '已同步并保存') : '来源还没有可同步的内容'), r.synced ? 'ok' : 'default');
  } catch (e) { toast('同步失败：' + (e.message || e), 'err'); }
}

function findPluginFor(data, id) {
  const pkgs = (data && data.plugins) || [];
  return pkgs.find((p) => p.id === id) || pkgs.find((p) => (p.features || []).some((f) => f.id === id)) || null;
}
function featureFor(pkg, id) {
  if (!pkg) return null;
  const feats = pkg.features || [];
  return feats.find((f) => f.id === id) || feats[0] || null;
}
function savedSecretSet(pkg, feature, key) {
  if (!pkg) return false;
  const feat = featureFor(pkg, feature);
  const val = feat && feat.config ? feat.config[key] : undefined;
  return val === '********' || (typeof val === 'string' && val.trim() !== '');
}

function syncSourceMeta(field, data, selfPkgId, selfFeature, selfKey) {
  const spec = String((field && field.sync_from) || '').trim();
  const group = String((field && field.sync_group) || '').trim();
  if (!spec && !group) return null;
  const refs = [];
  const addRef = (srcId, srcKey) => {
    const srcPkg = findPluginFor(data, srcId);
    if (!srcPkg) {
      refs.push({ spec: srcId + '.' + srcKey, srcId, srcFeature: srcId, srcKey, srcName: srcId, srcFieldLabel: srcKey, available: false, isSet: false, srcPkg: null });
      return;
    }
    const srcIdNorm = srcPkg.id === srcId ? srcId : (((srcPkg.features || []).find((f) => f.id === srcId) || (srcPkg.features || [])[0] || {}).id || srcId);
    const srcFeat = featureFor(srcPkg, srcIdNorm);
    const srcField = (srcPkg.config_schema || []).find((f) => f.key === srcKey);
    refs.push({
      spec: (srcPkg.id || srcId) + '.' + srcKey, srcId: srcPkg.id || srcId, srcFeature: (srcFeat && srcFeat.id) || srcIdNorm,
      srcKey, srcPkg, srcFeat, srcField,
      srcName: srcPkg.display_name || srcPkg.id || srcId,
      srcFieldLabel: (srcField && srcField.label) || srcKey,
      srcGroup: String((srcField && srcField.sync_group) || '').trim(),
      available: true,
      isSet: savedSecretSet(srcPkg, (srcFeat && srcFeat.id) || srcIdNorm, srcKey),
    });
  };
  if (spec) {
    const m = spec.match(/^([^.:]+)[.:](.+)$/);
    if (m) addRef(m[1], m[2]);
  }
  if (group) {
    for (const p of (data && data.plugins) || []) {
      for (const f of p.config_schema || []) {
        if (String(f.sync_group || '').trim() !== group) continue;
        const feat = (p.features || []).find((x) => x.id === p.id) || (p.features || [])[0];
        const fid = (feat && feat.id) || p.id;
        if (p.id === selfPkgId && fid === selfFeature && f.key === selfKey) continue;
        if (refs.some((r) => r.srcKey === f.key && (r.srcId === p.id || r.srcFeature === fid))) continue;
        addRef(p.id, f.key);
      }
    }
  }
  if (!refs.length) return null;
  const primary = refs.find((r) => r.available && r.isSet) || refs.find((r) => r.available) || refs[0];
  const selfPkg = (data && data.plugins || []).find((p) => p.id === selfPkgId) || findPluginFor(data, selfPkgId);
  const selfSet = savedSecretSet(selfPkg, selfFeature, selfKey);
  const bidirectional = !!group && (String(primary.srcGroup || '') === group || refs.length > 1);
  return { ...primary, peers: refs, selfSet, bidirectional, group };
}

/* ---------- 字段筛选/脏计数订阅小组件 ---------- *//* ---------- 字段筛选/脏计数订阅小组件 ---------- */
function fieldHay(field, sec) {
  return norm([fieldLabel(field), field.key, field.description || '', sec || '', field.placeholder || '', ...((field.choices || []).map((c) => choiceLabel(field, c)))].join(' '));
}
function matchField(s, pkgId, feature, key, hay) {
  const cfg = s.cfg || {};
  const terms = cfg.terms || [];
  for (let i = 0; i < terms.length; i++) if (hay.indexOf(terms[i]) < 0) return false;
  if (cfg.dirtyOnly) {
    const d = s.drafts[pkgId] && s.drafts[pkgId][feature], b = s.base[pkgId] && s.base[pkgId][feature];
    if (!d || !b) return false;
    if (stable(d[key]) === stable(b[key])) return false;
  }
  return true;
}

const FieldSlot = memo(function FieldSlot({ pkgId, feature, field, path, schema, hay, wide }) {
  const vis = useStore((s) => matchField(s, pkgId, feature, path[0], hay), (a, b) => a === b);
  return h('div', { class: 'cf-slot' + (wide ? ' is-wide' : ''), hidden: !vis, 'data-field-error': path.length === 1 ? field.key : undefined },
    h(FieldCtl, { pkgId, feature, field, path, schema })
  );
}, () => true);

const GroupSec = memo(function GroupSec({ pkgId, feature, sec, items, schema, sectionId, adv }) {
  const hays = useMemo(() => items.map((f) => fieldHay(f, sec)), [items, sec]);
  const vis = useStore((s) => {
    for (let i = 0; i < items.length; i++) if (matchField(s, pkgId, feature, items[i].key, hays[i])) return true;
    return false;
  }, (a, b) => a === b);
  return h('section', { class: 'cfg-group' + (adv ? ' is-adv' : ''), id: sectionId, hidden: !vis },
    h('header', { class: 'cfg-group-head' }, h('h3', null, sec), h('span', { class: 'sec-count' }, items.length + ' 项')),
    h('div', { class: 'cfg-grid' },
      items.map((f) => h(FieldSlot, { key: f.key, pkgId, feature, field: f, path: [f.key], schema, hay: fieldHay(f, sec), wide: fieldIsWide(f, undefined, feature) }))
    )
  );
}, () => true);

function Counters({ pkgId, feature, allFields, hays }) {
  const info = useStore((s) => {
    const cfg = s.cfg || {};
    const active = !!(cfg.q && cfg.q.trim()) || !!cfg.dirtyOnly;
    const d = s.drafts[pkgId] && s.drafts[pkgId][feature], b = s.base[pkgId] && s.base[pkgId][feature];
    let dirty = 0;
    if (d && b) for (const f of allFields) if (stable(d[f.key]) !== stable(b[f.key])) dirty++;
    if (!active) return dirty + '|' + allFields.length + '|' + allFields.length;
    let shown = 0;
    for (let i = 0; i < allFields.length; i++) if (matchField(s, pkgId, feature, allFields[i].key, hays[i])) shown++;
    return dirty + '|' + shown + '|' + allFields.length;
  }, (a, b) => a === b);
  const [dirty, shown, total] = info.split('|');
  const cfg = useStore((s) => !!(s.cfg && ((s.cfg.terms && s.cfg.terms.length) || s.cfg.dirtyOnly)));
  return h(Fragment, null,
    h('button', { type: 'button', class: 'cfg-dirty-btn', 'aria-pressed': useStore((s) => !!(s.cfg && s.cfg.dirtyOnly)) ? 'true' : 'false', onClick: () => setS({ cfg: { ...getS().cfg, dirtyOnly: !getS().cfg.dirtyOnly } }), title: '只看有未保存改动的设置' },
      h('span', null, '只看已修改'), h('span', { class: 'cfg-dirty-n num' }, dirty)),
    h('span', { class: 'cfg-result-count num' }, cfg ? ('匹配 ' + shown + ' / ' + total + ' 项') : ('共 ' + total + ' 项'))
  );
}

function EmptyFilter({ pkgId, feature, allFields, hays }) {
  const none = useStore((s) => {
    for (let i = 0; i < allFields.length; i++) if (matchField(s, pkgId, feature, allFields[i].key, hays[i])) return false;
    return true;
  }, (a, b) => a === b);
  if (!none) return null;
  return h('div', { class: 'card empty cfg-empty' },
    h('span', { class: 'empty-ico' }, h(Icon, { name: 'search' })),
    h('div', { class: 'empty-title' }, '没有找到匹配的配置项'),
    h('div', { class: 'empty-desc' }, '换个关键词，或清空搜索 / 关闭「只看已修改」。'),
    h('div', { class: 'empty-act' }, h(Btn, { variant: 'outline', size: 'sm', onClick: () => setS({ cfg: { ...getS().cfg, q: '', terms: [], dirtyOnly: false } }) }, '清空筛选'))
  );
}

function MasterNote({ pkgId, feature }) {
  const off = useStore((s) => { const d = s.drafts[pkgId] && s.drafts[pkgId][feature]; return d && d.enabled === false; }, (a, b) => a === b);
  if (!off) return null;
  return h('div', { class: 'cfg-master-off' }, h(Icon, { name: 'info', cls: 'ico-sm' }), '总开关当前关闭：以下设置会保留但暂不生效，开启后自动按这里的配置运行。');
}

function StickyToolbar({ pkgId, feature, sections, allFields, hays, bodyRef, active, stickyRef }) {
  const q = useStore((s) => (s.cfg && s.cfg.q) || '', (a, b) => a === b);
  const wide = useMedia('(min-width: 760px)');
  const cur = sections.find((it) => it.id === active) || sections[0];
  return h('div', { class: 'cfg-sticky', ref: stickyRef },
    h('div', { class: 'cfg-toolbar-row' },
      h(SearchBox, { value: q, onChange: (v) => setS({ cfg: { ...getS().cfg, q: v, terms: queryTerms(v) } }), placeholder: '搜索设置项或说明', ariaLabel: '搜索当前配置' }),
      h('div', { class: 'cfg-toolbar-actions' }, h(Counters, { pkgId, feature, allFields, hays }))
    ),
    sections.length > 1 ? (wide
      ? h('div', { class: 'cfg-locator', role: 'navigation', 'aria-label': '配置分区定位' },
          sections.map((it) => h('button', { key: it.id, type: 'button', class: 'cfg-loc-chip' + (active === it.id ? ' on' : ''), 'aria-current': active === it.id ? 'true' : undefined, onClick: () => jumpToSection(bodyRef, stickyRef, it.id, it.adv) }, it.label, h('span', { class: 'n' }, String(it.count)))))
      : h('label', { class: 'cfg-locator-select' },
          h(Icon, { name: 'list', cls: 'ico-sm' }),
          h('span', { class: 'cf-mini-label' }, '分区'),
          h('select', {
            class: 'select input-sm', 'aria-label': '跳转到配置分区', value: cur ? cur.id : '',
            onChange: (e) => { const it = sections.find((x) => x.id === e.target.value); if (it) jumpToSection(bodyRef, stickyRef, it.id, it.adv); },
          }, sections.map((it) => h('option', { key: it.id, value: it.id }, it.label + ' · ' + it.count + ' 项'))),
          h('span', { class: 'cfg-locator-pos num' }, (sections.indexOf(cur) + 1) + ' / ' + sections.length))
    ) : null
  );
}

function jumpToSection(bodyRef, stickyRef, id, adv) {
  const body = bodyRef.current; if (!body) return;
  const el = document.getElementById(id); if (!el) return;
  if (adv) { const d = el.closest('details'); if (d) d.open = true; }
  const offset = (stickyRef.current ? stickyRef.current.offsetHeight : 0) + 10;
  const top = body.scrollTop + el.getBoundingClientRect().top - body.getBoundingClientRect().top - offset;
  const reduce = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
  try { body.scrollTo({ top: Math.max(0, top), behavior: reduce ? 'auto' : 'smooth' }); } catch (e) { body.scrollTop = Math.max(0, top); }
}

export function SyncRow({ pkg, feature, field }) {
  const data = useStore((s) => s.data);
  const [busyDir, setBusyDir] = useState('');
  const meta = syncSourceMeta(field, data, pkg.id, feature, field.key);
  if (!meta) return null;
  const act = async (dir) => {
    if (busyDir) return;
    setBusyDir(dir);
    try { await syncField(pkg, feature, field.key, dir); }
    finally { setBusyDir(''); }
  };
  const canPull = meta.available && meta.isSet;
  const canPush = meta.available && meta.bidirectional && meta.selfSet;
  const label = meta.srcName;
  let status;
  if (!meta.available) status = label + '未安装，暂不能同步';
  else if (meta.isSet && meta.selfSet) status = '两边都已配置，可按需互相覆盖同步';
  else if (meta.isSet) status = label + '已配置，可一键拉取并保存';
  else if (meta.selfSet && meta.bidirectional) status = label + '还没有配置，可把这里的值推送过去';
  else if (meta.selfSet) status = label + '还没有配置「' + meta.srcFieldLabel + '」';
  else status = '两边都还没有配置，填写任意一边后即可联动';
  const goSrc = () => {
    const src = meta.srcPkg;
    if (src) { initDrafts(src, false); openSheet({ type: 'plugin', id: src.id }, { replace: true }); }
  };
  return h('div', { class: 'cf-sync' },
    canPull ? h(Btn, { variant: meta.selfSet ? 'outline' : 'tonal', size: 'sm', icon: 'refresh', busy: busyDir === 'pull', disabled: !!busyDir, onClick: () => act('pull') }, '从' + label + '同步') : null,
    canPush ? h(Btn, { variant: meta.isSet ? 'outline' : 'tonal', size: 'sm', icon: 'swap', busy: busyDir === 'push', disabled: !!busyDir, onClick: () => act('push') }, '同步到' + label) : null,
    !canPull && !canPush ? h(Btn, { variant: 'outline', size: 'sm', icon: 'refresh', disabled: true }, meta.available ? ('从' + label + '同步') : (label + '未安装')) : null,
    h('span', { class: 'cf-sync-status' + (meta.isSet ? ' ok' : '') }, h('i', { class: 'dot' + (meta.isSet ? ' ok' : '') }), status),
    meta.available && !meta.isSet && !meta.selfSet ? h('button', { type: 'button', class: 'sec-link', onClick: goSrc }, '去配置' + label)
      : (!meta.available ? null : null)
  );
}

function FeatureForm({ pkg, feature, bodyRef, scrolled }) {
  const pkgId = pkg.id, fid = feature.id;
  const schema = pkg.config_schema || [];
  const masterField = schema.find((f) => f.key === 'enabled' && f.kind === 'bool');
  const rest = schema.filter((f) => !f.advanced && f !== masterField);
  const advFields = schema.filter((f) => f.advanced);
  const groups = useMemo(() => groupFields(rest), [pkg.id, fid, schema.length]);
  const advGroups = useMemo(() => groupFields(advFields), [pkg.id, fid, schema.length]);
  const normalSections = useMemo(() => groups.map((g, i) => ({ id: 'cfg-' + fid + '-n' + i, label: g.sec, count: g.items.length, adv: false })), [groups, fid, advFields.length]);
  const allSections = useMemo(() => normalSections.concat(advGroups.length ? [{ id: 'cfg-' + fid + '-adv', label: '高级设置', count: advFields.length, adv: true }] : []), [normalSections, advGroups.length, advFields.length]);
  const allFields = useMemo(() => (masterField ? [masterField] : []).concat(rest, advFields), [pkg.id, fid, schema.length]);
  const hays = useMemo(() => allFields.map((f) => norm([fieldLabel(f), f.key, f.description || '', f.section || '', ...((f.choices || []).map((c) => choiceLabel(f, c)))].join(' '))), [allFields]);
  const stickyRef = useRef(null);
  const [active, setActive] = useState('');
  const [advOpen, setAdvOpen] = useState(false);
  const advMatch = useStore((s) => {
    const cfg = s.cfg || {};
    if (!(cfg.terms && cfg.terms.length) && !cfg.dirtyOnly) return false;
    for (const f of advFields) if (matchField(s, pkgId, fid, f.key, norm([fieldLabel(f), f.key, f.description || '', f.section || ''].join(' ')))) return true;
    return false;
  }, (a, b) => a === b);
  useEffect(() => {
    const body = bodyRef.current; if (!body) return;
    let raf = 0;
    const onScroll = () => {
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        const off = (stickyRef.current ? stickyRef.current.offsetHeight : 0) + 24;
        let cur = '';
        for (const it of allSections) {
          const el = document.getElementById(it.id);
          if (!el || el.hidden) continue;
          if (el.closest('details') && !el.closest('details').open) continue;
          if (el.getBoundingClientRect().top - body.getBoundingClientRect().top <= off) cur = it.id;
        }
        if (!cur) { const first = allSections.find((it) => { const el = document.getElementById(it.id); return el && !el.hidden; }); if (first) cur = first.id; }
        setActive((prev) => (prev === cur ? prev : cur));
      });
    };
    body.addEventListener('scroll', onScroll, { passive: true });
    onScroll();
    return () => { body.removeEventListener('scroll', onScroll); if (raf) cancelAnimationFrame(raf); };
  }, [fid, allSections.length, groups.length, advOpen]);

  return h('div', { class: 'cfg-form', 'data-feature-form': fid },
    (feature.config_errors || []).length ? h(Alert, { tone: 'err', icon: 'warn' }, '配置校验有误：' + feature.config_errors.join('；')) : null,
    (feature.config_warnings || []).length ? h(Alert, { tone: 'warn', icon: 'info' }, '配置已容错修正：' + feature.config_warnings.join('；')) : null,
    pkg.id === 'welcome' ? h(WelcomeGallery, { pkgId: pkg.id, feature: fid }) : null,
    masterField ? h('div', { class: 'cf-master card' }, h(FieldCtl, { pkgId, feature: fid, field: Object.assign({}, masterField, { label: masterField.label === '启用' || masterField.label === '开启' ? '启用 ' + (pkg.display_name || pkg.id) : masterField.label }), path: ['enabled'], schema })) : null,
    masterField ? h(MasterNote, { pkgId, feature: fid }) : null,
    schema.length
      ? h(Fragment, null,
          h(StickyToolbar, { pkgId, feature: fid, sections: allSections, allFields, hays, bodyRef, active, stickyRef }),
          h('div', { class: 'cfg-groups' },
            groups.map((g, i) => h(GroupSec, { key: 'n' + i, pkgId, feature: fid, sec: g.sec, items: g.items, schema, sectionId: 'cfg-' + fid + '-n' + i, adv: false }))
          ),
          advGroups.length ? h('details', { class: 'cfg-advanced card', id: 'cfg-' + fid + '-adv', open: advOpen || advMatch, onToggle: (e) => setAdvOpen(e.currentTarget.open) },
            h('summary', null, h('span', { class: 'cfg-adv-title' }, '高级设置'), h('span', { class: 'sec-count' }, advFields.length + ' 项 · 一般保持默认')),
            h('div', { class: 'cfg-groups cfg-adv-body' },
              advGroups.map((g, i) => h(GroupSec, { key: 'a' + i, pkgId, feature: fid, sec: g.sec, items: g.items, schema, sectionId: 'cfg-' + fid + '-adv-s' + i, adv: true }))
            )
          ) : null,
          h(EmptyFilter, { pkgId, feature: fid, allFields, hays }),
          h('div', { class: 'cfg-inline-actions' },
            h(Btn, { variant: 'tonal', size: 'sm', icon: 'save', onClick: () => saveDrafts(pkg) }, '保存配置'),
            h(Btn, { variant: 'outline', size: 'sm', onClick: () => discardDrafts(pkg) }, '放弃修改'),
            h(Btn, { variant: 'ghost', size: 'sm', onClick: () => resetFeatureDefaults(pkg, fid) }, '恢复默认')
          )
        )
      : h('div', { class: 'card empty' }, h('div', { class: 'empty-title' }, '这个插件没有可修改的参数'), h('div', { class: 'empty-desc' }, '可以返回「面板」或「指令」页签查看用法。'))
  );
}

function Tabs({ tabs, value, onChange }) {
  return h('div', { class: 'seg seg-inline sheet-tabs', role: 'tablist', 'aria-label': '插件详情页签' },
    tabs.map((t) => h('button', { key: t.k, type: 'button', role: 'tab', 'aria-selected': t.k === value ? 'true' : 'false', class: 'seg-item' + (t.k === value ? ' on' : ''), onClick: () => onChange(t.k) },
      t.icon ? h(Icon, { name: t.icon }) : null, h('span', null, t.label), t.n != null ? h('span', { class: 'n' }, String(t.n)) : null))
  );
}

function PanelsTab({ pkg }) {
  const panels = pkg.panels || [];
  if (!panels.length) return h(Empty, { icon: 'layout', title: '这个插件没有独立面板', desc: '配置与指令在其它页签里。' });
  return h('div', { class: 'stack' },
    panels.map((pn) => h('div', { key: pn.id, class: 'card card-pad panel-card' },
      h('div', { class: 'tile tone-' + sectionOf(pkg) }, h(Icon, { name: 'layout' })),
      h('div', { class: 'row-main' },
        h('div', { class: 'row-title' }, h('span', { class: 'row-title-text' }, pn.title || pn.id), pn.manages_config ? h(Chip, { tone: 'accent', cls: 'chip-xs' }, '配置与运行都在这里') : null, pn.kind === 'resource' ? h(Chip, { cls: 'chip-xs' }, '独立页面') : null),
        pn.description ? h('div', { class: 'row-sub two' }, pn.description) : null
      ),
      h(Btn, { variant: 'primary', size: 'sm', icon: 'external', onClick: () => openPanel(pkg.id, pn.id) }, '打开')
    ))
  );
}

function CommandsTab({ pkg }) {
  const data = useStore((s) => s.data);
  const [q, setQ] = useState('');
  const commands = pkg.commands || [];
  const prefixes = (data && data.host && data.host.prefixes) || ['/'];
  const terms = queryTerms(q);
  const filterFn = terms.length ? (c) => { const hay = norm([c.name, ...(c.aliases || []), c.note, c.detail, c.args, ...(c.examples || [])].join(' ')); return terms.every((t) => hay.indexOf(t) >= 0); } : null;
  const shown = filterFn ? commands.filter(filterFn).length : commands.length;
  if (!commands.length) return h(Empty, { icon: 'terminal', title: '这个插件没有聊天指令', desc: '它可能通过关键词、定时任务或其它插件触发的服务工作。' });
  return h('div', { class: 'stack' },
    commands.length >= 4 ? h(SearchBox, { value: q, onChange: setQ, placeholder: '筛选本插件指令：名字、别名、说明', ariaLabel: '筛选本插件指令' }) : null,
    h('div', { class: 'cmd-foot-count' }, '共 ' + commands.length + ' 条指令', terms.length ? ' · 匹配 ' + shown + ' 条' : '', ' · 点指令或示例即可复制'),
    h('div', { class: 'card cmd-card' }, h(CmdList, { commands, prefixes, terms, filterFn })),
    terms.length && !shown ? h(Empty, { icon: 'search', title: '没有匹配的指令', desc: '换个关键词试试。' }) : null
  );
}

function AboutTab({ pkg }) {
  const data = useStore((s) => s.data);
  const update = useMemo(() => { const e = updateEntries(data).find((x) => x.kind === 'update' && x.entry.id === pkg.id); return e ? e.entry : null; }, [data, pkg.id]);
  const [busy, setBusy] = useState(false);
  const prevList = pkg.previous_versions || [];
  const perms = pkg.permissions || [];
  const points = pkg.help_text ? String(pkg.help_text).split(/[；;\n]+/).map((x) => x.trim()).filter((x) => x.length > 2).slice(0, 12) : [];
  return h('div', { class: 'stack' },
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'meta-row' },
        h(Chip, { tone: pkg.pinned ? 'warn' : '', icon: pkg.pinned ? 'lock' : undefined }, pkg.pinned ? '已锁定版本' : '自动更新跟随通道'),
        pkg.size ? h(Chip, null, fmtSize(pkg.size)) : null,
        pkg.source ? h(Chip, { cls: 'mono', title: pkg.source }, String(pkg.source).length > 26 ? String(pkg.source).slice(0, 26) + '…' : pkg.source) : null,
        pkg.installed_at ? h(Chip, null, '安装于 ' + relTime(pkg.installed_at)) : null
      ),
      h('div', { class: 'row wrap', style: { marginTop: '10px' } },
        update ? h(Btn, { variant: 'primary', size: 'sm', icon: 'update', busy, onClick: async () => { setBusy(true); await installOrUpdate(update, pkg); setBusy(false); } }, '更新到 v' + update.version) : null,
        h(Btn, { variant: 'outline', size: 'sm', icon: pkg.pinned ? 'unlock' : 'lock', onClick: async () => { try { await lockPlugin(pkg.id, !pkg.pinned); toast(pkg.pinned ? '已解除锁定' : '已锁定版本，自动更新将跳过它', 'ok'); } catch (e) { toast(e.message || '操作失败', 'err'); } } }, pkg.pinned ? '解除锁定' : '锁定版本'),
        prevList.length ? h(Btn, { variant: 'outline', size: 'sm', icon: 'history', onClick: () => rollbackPlugin(pkg.id, pkg.display_name) }, '回退到 v' + prevList[prevList.length - 1]) : null,
        h(Btn, { variant: 'danger-soft', size: 'sm', icon: 'trash', onClick: async () => { const ok = await removePlugin(pkg.id, pkg.display_name); if (ok) { closeSheet({ force: true }); } } }, '卸载插件')
      ),
      h('p', { class: 'cf-hint' }, '卸载只移除插件代码并停用功能；配置与业务数据会保留，之后可从「发现新功能」重新安装。')
    ),
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'card-title' }, '能力清单', h('span', { class: 'sec-count' }, perms.length ? ' ' + perms.length + ' 项' : ' 无')),
      perms.length ? h('div', { class: 'perm-list' }, perms.map((p) => h('div', { key: p, class: 'perm-item' }, h(Icon, { name: 'check', cls: 'ico-sm' }), h('span', null, permLabel(p)), h('code', { class: 'perm-code' }, p)))) : h('div', { class: 'cf-hint' }, '这个插件不需要额外的系统能力。')
    ),
    (pkg.requires || []).length ? h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'card-title' }, '依赖'),
      pkg.requires.map((r) => h('div', { key: r.id, class: 'kv-row' }, h('span', { class: 'kv-k' }, r.id), h('span', { class: 'kv-v' }, (r.version || '*') + (r.optional ? ' · 可选' : ' · 必需'))))
    ) : null,
    points.length ? h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'card-title' }, '使用说明'),
      h('ul', { class: 'plain-list' }, points.map((line, i) => h('li', { key: i }, line)))
    ) : null,
    h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '6px' } }, '插件信息'),
      h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '插件 ID'), h('span', { class: 'kv-v mono' }, pkg.id)),
      h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '版本'), h('span', { class: 'kv-v mono' }, 'v' + pkg.version + (pkg.version_epoch ? ' · e' + pkg.version_epoch : ''))),
      h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '用途分类'), h('span', { class: 'kv-v' }, sectionLabel(sectionOf(pkg)))),
      (pkg.features || []).length ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '功能区'), h('span', { class: 'kv-v mono' }, (pkg.features || []).map((f) => f.id).join('、'))) : null,
      (prevList || []).length ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '历史版本'), h('span', { class: 'kv-v mono' }, prevList.join('、'))) : null
    )
  );
}

function DiffDialog({ pkg, onClose }) {
  const drafts = useStore((s) => s.drafts[pkg.id] || {}, (a, b) => a === b);
  const base = useStore((s) => s.base[pkg.id] || {}, (a, b) => a === b);
  const rows = [];
  for (const f of pkg.features || []) {
    const d = diffSummary(pkg, f.id, drafts[f.id] || {}, base[f.id] || {});
    for (const r of d) rows.push({ ...r, fid: f.id });
  }
  useEffect(() => {
    const onKey = (e) => { if (e.key === 'Escape') onClose(); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);
  return h('div', null,
    h('div', { class: 'scrim modal-scrim', onClick: onClose }),
    h('div', { class: 'dialog', role: 'dialog', 'aria-modal': 'true', 'aria-label': '本次改动对比' },
      h('h2', { class: 'dialog-title' }, '本次改动 · ' + rows.length + ' 项'),
      h('div', { class: 'diff-list' },
        rows.map((r) => h('div', { key: r.fid + ':' + r.key, class: 'diff-row' },
          h('div', { class: 'diff-key' }, r.label),
          h('div', { class: 'diff-val' }, h('del', null, r.before), h('span', { class: 'diff-arrow', 'aria-hidden': 'true' }, '→'), h('ins', null, r.after))
        ))
      ),
      h('div', { class: 'dialog-actions' }, h('button', { class: 'btn btn-primary', type: 'button', onClick: onClose }, '知道了'))
    )
  );
}

export function PluginSheet({ sheet }) {
  const pkg = useStore((s) => pluginById(s.data, sheet.id));
  const updateEntry = useStore((s) => { const e = updateEntries(s.data || {}).find((x) => x.kind === 'update' && x.entry.id === sheet.id); return e ? e.entry : null; });
  const dirtyKey = useStore((s) => (pkg ? dirtyKeyOf(pkg, s) : ''), (a, b) => a === b);
  const bodyRef = useRef(null);
  const [tab, setTab] = useState('config');
  const [showDiff, setShowDiff] = useState(false);
  const [scrolled, setScrolled] = useState(false);
  const schema = (pkg && pkg.config_schema) || [];
  const configPanel = pkg && (pkg.panels || []).find((x) => x.manages_config);
  const hasConfig = !!(pkg && ((pkg.features || []).length > 0 && (schema.length > 0 || !!configPanel || (pkg.features || []).length > 1)));
  const sheetReady = !!pkg;
  useEffect(() => {
    const onKey = (e) => { if (e.key === 'Escape' && !showDiff) { e.preventDefault(); closeSheet(); } };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [showDiff]);
  useEffect(() => {
    // 初始页签：打开配置入口时直达配置；只有面板/指令的插件跳到对应页签。
    // 深链打开时状态数据尚未到达（pkg 为 null），等数据就绪后再落定一次，避免空指针。
    if (!pkg) return;
    const panels = pkg.panels || [], commands = pkg.commands || [];
    if (sheet.focus === 'config' && hasConfig) setTab('config');
    else if (!hasConfig && panels.length) setTab('panels');
    else if (!hasConfig && commands.length) setTab('commands');
    else setTab('config');
  }, [sheet.id, sheetReady]);
  useEffect(() => { if (bodyRef.current) bodyRef.current.scrollTop = 0; }, [tab]);
  useEffect(() => {
    const body = bodyRef.current; if (!body) return;
    let raf = 0;
    const on = () => { if (raf) return; raf = requestAnimationFrame(() => { raf = 0; setScrolled(body.scrollTop > 320); }); };
    body.addEventListener('scroll', on, { passive: true });
    return () => { body.removeEventListener('scroll', on); if (raf) cancelAnimationFrame(raf); };
  }, [tab, pkg && pkg.id]);

  if (!pkg) {
    return h('div', null,
      h('div', { class: 'scrim', onClick: () => closeSheet() }),
      h('section', { class: 'sheet auto', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' },
        h('div', { class: 'sheet-grip' }),
        h('header', { class: 'sheet-head' }, h('div', { class: 'sheet-head-main' }, h('h2', { class: 'sheet-title', id: 'sheet-title' }, sheet.id)), h('div', { class: 'sheet-head-actions' }, h(IconBtn, { icon: 'close', label: '关闭', onClick: () => closeSheet() }))),
        h('div', { class: 'sheet-body' }, h(Empty, { icon: 'warn', title: '没有找到这个插件', desc: '它可能刚刚被卸载。', children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => closeSheet() }, '关闭') }))
      )
    );
  }
  const sec = sectionOf(pkg);
  const features = pkg.features || [];
  const [fid, setFid] = useState(features[0] ? features[0].id : '');
  const feature = features.find((f) => f.id === fid) || features[0];
  const tabs = [];
  if (hasConfig || features.length) tabs.push({ k: 'config', label: '配置', icon: 'sliders' });
  if ((pkg.panels || []).length) tabs.push({ k: 'panels', label: '面板', icon: 'layout', n: pkg.panels.length });
  if ((pkg.commands || []).length) tabs.push({ k: 'commands', label: '指令', icon: 'terminal', n: pkg.commands.length });
  tabs.push({ k: 'about', label: '管理', icon: 'shield' });
  const activeTab = tabs.some((t) => t.k === tab) ? tab : tabs[0].k;
  const dirtyParts = dirtyKey.split('|').filter(Boolean);
  const dirtyCount = dirtyParts.reduce((a, p) => a + p.split(':')[1].split(',').filter(Boolean).length, 0);

  let body;
  if (activeTab === 'config') {
    if (configPanel) {
      body = h('div', { class: 'stack' },
        h('div', { class: 'card card-pad stack-sm' },
          h('div', { class: 'row' }, h('span', { class: 'tile tone-' + sectionOf(pkg) }, h(Icon, { name: 'layout' })), h('div', { class: 'row-main' }, h('div', { class: 'card-title' }, '配置与运行都在「' + (configPanel.title || pkg.display_name) + '」'), h('p', { class: 'cf-desc' }, configPanel.description || '站点连接、订阅、时间与打印包都集中在专用面板里维护；这里不再重复显示同一份配置表单，避免两处设置不一致。'))),
          h('div', { class: 'row wrap' }, h(Btn, { variant: 'primary', icon: 'external', onClick: () => openPanel(pkg.id, configPanel.id) }, '打开 ' + (configPanel.title || '专用面板')))
        )
      );
    } else if (!feature) {
      body = h(Empty, { icon: 'sliders', title: '没有需要配置的功能区', desc: '这个插件没有声明可配置的功能。' });
    } else {
      body = h('div', { class: 'stack' },
        pkg.id === 'oai' ? h('div', { class: 'card card-pad cf-special' },
          h('div', { class: 'row-main' }, h('b', null, '供应商与 AI 房间在专页管理'), h('span', { class: 'cf-desc' }, '供应商添加/密钥/模型拉取/测试/默认模型与 AI 房间都在「AI 供应商」专页；下方保留全局请求超时、上下文、工具与媒体参数。')),
          h(Btn, { variant: 'tonal', size: 'sm', icon: 'sparkle', onClick: () => { closeSheet({ force: true }); setTimeout(() => go('oai'), 30); } }, '打开 AI 供应商专页')) : null,
        pkg.id === 'ambient' ? h('div', { class: 'card card-pad cf-special' },
          h('div', { class: 'row-main' }, h('b', null, '人设、语感与世界记录在专页管理'), h('span', { class: 'cf-desc' }, '四个 .md 人设文件、群规与近期搭话记录集中在「群聊搭话」专页；下方配置搭话门槛、开启群与模型参数。')),
          h(Btn, { variant: 'tonal', size: 'sm', icon: 'chat', onClick: () => { closeSheet({ force: true }); setTimeout(() => go('ambient'), 30); } }, '打开群聊搭话专页')) : null,
        features.length > 1 ? h('div', { class: 'cfg-feature-pick' },
          h('span', { class: 'cf-mini-label' }, '功能区'), h('div', { class: 'feature-chips' },
            features.map((f) => h('button', { key: f.id, type: 'button', class: 'chip-btn' + (f.id === (feature && feature.id) ? ' on' : ''), onClick: () => setFid(f.id) }, f.id, h('span', { class: 'n' }, f.enabled ? '已启用' : '已停用'))))
        ) : null,
        feature ? h('div', { class: 'cfg-feature-meta' },
          h('span', { class: 'row' }, h('i', { class: 'dot' + (feature.running ? ' ok dot-live' : feature.enabled ? ' accent' : '') }), feature.running ? '运行中' : (feature.enabled ? '已启用 · 按需启动' : '已停用')),
          h('span', { class: 'sec-count' }, schema.length + ' 项设置 · 保存后自动热加载')
        ) : null,
        feature ? h(FeatureForm, { key: pkg.id + ':' + feature.id, pkg, feature, bodyRef, scrolled }) : null
      );
    }
  } else if (activeTab === 'panels') body = h(PanelsTab, { pkg });
  else if (activeTab === 'commands') body = h(CommandsTab, { pkg });
  else body = h(AboutTab, { pkg });

  return h(Fragment, null,
    h('div', { class: 'scrim', onClick: () => closeSheet() }),
    h('section', { class: 'sheet' + (activeTab === 'about' || activeTab === 'panels' || activeTab === 'commands' ? ' wide-auto' : ''), role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' },
      h('div', { class: 'sheet-grip' }),
      h('header', { class: 'sheet-head' },
        h('span', { class: 'tile tile-lg tone-' + sec, 'aria-hidden': 'true' }, h(Icon, { name: sectionIcon(sec) })),
        h('div', { class: 'sheet-head-main' },
          h('h2', { class: 'sheet-title', id: 'sheet-title' }, pkg.display_name || pkg.id, h('span', { class: 'ver mono' }, 'v' + pkg.version)),
          h('p', { class: 'sheet-sub' }, pkg.tagline || pkg.summary || sectionLabel(sec))
        ),
        h('div', { class: 'sheet-head-actions' },
          updateEntry ? h('button', { class: 'chip chip-accent chip-btn-head', type: 'button', title: '更新到 v' + updateEntry.version, onClick: async () => { await installOrUpdate(updateEntry, pkg); } }, h(Icon, { name: 'update', cls: 'ico-sm' }), '可更新') : null,
          h(IconBtn, { icon: 'close', label: '关闭', onClick: () => closeSheet() })
        )
      ),
      h('div', { class: 'sheet-tabs-wrap' }, h(Tabs, { tabs, value: activeTab, onChange: setTab })),
      h('div', { class: 'sheet-body', ref: bodyRef }, body),
      scrolled && activeTab === 'config' ? h('button', { type: 'button', class: 'sheet-floating-top', onClick: () => { const b = bodyRef.current; if (b) { const reduce = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches; b.scrollTo({ top: 0, behavior: reduce ? 'auto' : 'smooth' }); } } }, h(Icon, { name: 'top', cls: 'ico-sm' }), '顶部') : null,
      dirtyCount > 0 && activeTab === 'config' ? h('footer', { class: 'sheet-foot' },
        h('div', { class: 'sheet-foot-copy' }, h('span', { class: 'cf-foot-dot' }), h('span', { class: 'num' }, '已修改 ' + dirtyCount + ' 项'), h('button', { class: 'sec-link', type: 'button', onClick: () => setShowDiff(true) }, '查看改动')),
        h(Btn, { variant: 'tonal', size: 'sm', onClick: () => discardDrafts(pkg) }, '放弃'),
        h(Btn, { variant: 'primary', size: 'sm', icon: 'save', onClick: () => saveDrafts(pkg) }, '保存')
      ) : null,
      showDiff ? h(DiffDialog, { pkg, onClose: () => setShowDiff(false) }) : null
    )
  );
}
