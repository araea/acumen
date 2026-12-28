/* 图标：引用 index.html 内联 sprite（#i-*）。 */
import { h } from '../core/runtime.js';

export function Icon({ name, cls = '' }) {
  return h('svg', { class: 'ico ' + cls, 'aria-hidden': 'true', focusable: 'false' }, h('use', { href: '#i-' + name }));
}

export const Logo = ({ size = 36, cls = '' } = {}) => h('svg', { class: 'brand-logo ' + cls, viewBox: '0 0 64 64', width: size, height: size, 'aria-hidden': 'true' }, h('use', { href: '#i-logo' }));

/* 主题开关的日月形变图标（M3 Expressive 的日→月形变思路） */
export function ThemeIcon() {
  return h('svg', { class: 'ico theme-icon', viewBox: '0 0 24 24', 'aria-hidden': 'true', focusable: 'false' },
    h('defs', null,
      h('mask', { id: 'theme-moon-mask', maskUnits: 'userSpaceOnUse', x: '-4', y: '-4', width: '32', height: '32' },
        h('rect', { x: '-4', y: '-4', width: '32', height: '32', fill: '#fff' }),
        h('circle', { class: 'theme-bite', cx: '17', cy: '7', r: '7.5', fill: '#000' })
      )
    ),
    h('g', { mask: 'url(#theme-moon-mask)' }, h('circle', { class: 'theme-disc', cx: '12', cy: '12', r: '4.75', fill: 'currentColor', stroke: 'none' })),
    h('g', { class: 'theme-rays', stroke: 'currentColor', 'stroke-width': '2', 'stroke-linecap': 'round', fill: 'none' },
      h('line', { class: 'theme-ray', x1: '19.5', y1: '12', x2: '22', y2: '12' }),
      h('line', { class: 'theme-ray', x1: '17.3', y1: '17.3', x2: '19.07', y2: '19.07' }),
      h('line', { class: 'theme-ray', x1: '12', y1: '19.5', x2: '12', y2: '22' }),
      h('line', { class: 'theme-ray', x1: '6.7', y1: '17.3', x2: '4.93', y2: '19.07' }),
      h('line', { class: 'theme-ray', x1: '4.5', y1: '12', x2: '2', y2: '12' }),
      h('line', { class: 'theme-ray', x1: '6.7', y1: '6.7', x2: '4.93', y2: '4.93' }),
      h('line', { class: 'theme-ray', x1: '12', y1: '4.5', x2: '12', y2: '2' }),
      h('line', { class: 'theme-ray', x1: '17.3', y1: '6.7', x2: '19.07', y2: '4.93' })
    )
  );
}
