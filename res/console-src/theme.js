/* 知微外观引擎 v5 · shadcn/ui 语义令牌（无外部依赖）
   生成完整背景/前景语义色：基底（Neutral / Stone / Slate）× 强调样式 × 强调色 × 明暗 × 对比度。
   公开接口保持精简：build(prefs) -> { css, surface, colors, prefs }，sample()，fromImage()，normalize()。 */
(function (root) {
  'use strict';

  const DEFAULT_SEED = '#18181b';
  const DEFAULT_PREFS = { seed: DEFAULT_SEED, variant: 'tonal', paper: 'white', mode: 'system', contrast: 'system' };
  const VARIANTS = ['fidelity', 'tonal', 'vibrant', 'expressive', 'neutral', 'monochrome'];
  const PAPERS = ['white', 'cream', 'fog'];
  const MODES = ['system', 'light', 'dark'];
  const CONTRASTS = ['system', 'standard', 'medium', 'high'];

  // shadcn/ui 基底色板：Neutral（zinc）/ Stone（暖石）/ Slate（冷板岩）。
  const PAPER = {
    white: {
      light: {
        canvas: '#fafafa', plate: '#ffffff', container: '#f4f4f5', high: '#e4e4e7', highest: '#d4d4d8',
        dim: '#f4f4f5', ink: '#09090b', variant: '#52525b', outline: '#a1a1aa', line: '#e4e4e7',
        logBg: '#fafafa', logFg: '#18181b', logDim: '#71717a', logLine: '#e4e4e7'
      },
      dark: {
        canvas: '#09090b', plate: '#111113', container: '#18181b', high: '#27272a', highest: '#3f3f46',
        dim: '#050506', ink: '#fafafa', variant: '#a1a1aa', outline: '#71717a', line: '#27272a',
        logBg: '#0b0b0d', logFg: '#e4e4e7', logDim: '#71717a', logLine: '#27272a'
      }
    },
    cream: {
      light: {
        canvas: '#fafaf9', plate: '#ffffff', container: '#f5f5f4', high: '#e7e5e4', highest: '#d6d3d1',
        dim: '#f5f5f4', ink: '#0c0a09', variant: '#57534e', outline: '#a8a29e', line: '#e7e5e4',
        logBg: '#fafaf9', logFg: '#1c1917', logDim: '#78716c', logLine: '#e7e5e4'
      },
      dark: {
        canvas: '#0c0a09', plate: '#1c1917', container: '#292524', high: '#44403c', highest: '#57534e',
        dim: '#050505', ink: '#fafaf9', variant: '#a8a29e', outline: '#78716c', line: '#292524',
        logBg: '#0a0908', logFg: '#e7e5e4', logDim: '#a8a29e', logLine: '#292524'
      }
    },
    fog: {
      light: {
        canvas: '#f8fafc', plate: '#ffffff', container: '#f1f5f9', high: '#e2e8f0', highest: '#cbd5e1',
        dim: '#f1f5f9', ink: '#020617', variant: '#475569', outline: '#94a3b8', line: '#e2e8f0',
        logBg: '#f8fafc', logFg: '#0f172a', logDim: '#64748b', logLine: '#e2e8f0'
      },
      dark: {
        canvas: '#020617', plate: '#0f172a', container: '#1e293b', high: '#334155', highest: '#475569',
        dim: '#01040f', ink: '#f8fafc', variant: '#94a3b8', outline: '#64748b', line: '#1e293b',
        logBg: '#020617', logFg: '#e2e8f0', logDim: '#94a3b8', logLine: '#1e293b'
      }
    }
  };

  // 状态色固定且高对比，不随点缀色漂移。
  const STATUS = {
    light: {
      error: '#dc2626', onError: '#fafafa', errorContainer: '#fee2e2', onErrorContainer: '#7f1d1d',
      warning: '#b45309', onWarning: '#fffbeb', warningContainer: '#fef3c7', onWarningContainer: '#78350f',
      success: '#047857', onSuccess: '#f0fdf4', successContainer: '#d1fae5', onSuccessContainer: '#064e3b'
    },
    dark: {
      error: '#f87171', onError: '#450a0a', errorContainer: '#450a0a', onErrorContainer: '#fecaca',
      warning: '#fbbf24', onWarning: '#451a03', warningContainer: '#451a03', onWarningContainer: '#fde68a',
      success: '#34d399', onSuccess: '#022c22', successContainer: '#064e3b', onSuccessContainer: '#a7f3d0'
    }
  };

  /* ---------- 颜色空间：sRGB ↔ OKLab/OKLCH，保证跨色相明度一致 ---------- */
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
  const toLinear = (c) => (c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
  const toGamma = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055);
  function hexToRgb(hex) {
    let h = String(hex || '').replace('#', '').trim();
    if (h.length === 3) h = h.split('').map((x) => x + x).join('');
    if (!/^[0-9a-f]{6}$/i.test(h)) h = '18181b';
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
    // 旧版默认（靛青 · Fidelity / 石墨纸感 #4b5563）平滑迁移到 shadcn 中性默认，不覆盖用户主动选过的其他颜色。
    if (!p.paper && seed === '#5346c7' && variant === 'fidelity') { seed = DEFAULT_SEED; variant = DEFAULT_PREFS.variant; }
    if ((!p.paper || p.paper === 'white') && seed === '#4b5563' && variant === 'tonal') { seed = DEFAULT_SEED; }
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

    // shadcn/ui primary：近黑（亮色）/ 近白（暗色）为主操作；有色强调保留色相并保证文字级对比度。
    const neutral = base.c < 0.015;
    const lP = neutral ? (dark ? 0.985 : 0.205) : clamp((dark ? 0.78 : 0.42) + lift, 0.28, 0.9);
    let primary = t(lP, neutral ? 0 : clamp(c * (high ? 1.05 : 1), 0, 0.17), hue);
    primary = ensureContrast(primary, plate, high ? 7.0 : 4.8, dark ? 1 : -1);
    const onPrimary = neutral ? (dark ? '#09090b' : '#fafafa') : (dark ? t(0.17, Math.min(c * 0.25, 0.03), hue) : (high ? '#ffffff' : t(0.985, Math.min(c * 0.1, 0.012), hue)));
    let primaryContainer = neutral ? (dark ? '#27272a' : '#f4f4f5') : t(dark ? 0.27 : 0.915, clamp(c * (dark ? 0.38 : 0.30), 0, 0.045), hue);
    if (high) primaryContainer = neutral ? (dark ? '#1f1f23' : '#ebebee') : t(dark ? 0.24 : 0.93, clamp(c * 0.26, 0, 0.035), hue);
    let onPrimaryContainer = neutral ? (dark ? '#fafafa' : '#18181b') : t(dark ? 0.90 : 0.275, clamp(c * 0.45, 0, 0.065), hue);
    onPrimaryContainer = ensureContrast(onPrimaryContainer, primaryContainer, high ? 9.0 : 7.0, dark ? 1 : -1);

    const secondary = neutral ? (dark ? '#e4e4e7' : '#3f3f46') : (dark ? t(0.79, clamp(c * 0.36, 0, 0.055), hue) : t(0.455, clamp(c * 0.42, 0, 0.07), hue));
    const onSecondary = neutral ? (dark ? '#18181b' : '#fafafa') : (dark ? t(0.17, Math.min(c * 0.15, 0.02), hue) : t(0.985, Math.min(c * 0.08, 0.01), hue));
    const secondaryContainer = neutral ? (dark ? '#27272a' : '#f4f4f5') : t(dark ? 0.25 : 0.925, clamp(c * (dark ? 0.28 : 0.24), 0, 0.04), hue);
    let onSecondaryContainer = neutral ? (dark ? '#f4f4f5' : '#18181b') : t(dark ? 0.89 : 0.29, clamp(c * 0.38, 0, 0.055), hue);
    onSecondaryContainer = ensureContrast(onSecondaryContainer, secondaryContainer, 7.0, dark ? 1 : -1);

    const hT = (hue + profile.tertiaryShift + 360) % 360;
    const cT = c * 0.82;
    let tertiary = neutral ? (dark ? '#a1a1aa' : '#52525b') : (dark ? t(0.80, clamp(cT * 0.75, 0, 0.12), hT) : t(0.455, clamp(cT * 0.82, 0, 0.14), hT));
    tertiary = ensureContrast(tertiary, plate, 4.8, dark ? 1 : -1);
    const onTertiary = neutral ? (dark ? '#09090b' : '#fafafa') : (dark ? t(0.18, 0.02, hT) : t(0.985, 0.01, hT));
    const tertiaryContainer = neutral ? (dark ? '#27272a' : '#f4f4f5') : t(dark ? 0.25 : 0.92, clamp(cT * 0.32, 0, 0.05), hT);
    let onTertiaryContainer = neutral ? (dark ? '#fafafa' : '#18181b') : t(dark ? 0.89 : 0.28, clamp(cT * 0.45, 0, 0.07), hT);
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
    const toneChatBg = dark ? '#172554' : '#eff6ff';
    const toneChatFg = dark ? '#93c5fd' : '#1d4ed8';
    const toneGroupBg = dark ? '#431407' : '#fff7ed';
    const toneGroupFg = dark ? '#fdba74' : '#c2410c';
    const toneFeedBg = dark ? '#422006' : '#fefce8';
    const toneFeedFg = dark ? '#fde047' : '#a16207';
    const toneMediaBg = dark ? '#500724' : '#fdf2f8';
    const toneMediaFg = dark ? '#f9a8d4' : '#be185d';
    const toneSystemBg = dark ? '#082f49' : '#f0f9ff';
    const toneSystemFg = dark ? '#7dd3fc' : '#0369a1';
    // AI 图标：中性基底使用翡翠信号色，有色强调沿用主色容器。
    roles.aiBg = neutral ? (dark ? '#022c22' : '#ecfdf5') : primaryContainer;
    roles.aiFg = neutral ? (dark ? '#6ee7b7' : '#047857') : onPrimaryContainer;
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
