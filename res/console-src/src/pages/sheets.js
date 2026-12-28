/* 弹层宿主：根据 store.sheet 渲染插件详情 / 面板 / 帮助 / 目录详情 / 表情详情。 */
import { h } from '../core/runtime.js';
import { useStore } from '../core/store.js';
import { PluginSheet } from './plugin-sheet.js';
import { PanelSheet } from './panel.js';
import { HelpSheet } from './help.js';
import { CatalogSheet } from './library.js';
import { StickerSheet } from './ambient.js';

export function SheetHost() {
  const sheet = useStore((s) => s.sheet);
  if (!sheet) return null;
  if (sheet.type === 'plugin') return h(PluginSheet, { key: 'plugin:' + sheet.id, sheet });
  if (sheet.type === 'panel') return h(PanelSheet, { key: 'panel:' + sheet.pluginId + ':' + sheet.panelId, sheet });
  if (sheet.type === 'help') return h(HelpSheet, { key: 'help' });
  if (sheet.type === 'catalog') return h(CatalogSheet, { key: 'catalog:' + sheet.id, sheet });
  if (sheet.type === 'sticker') return h(StickerSheet, { key: 'sticker:' + sheet.id, sheet });
  return null;
}
