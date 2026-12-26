/* 知微外观引擎 v4 · 石墨纸感（无外部依赖）
   生成完整 M3 语义色：纸色 / 风格 / 点缀色 × 明暗 × 标准/增强对比度。
   公开接口保持精简：build(prefs) -> { css, surface, colors, prefs }，sample()，fromImage()，normalize()。 */
(function (root) {
  'use strict';

  const DEFAULT_SEED = '#4b5563';
  const DEFAULT_PREFS = { seed: DEFAULT_SEED, variant: 'tonal', paper: 'white', mode: 'system', contrast: 'system' };
  const VARIANTS = ['fidelity', 'tonal', 'vibrant', 'expressive', 'neutral', 'monochrome'];
  const PAPERS = ['white', 'cream', 'fog'];
  const MODES = ['system', 'light', 'dark'];
  const CONTRASTS = ['system', 'standard', 'medium', 'high'];

  // 纸面只做纸：不加主题色染色，保证长时间阅读时背景稳定、舒适。
  const PAPER = {
    white: {
      light: {
        canvas: '#f3f1ec', plate: '#fdfbf7', container: '#ebe7df', high: '#e3ded4', highest: '#dad4c8',
        dim: '#e6e2da', ink: '#1f1e1b', variant: '#5c574e', outline: '#8c8579', line: '#d3ccc0',
        logBg: '#efede7', logFg: '#282621', logDim: '#615d55', logLine: '#d8d2c7'
      },
      dark: {
        canvas: '#121314', plate: '#1b1c1e', container: '#232528', high: '#2b2e32', highest: '#35393e',
        dim: '#0d0e0f', ink: '#eeeae1', variant: '#b9b4a9', outline: '#908b81', line: '#3c3d3f',
        logBg: '#0f1011', logFg: '#e8e4da', logDim: '#9f9a90', logLine: '#303236'
      }
    },
    cream: {
      light: {
        canvas: '#f2e9d4', plate: '#fcf6e7', container: '#ece0c7', high: '#e3d4b7', highest: '#d8c7a5',
        dim: '#e6dcc5', ink: '#2a2418', variant: '#645845', outline: '#918269', line: '#d4c3a2',
        logBg: '#ede3cd', logFg: '#332b1c', logDim: '#6e614c', logLine: '#d6c6a8'
      },
      dark: {
        canvas: '#16130d', plate: '#211c13', container: '#2a2317', high: '#342b1d', highest: '#403524',
        dim: '#100e09', ink: '#f0e7d4', variant: '#c6b89f', outline: '#978a72', line: '#463d2d',
        logBg: '#110f0a', logFg: '#ece2cc', logDim: '#a8997f', logLine: '#3a3123'
      }
    },
    fog: {
      light: {
        canvas: '#edf0f2', plate: '#fbfcfc', container: '#e5eaee', high: '#dce2e7', highest: '#d1d9df',
        dim: '#e0e6ea', ink: '#1c2025', variant: '#53606a', outline: '#7d8a94', line: '#c4cdd4',
        logBg: '#e9edf0', logFg: '#23282e', logDim: '#5d6872', logLine: '#cdd5db'
      },
      dark: {
        canvas: '#0f1316', plate: '#181d22', container: '#20272d', high: '#293239', highest: '#333e46',
        dim: '#0a0d10', ink: '#e6edf1', variant: '#b5c1c9', outline: '#84929c', line: '#3a4650',
        logBg: '#0c0f12', logFg: '#dfe8ee', logDim: '#97a6b0', logLine: '#2e3942'
      }
    }
  };

  // 状态色固定且高对比，不随点缀色漂移。
  const STATUS = {
    light: {
      error: '#9f2a20', onError: '#fffaf8', errorContainer: '#f7ded9', onErrorContainer: '#61170f',
      warning: '#7a4c00', onWarning: '#fffaf0', warningContainer: '#f4e4bf', onWarningContainer: '#4a2e00',
      success: '#0d6048', onSuccess: '#f7fffb', successContainer: '#d5ecdf', onSuccessContainer: '#0a3d2d'
    },
    dark: {
      error: '#ffb4a8', onError: '#5a110b', errorContainer: '#4c1813', onErrorContainer: '#ffd9d3',
      warning: '#efc36f', onWarning: '#402b00', warningContainer: '#463516', onWarningContainer: '#f9e2b5',
      success: '#8dd9be', onSuccess: '#073a2c', successContainer: '#173f33', onSuccessContainer: '#b6efd9'
    }
  };

  /* ---------- 颜色空间：sRGB ↔ OKLab/OKLCH，保证跨色相明度一致 ---------- */
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
  const toLinear = (c) => (c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
  const toGamma = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055);
  function hexToRgb(hex) {
    let h = String(hex || '').replace('#', '').trim();
    if (h.length === 3) h = h.split('').map((x) => x + x).join('');
    if (!/^[0-9a-f]{6}$/i.test(h)) h = '4b5563';
    return [parseInt(h.slice(0, 2), 16) / 255, parseInt(h.slice(2, 4), 16) / 255, parseInt(h.slice(4, 6), 16) / 255];
  }
  function rgbToHex(rgb) {
    return '#' + rgb.map((v) => Math.round(clamp(v, 0, 1) * 255).toString(16).padStart(2, '0')).join('');
  }
  function rgbToOklab(rgb) {
    const r = toLinear(rgb[0]), g = toLinear(rgb[1]), b = toLinear(rgb[2]);
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    return [
      0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
      1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
      0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
    ];
  }
  function oklabToRgbRaw(L, a, b) {
    const l_ = L + 0.3963377774 * a + 0.2158037573 * b;
    const m_ = L - 0.1055613458 * a - 0.0638541728 * b;
    const s_ = L - 0.0894841775 * a - 1.2914855480 * b;
    const l = l_ * l_ * l_, m = m_ * m_ * m_, s = s_ * s_ * s_;
    return [
      toGamma(+4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
      toGamma(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
      toGamma(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s)
    ];
  }
  function oklch(L, C, H) {
    const rad = (H || 0) * Math.PI / 180;
    const a = Math.max(0, C) * Math.cos(rad), b = Math.max(0, C) * Math.sin(rad);
    let rgb = oklabToRgbRaw(L, a, b);
    if (rgb.some((v) => v < -0.0005 || v > 1.0005)) {
      let lo = 0, hi = Math.max(0, C);
      for (let i = 0; i < 18; i++) {
        const mid = (lo + hi) / 2;
        const test = oklabToRgbRaw(L, mid * Math.cos(rad), mid * Math.sin(rad));
        if (test.every((v) => v >= -0.0005 && v <= 1.0005)) lo = mid; else hi = mid;
      }
      rgb = oklabToRgbRaw(L, lo * Math.cos(rad), lo * Math.sin(rad));
    }
    return rgbToHex(rgb);
  }
  function hexToOklch(hex) {
    const [L, a, b] = rgbToOklab(hexToRgb(hex));
    return { l: L, c: Math.hypot(a, b), h: (Math.atan2(b, a) * 180 / Math.PI + 360) % 360 };
  }
  function relLum(hex) {
    const [r, g, b] = hexToRgb(hex).map(toLinear);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  }
  function contrastRatio(a, b) {
    const l1 = relLum(a), l2 = relLum(b);
    return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
  }
  function ensureContrast(hex, bg, min, dir) {
    // dir: -1 变深，+1 变浅
    if (contrastRatio(hex, bg) >= min) return hex;
    const lch = hexToOklch(hex);
    let best = hex;
    for (let i = 0; i < 40; i++) {
      const L = clamp(lch.l + dir * i * 0.012, 0.04, 0.98);
      const cand = oklch(L, lch.c, lch.h);
      best = cand;
      if (contrastRatio(cand, bg) >= min) return cand;
    }
    return best;
  }

  function normalize(input) {
    const p = input && typeof input === 'object' ? input : {};
    let seed = /^#[0-9a-f]{6}$/i.test(String(p.seed || '')) ? String(p.seed).toLowerCase() : DEFAULT_SEED;
    let variant = VARIANTS.includes(p.variant) ? p.variant : DEFAULT_PREFS.variant;
    // 旧版默认（靛青 · Fidelity）平滑迁移到新的石墨纸感，不覆盖用户主动选过的其他颜色。
    if (!p.paper && seed === '#5346c7' && variant === 'fidelity') { seed = DEFAULT_SEED; variant = DEFAULT_PREFS.variant; }
    return {
      seed,
      variant,
      paper: PAPERS.includes(p.paper) ? p.paper : DEFAULT_PREFS.paper,
      mode: MODES.includes(p.mode) ? p.mode : DEFAULT_PREFS.mode,
      contrast: CONTRASTS.includes(p.contrast) ? p.contrast : DEFAULT_PREFS.contrast
    };
  }

  function styleProfile(variant) {
    // 原色 / 柔和 / 素雅（其余旧值也给出合理气质）
    if (variant === 'fidelity') return { chroma: 1.0, tertiaryShift: 52, label: '原色' };
    if (variant === 'vibrant') return { chroma: 1.15, tertiaryShift: 64, label: '鲜明' };
    if (variant === 'expressive') return { chroma: 0.95, tertiaryShift: 78, label: '跳色' };
    if (variant === 'neutral') return { chroma: 0.13, tertiaryShift: 20, label: '素雅' };
    if (variant === 'monochrome') return { chroma: 0, tertiaryShift: 0, label: '黑白' };
    return { chroma: 0.70, tertiaryShift: 42, label: '柔和' };
  }

  function palette(mode, prefs, high) {
    const paper = PAPER[prefs.paper] || PAPER.white;
    const p = paper[mode];
    const dark = mode === 'dark';
    const base = hexToOklch(prefs.seed);
    const profile = styleProfile(prefs.variant);
    const c = clamp(base.c * profile.chroma, 0, 0.19);
    const hue = base.h;
    const t = (L, C, H) => oklch(L, C, H);
    const lift = high ? (dark ? 0.065 : -0.055) : 0;
    const ink = p.ink, plate = p.plate;

    // 状态色（增强对比度时进一步加深/提亮）
    const st = STATUS[mode];
    const error = high ? ensureContrast(st.error, plate, 7.2, dark ? 1 : -1) : st.error;
    const warning = high ? ensureContrast(st.warning, plate, 7.0, dark ? 1 : -1) : st.warning;
    const success = high ? ensureContrast(st.success, plate, 7.0, dark ? 1 : -1) : st.success;

    // 主色：亮色压暗、暗色提亮；始终保证对纸面的文字级对比度。
    const lP = clamp((dark ? 0.79 : 0.435) + lift, 0.28, 0.9);
    let primary = t(lP, clamp(c * (high ? 1.05 : 1), 0, 0.17), hue);
    primary = ensureContrast(primary, plate, high ? 7.0 : 4.8, dark ? 1 : -1);
    const onPrimary = dark ? t(0.17, Math.min(c * 0.25, 0.03), hue) : (high ? '#ffffff' : t(0.985, Math.min(c * 0.1, 0.012), hue));
    let primaryContainer = t(dark ? 0.27 : 0.915, clamp(c * (dark ? 0.38 : 0.30), 0, 0.045), hue);
    if (high) primaryContainer = t(dark ? 0.24 : 0.93, clamp(c * 0.26, 0, 0.035), hue);
    let onPrimaryContainer = t(dark ? 0.90 : 0.275, clamp(c * 0.45, 0, 0.065), hue);
    onPrimaryContainer = ensureContrast(onPrimaryContainer, primaryContainer, high ? 9.0 : 7.0, dark ? 1 : -1);

    const secondary = dark ? t(0.79, clamp(c * 0.36, 0, 0.055), hue) : t(0.455, clamp(c * 0.42, 0, 0.07), hue);
    const onSecondary = dark ? t(0.17, Math.min(c * 0.15, 0.02), hue) : t(0.985, Math.min(c * 0.08, 0.01), hue);
    const secondaryContainer = t(dark ? 0.25 : 0.925, clamp(c * (dark ? 0.28 : 0.24), 0, 0.04), hue);
    let onSecondaryContainer = t(dark ? 0.89 : 0.29, clamp(c * 0.38, 0, 0.055), hue);
    onSecondaryContainer = ensureContrast(onSecondaryContainer, secondaryContainer, 7.0, dark ? 1 : -1);

    const hT = (hue + profile.tertiaryShift + 360) % 360;
    const cT = c * 0.82;
    let tertiary = dark ? t(0.80, clamp(cT * 0.75, 0, 0.12), hT) : t(0.455, clamp(cT * 0.82, 0, 0.14), hT);
    tertiary = ensureContrast(tertiary, plate, 4.8, dark ? 1 : -1);
    const onTertiary = dark ? t(0.18, 0.02, hT) : t(0.985, 0.01, hT);
    const tertiaryContainer = t(dark ? 0.25 : 0.92, clamp(cT * 0.32, 0, 0.05), hT);
    let onTertiaryContainer = t(dark ? 0.89 : 0.28, clamp(cT * 0.45, 0, 0.07), hT);
    onTertiaryContainer = ensureContrast(onTertiaryContainer, tertiaryContainer, 7.0, dark ? 1 : -1);

    const roles = {
      primary, onPrimary, primaryContainer, onPrimaryContainer,
      secondary, onSecondary, secondaryContainer, onSecondaryContainer,
      tertiary, onTertiary, tertiaryContainer, onTertiaryContainer,
      error, onError: st.onError, errorContainer: st.errorContainer, onErrorContainer: st.onErrorContainer,
      warning, onWarning: st.onWarning, warningContainer: st.warningContainer, onWarningContainer: st.onWarningContainer,
      success, onSuccess: st.onSuccess, successContainer: st.successContainer, onSuccessContainer: st.onSuccessContainer,
      surface: dark ? p.canvas : p.canvas,
      surfaceDim: p.dim,
      surfaceBright: dark ? p.plate : p.plate,
      surfaceContainerLowest: dark ? p.dim : p.plate,
      surfaceContainerLow: dark ? p.plate : p.canvas,
      surfaceContainer: p.container,
      surfaceContainerHigh: p.high,
      surfaceContainerHighest: p.highest,
      onSurface: ink,
      onSurfaceVariant: p.variant,
      outline: p.outline,
      outlineVariant: p.line,
      inverseSurface: dark ? '#f0ece4' : '#2a2c30',
      inverseOnSurface: dark ? '#1d1f22' : '#f6f2ea',
      inversePrimary: t(dark ? 0.43 : 0.77, clamp(c * 0.75, 0, 0.13), hue),
      scrim: '#000000',
      shadow: '#000000'
    };
    // 增强对比度：正文与弱化文字也一起加强。
    if (high) {
      roles.onSurface = ensureContrast(ink, p.plate, 12, dark ? 1 : -1);
      roles.onSurfaceVariant = ensureContrast(p.variant, p.plate, 7.0, dark ? 1 : -1);
      roles.outline = ensureContrast(p.outline, p.plate, 4.0, dark ? 1 : -1);
      roles.outlineVariant = ensureContrast(p.line, p.plate, 2.6, dark ? 1 : -1);
    }
    const toneChatBg = dark ? '#1c3a34' : '#dcebe3';
    const toneChatFg = dark ? '#a5e3d0' : '#1c5a48';
    const toneGroupBg = dark ? '#3d2a20' : '#f5e1d3';
    const toneGroupFg = dark ? '#f0b79a' : '#7c3b1c';
    const toneFeedBg = dark ? '#3a3020' : '#f5ebd2';
    const toneFeedFg = dark ? '#efd394' : '#6b4a11';
    const toneMediaBg = dark ? '#3b2432' : '#f3dfe7';
    const toneMediaFg = dark ? '#efaccb' : '#7e3259';
    const toneSystemBg = dark ? '#203140' : '#dfe8f2';
    const toneSystemFg = dark ? '#accbe8' : '#2c4d70';
    // AI 图标使用主题色容器，保证 7:1 以上对比度。
    roles.aiBg = primaryContainer;
    roles.aiFg = onPrimaryContainer;
    return {
      roles,
      extra: {
        heroA: dark ? t(0.32, clamp(c * 0.5, 0, 0.06), hue) : t(0.90, clamp(c * 0.36, 0, 0.04), hue),
        heroB: dark ? t(0.22, clamp(c * 0.45, 0, 0.05), hue) : t(0.955, clamp(c * 0.28, 0, 0.03), hue),
        heroFg: ink,
        heroDim: p.variant,
        onHeroFill: primary,
        onHeroInk: onPrimary,
        accent: tertiary,
        logBg: p.logBg, logFg: p.logFg, logDim: p.logDim, logLine: p.logLine,
        selectedFg: onSecondaryContainer,
        paper: p,
        tones: {
          chatBg: toneChatBg, chatFg: toneChatFg, groupBg: toneGroupBg, groupFg: toneGroupFg,
          feedBg: toneFeedBg, feedFg: toneFeedFg, mediaBg: toneMediaBg, mediaFg: toneMediaFg,
          systemBg: toneSystemBg, systemFg: toneSystemFg
        },
        surface: dark ? p.canvas : p.canvas
      }
    };
  }

  const SCHEME_VARS = [
    ['primary', 'primary'], ['on-primary', 'onPrimary'], ['primary-container', 'primaryContainer'], ['on-primary-container', 'onPrimaryContainer'],
    ['secondary', 'secondary'], ['on-secondary', 'onSecondary'], ['secondary-container', 'secondaryContainer'], ['on-secondary-container', 'onSecondaryContainer'],
    ['tertiary', 'tertiary'], ['on-tertiary', 'onTertiary'], ['tertiary-container', 'tertiaryContainer'], ['on-tertiary-container', 'onTertiaryContainer'],
    ['error', 'error'], ['on-error', 'onError'], ['error-container', 'errorContainer'], ['on-error-container', 'onErrorContainer'],
    ['warning', 'warning'], ['on-warning', 'onWarning'], ['warning-container', 'warningContainer'], ['on-warning-container', 'onWarningContainer'],
    ['success', 'success'], ['on-success', 'onSuccess'], ['success-container', 'successContainer'], ['on-success-container', 'onSuccessContainer'],
    ['surface', 'surface'], ['surface-dim', 'surfaceDim'], ['surface-bright', 'surfaceBright'],
    ['surface-container-lowest', 'surfaceContainerLowest'], ['surface-container-low', 'surfaceContainerLow'],
    ['surface-container', 'surfaceContainer'], ['surface-container-high', 'surfaceContainerHigh'],
    ['surface-container-highest', 'surfaceContainerHighest'],
    ['on-surface', 'onSurface'], ['on-surface-variant', 'onSurfaceVariant'], ['outline', 'outline'], ['outline-variant', 'outlineVariant'],
    ['inverse-surface', 'inverseSurface'], ['inverse-on-surface', 'inverseOnSurface'], ['inverse-primary', 'inversePrimary'],
    ['scrim', 'scrim'], ['shadow', 'shadow']
  ];

  function declarations(mode, prefs, high) {
    const built = palette(mode, prefs, high);
    const r = built.roles, x = built.extra;
    const lines = SCHEME_VARS.map(([name, key]) => '--md-sys-color-' + name + ':' + r[key] + ';');
    lines.push(
      '--zw-hero-a:' + x.heroA + ';', '--zw-hero-b:' + x.heroB + ';', '--zw-hero-fg:' + x.heroFg + ';',
      '--zw-hero-dim:' + x.heroDim + ';', '--zw-on-hero-fill:' + x.onHeroFill + ';', '--zw-on-hero-ink:' + x.onHeroInk + ';',
      '--zw-accent:' + x.accent + ';', '--zw-log-bg:' + x.logBg + ';', '--zw-log-fg:' + x.logFg + ';',
      '--zw-log-dim:' + x.logDim + ';', '--zw-log-line:' + x.logLine + ';', '--zw-selected-fg:' + x.selectedFg + ';',
      '--zw-tone-ai-bg:' + r.aiBg + ';', '--zw-tone-ai-fg:' + r.aiFg + ';',
      '--zw-tone-chat-bg:' + x.tones.chatBg + ';', '--zw-tone-chat-fg:' + x.tones.chatFg + ';',
      '--zw-tone-group-bg:' + x.tones.groupBg + ';', '--zw-tone-group-fg:' + x.tones.groupFg + ';',
      '--zw-tone-feed-bg:' + x.tones.feedBg + ';', '--zw-tone-feed-fg:' + x.tones.feedFg + ';',
      '--zw-tone-media-bg:' + x.tones.mediaBg + ';', '--zw-tone-media-fg:' + x.tones.mediaFg + ';',
      '--zw-tone-system-bg:' + x.tones.systemBg + ';', '--zw-tone-system-fg:' + x.tones.systemFg + ';',
      '--zw-ai-bg:' + r.aiBg + ';', '--zw-ai-fg:' + r.aiFg + ';'
    );
    return lines.join('');
  }

  function build(input) {
    const prefs = normalize(input);
    const forceHigh = prefs.contrast === 'high' || prefs.contrast === 'medium';
    const lightDecl = declarations('light', prefs, false);
    const darkDecl = declarations('dark', prefs, false);
    const blocks = [
      ':root[data-theme="light"]:root{color-scheme:light;' + lightDecl + '}',
      ':root[data-theme="dark"]:root{color-scheme:dark;' + darkDecl + '}'
    ];
    if (forceHigh) {
      blocks.push(':root[data-theme="light"][data-contrast="high"]:root{color-scheme:light;' + declarations('light', prefs, true) + '}');
      blocks.push(':root[data-theme="dark"][data-contrast="high"]:root{color-scheme:dark;' + declarations('dark', prefs, true) + '}');
    } else {
      blocks.push('@media (prefers-contrast: more){:root[data-theme="light"]:root{color-scheme:light;' + declarations('light', prefs, true) + '}}');
      blocks.push('@media (prefers-contrast: more){:root[data-theme="dark"]:root{color-scheme:dark;' + declarations('dark', prefs, true) + '}}');
    }
    const light = palette('light', prefs, false), dark = palette('dark', prefs, false);
    return {
      prefs,
      css: blocks.join('\n'),
      surface: { light: light.extra.surface, dark: dark.extra.surface },
      colors: { light: light.roles, dark: dark.roles },
      highContrast: forceHigh
    };
  }

  function sample(seed, variant) {
    const prefs = normalize({ seed, variant });
    const light = palette('light', prefs, false);
    const r = light.roles;
    return { primary: r.primary, secondary: r.secondaryContainer, tertiary: r.tertiary };
  }

  function fromImage(data, max = 4) {
    if (!data || data.length < 4) return [];
    const buckets = new Map();
    const step = Math.max(4, Math.floor(data.length / 4096) * 4);
    for (let i = 0; i < data.length - 3; i += step) {
      if (data[i + 3] < 180) continue;
      const r = data[i], g = data[i + 1], b = data[i + 2];
      const key = ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4);
      let e = buckets.get(key);
      if (!e) { e = [0, 0, 0, 0]; buckets.set(key, e); }
      e[0] += r; e[1] += g; e[2] += b; e[3]++;
    }
    if (!buckets.size) return [];
    const avg = Array.from(buckets.values()).map((e) => e.slice(0, 3).map((v) => v / e[3] / 255));
    const scored = avg.map((rgb) => {
      const lch = hexToOklch(rgbToHex(rgb));
      const sat = lch.c;
      const mid = 1 - Math.abs(lch.l - 0.55) * 1.25;
      return { hex: rgbToHex(rgb), score: sat * 1.6 + Math.max(0, mid) * 0.5, l: lch.l, c: lch.c, h: lch.h };
    }).filter((x) => x.l > 0.16 && x.l < 0.9);
    scored.sort((a, b) => b.score - a.score);
    const picked = [];
    for (const item of scored) {
      if (picked.some((p) => Math.abs(p.h - item.h) < 24 && Math.abs(p.l - item.l) < 0.18)) continue;
      // 归一化到更适合作为主题色的明度与彩度，避免过亮/过灰。
      const lch = hexToOklch(item.hex);
      picked.push({ hex: oklch(clamp(lch.l, 0.34, 0.62), clamp(lch.c, 0.035, 0.17), lch.h), h: lch.h, l: lch.l });
      if (picked.length >= max) break;
    }
    return picked.map((p) => p.hex);
  }

  root.ZwTheme = {
    DEFAULT_SEED, DEFAULT_PREFS, PAPERS, VARIANTS, MODES, CONTRASTS, PAPER,
    build, sample, fromImage, normalize, contrastRatio, hexToOklch, oklch
  };
})(typeof window !== 'undefined' ? window : globalThis);
