/* 外观与主题：纸面、强调色与风格、明暗、字号、更多自定义；即时预览并同步宿主。 */
import { h, useState, useEffect, useRef, useMemo } from '../core/runtime.js';
import { useStore, toast } from '../core/store.js';
import { appearance, SEEDS, VARIANTS, PAPERS, LINES, WIDTHS, SCALES, DEFAULT_SEED } from '../core/appearance.js';
import { Icon } from '../ui/icons.js';
import { Btn, Segmented, Switch, Chip, PageHead, SectionHead } from '../ui/primitives.js';

function PaperCard({ k, label, desc, on, onClick }) {
  return h('button', { type: 'button', class: 'ap-paper card' + (on ? ' on' : ''), 'aria-pressed': on ? 'true' : 'false', onClick },
    h('span', { class: 'ap-paper-swatch ap-paper-' + k, 'aria-hidden': 'true' }, h('i', null), h('i', null), h('i', null)),
    h('span', { class: 'ap-paper-name' }, label, on ? h('span', { class: 'ap-check' }, h(Icon, { name: 'check', cls: 'ico-sm' })) : null),
    h('span', { class: 'ap-paper-desc' }, desc)
  );
}

function VariantRow({ k, label, desc, on, colors, onClick }) {
  return h('button', { type: 'button', class: 'ap-variant card' + (on ? ' on' : ''), 'aria-pressed': on ? 'true' : 'false', onClick },
    h('span', { class: 'ap-variant-swatch', 'aria-hidden': 'true' },
      h('i', { style: { background: colors ? colors.accent : 'var(--accent)' } }),
      h('i', { style: { background: colors ? colors.soft : 'var(--accent-soft)' } }),
      h('i', { style: { background: colors ? colors.ink : 'var(--accent-soft-ink)' } })
    ),
    h('span', { class: 'ap-variant-copy' }, h('b', null, label), h('span', null, desc)),
    on ? h('span', { class: 'ap-check' }, h(Icon, { name: 'check', cls: 'ico-sm' })) : null
  );
}

export function AppearancePage() {
  const storePrefs = useStore((s) => s.appearance.prefs);
  const moreOpen = useStore((s) => s.appearance.more);
  const st = appearance.state;
  const prefs = storePrefs || st.prefs;
  const [samples, setSamples] = useState({});
  const [picked, setPicked] = useState([]);
  const fileRef = useRef(null);
  const live = { prefs, scale: st.scale, reading: st.reading };

  useEffect(() => { appearance.loadEngine().catch(() => {}); }, []);
  useEffect(() => {
    let alive = true;
    appearance.loadEngine().then((T) => {
      if (!alive) return;
      const out = {};
      for (const [seed] of SEEDS) out[seed] = T.sample(seed, prefs.variant);
      if (!out[prefs.seed]) out[prefs.seed] = T.sample(prefs.seed, prefs.variant);
      const byVariant = {};
      for (const [vk] of VARIANTS) byVariant[vk] = T.sample(prefs.seed, vk);
      setSamples({ seeds: out, variants: byVariant });
    }).catch(() => {});
    return () => { alive = false; };
  }, [prefs.variant, prefs.seed, prefs.paper]);

  const pickImage = async (file) => {
    if (!file) return;
    const list = await appearance.pickImage(file);
    if (!list.length) { toast('没有从图片里找到合适的颜色', 'err'); return; }
    setPicked(list);
    toast('已从图片取出 ' + list.length + ' 个颜色', 'ok');
  };

  return h('div', { class: 'appearance stack-lg' },
    h(PageHead, { title: '外观与主题', sub: '所有调整即时生效，并自动同步到本机其他浏览器会话', actions: h(Btn, { variant: 'ghost', size: 'sm', icon: 'refresh', onClick: () => { appearance.reset(); setPicked([]); toast('已恢复默认外观', 'ok'); } }, '恢复默认') }),
    h('div', { class: 'ap-cols' },
      h('div', { class: 'ap-col-preview' },
        h('div', { class: 'card ap-preview' },
          h('div', { class: 'ap-preview-head' }, h('span', { class: 'cf-mini-label' }, '实时预览'), h('span', { class: 'ap-summary' }, appearance.summary())),
          h('div', { class: 'ap-stage' },
            h('div', { class: 'ap-stage-top' }, h('span', { class: 'hero-pill hero-pill-ok' }, h('i', { class: 'dot ok dot-live' }), '运行良好'), h('span', { class: 'ap-stage-date num' }, '12 月 28 日 · 周一')),
            h('div', { class: 'ap-stage-title' }, '把复杂留给系统，把清爽留给你。'),
            h('div', { class: 'ap-stage-row' },
              h(Btn, { variant: 'primary', size: 'sm', iconRight: 'arrow' }, '管理功能'),
              h(Btn, { variant: 'outline', size: 'sm', icon: 'terminal' }, '查看日志')
            ),
            h('div', { class: 'ap-stage-card card' },
              h('span', { class: 'tile tone-ai' }, h(Icon, { name: 'sparkle' })),
              h('span', { class: 'row-main' }, h('span', { class: 'row-title' }, 'AI 供应商与房间'), h('span', { class: 'row-sub' }, '正文 ' + Math.round(14.5 * st.scale) + 'px · 行距 ' + ((LINES.find((x) => x[0] === st.reading.line) || LINES[1])[1]) + ' · 当前强调色')),
              h(Switch, { checked: true, label: '演示开关', disabled: true })
            ),
            h('div', { class: 'meta-row' },
              h(Chip, { tone: 'accent' }, '强调'), h(Chip, { tone: 'ok' }, '成功'), h(Chip, { tone: 'warn' }, '提醒'), h(Chip, { tone: 'err' }, '错误'), h(Chip, { tone: 'info' }, '信息'), h(Chip, null, '中性'))
          )
        )
      ),
      h('div', { class: 'ap-col-options stack' },
        h('section', { class: 'ap-sec' },
          h('div', { class: 'ap-sec-head' }, h('h2', null, '基底纸面'), h('span', { class: 'cf-hint' }, '明暗自动适配')),
          h('div', { class: 'ap-papers' },
            PAPERS.map(([k, label, desc]) => h(PaperCard, { key: k, k, label, desc, on: prefs.paper === k, onClick: () => appearance.setPrefs({ paper: k }) }))
          )
        ),
        h('section', { class: 'ap-sec' },
          h('div', { class: 'ap-sec-head' }, h('h2', null, '强调色'), h('span', { class: 'cf-hint' }, '只用于主操作与活跃状态')),
          h('div', { class: 'ap-seeds' },
            SEEDS.map(([seed, name, desc]) => {
              const on = prefs.seed === seed;
              const sm = samples.seeds && samples.seeds[seed];
              return h('button', { key: seed, type: 'button', class: 'ap-seed' + (on ? ' on' : ''), 'aria-pressed': on ? 'true' : 'false', title: desc, onClick: () => appearance.setPrefs({ seed }) },
                h('span', { class: 'ap-seed-dot', style: { background: (sm && sm.accent) || seed } }, on ? h(Icon, { name: 'check', cls: 'ico-sm' }) : null),
                h('span', { class: 'ap-seed-name' }, name)
              );
            }),
            h('label', { class: 'ap-seed ap-seed-custom' + (SEEDS.every(([s]) => s !== prefs.seed) ? ' on' : ''), title: '自选一个颜色' },
              h('span', { class: 'ap-seed-dot ap-seed-picker', style: { background: (samples.seeds && samples.seeds[prefs.seed] && samples.seeds[prefs.seed].accent) || prefs.seed } }, h(Icon, { name: 'palette', cls: 'ico-sm' })),
              h('span', { class: 'ap-seed-name' }, SEEDS.some(([s]) => s === prefs.seed) ? '自选' : '自选中'),
              h('input', { type: 'color', value: prefs.seed, 'aria-label': '自选强调色', onInput: (e) => appearance.setPrefs({ seed: e.target.value }) })
            )
          ),
          h('div', { class: 'ap-pick-row' },
            h('input', { ref: fileRef, type: 'file', accept: 'image/*', hidden: true, onChange: (e) => { const f = e.target.files && e.target.files[0]; e.target.value = ''; pickImage(f); } }),
            h(Btn, { variant: 'outline', size: 'sm', icon: 'image', onClick: () => fileRef.current && fileRef.current.click() }, '从图片取色'),
            picked.map((hex) => h('button', { key: hex, type: 'button', class: 'ap-picked' + (prefs.seed === hex ? ' on' : ''), style: { background: hex }, title: '使用 ' + hex, 'aria-label': '使用颜色 ' + hex, onClick: () => { appearance.setPrefs({ seed: hex }); toast('已选用 ' + hex, 'default'); } }))
          )
        ),
        h('section', { class: 'ap-sec' },
          h('div', { class: 'ap-sec-head' }, h('h2', null, '强调风格'), h('span', { class: 'cf-hint' }, '同一颗强调色，三种浓淡')),
          h('div', { class: 'stack-sm' },
            VARIANTS.map(([k, label, desc]) => h(VariantRow, { key: k, k, label, desc, on: prefs.variant === k, colors: samples.variants ? samples.variants[k] : null, onClick: () => appearance.setPrefs({ variant: k }) }))
          )
        ),
        h('section', { class: 'ap-sec' },
          h('div', { class: 'ap-sec-head' }, h('h2', null, '明暗外观')),
          h(Segmented, { block: true, label: '明暗外观', value: prefs.mode, onChange: (v) => appearance.setPrefs({ mode: v }), items: [{ k: 'system', label: '跟随系统', icon: 'contrast' }, { k: 'light', label: '浅色', icon: 'sun' }, { k: 'dark', label: '深色', icon: 'moon' }] })
        ),
        h('section', { class: 'ap-sec' },
          h('div', { class: 'ap-sec-head' }, h('h2', null, '字号'), h('span', { class: 'cf-hint' }, '整体缩放界面文字')),
          h(Segmented, { block: true, label: '字号', value: st.scale, onChange: (v) => appearance.setScale(Number(v)), items: SCALES.map(([v, label]) => ({ k: v, label })) })
        ),
        h('section', { class: 'ap-sec' },
          h('button', { type: 'button', class: 'ap-more-toggle', 'aria-expanded': moreOpen ? 'true' : 'false', onClick: () => appearance.setMore(!moreOpen) },
            h(Icon, { name: 'sliders', cls: 'ico-sm' }), h('b', null, '更多自定义'), h('span', { class: 'cf-hint' }, '对比度 · 行距 · 版心'), h(Icon, { name: moreOpen ? 'chevron-down' : 'chevron-right', cls: 'ico-sm' })
          ),
          moreOpen ? h('div', { class: 'card card-pad stack' },
            h('div', { class: 'ap-row' }, h('span', { class: 'cf-label' }, '对比度'), h(Segmented, { inline: true, label: '对比度', value: prefs.contrast, onChange: (v) => appearance.setPrefs({ contrast: v }), items: [{ k: 'system', label: '跟随系统' }, { k: 'high', label: '增强' }] })),
            h('div', { class: 'ap-row' }, h('span', { class: 'cf-label' }, '行距'), h(Segmented, { inline: true, label: '行距', value: st.reading.line, onChange: (v) => appearance.setReading({ line: v }), items: LINES.map(([k, label]) => ({ k, label })) })),
            h('div', { class: 'ap-row' }, h('span', { class: 'cf-label' }, '版心宽度'), h(Segmented, { inline: true, label: '版心宽度', value: st.reading.width, onChange: (v) => appearance.setReading({ width: v }), items: WIDTHS.map(([k, label]) => ({ k, label })) }))
          ) : null
        )
      )
    )
  );
}
