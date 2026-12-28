/* 知微外观引擎 v6 · Lumen 澄明（无外部依赖）
   输入 { seed, variant, paper, mode, contrast }，输出完整语义令牌：
   画布/表面/墨色/描边/强调色/状态色/玻璃质感/图标色板。
   公开接口：build(prefs) → { prefs, css, surface, sample }，sample()，fromImage()，normalize()，contrastRatio()。 */
(function (root) {
  'use strict';

  const DEFAULT_SEED = '#10b981';
  const DEFAULT_PREFS = { seed: DEFAULT_SEED, variant: 'tonal', paper: 'white', mode: 'system', contrast: 'system' };
  const VARIANTS = ['fidelity', 'tonal', 'neutral'];
  const PAPERS = ['white', 'cream', 'fog'];
  const MODES = ['system', 'light', 'dark'];
  const CONTRASTS = ['system', 'standard', 'medium', 'high'];

  /* 三张纸：晨白 / 暖纸 / 雾蓝。每组手调 16 级中性色，明暗各自成篇。 */
  const PAPER = {
    white: {
      light: {
        bg: '#f4f4f2', bgDim: '#ecece9', surface: '#ffffff', s2: '#f0f0ed', s3: '#e7e7e3', s4: '#dbdbd6',
        line: '#e7e7e3', line2: '#d5d5cf', ink: '#101012', ink2: '#4e4e55', ink3: '#6c6c75', ink4: '#a2a2a9'
      },
      dark: {
        bg: '#0a0b0c', bgDim: '#050506', surface: '#141517', s2: '#1b1d1f', s3: '#25282b', s4: '#303438',
        line: '#232629', line2: '#33373c', ink: '#f3f4f3', ink2: '#aeb3b9', ink3: '#82878f', ink4: '#5b6067'
      }
    },
    cream: {
      light: {
        bg: '#f6f3ee', bgDim: '#ede9e2', surface: '#fffdf9', s2: '#f1ede6', s3: '#e8e3da', s4: '#dcd6cc',
        line: '#e8e3da', line2: '#d7d0c4', ink: '#17130f', ink2: '#57504a', ink3: '#736b63', ink4: '#a9a198'
      },
      dark: {
        bg: '#0d0b09', bgDim: '#080706', surface: '#171410', s2: '#1f1b16', s3: '#29251e', s4: '#342f27',
        line: '#27221c', line2: '#39332b', ink: '#f4f1ea', ink2: '#b3aca1', ink3: '#888076', ink4: '#5f584f'
      }
    },
    fog: {
      light: {
        bg: '#f2f5f8', bgDim: '#e8edf2', surface: '#ffffff', s2: '#edf1f5', s3: '#e2e8ef', s4: '#d5dde5',
        line: '#e3e9ef', line2: '#ced7e0', ink: '#0c1219', ink2: '#48535f', ink3: '#5d6976', ink4: '#9aa5b1'
      },
      dark: {
        bg: '#0a0d11', bgDim: '#050709', surface: '#11161b', s2: '#181d24', s3: '#212830', s4: '#2b333d',
        line: '#1f252d', line2: '#2f3843', ink: '#eef2f6', ink2: '#a7b1bc', ink3: '#7d8894', ink4: '#57616c'
      }
    }
  };

  const STATUS = {
    light: {
      ok: '#047857', okSoft: '#e3f4ed', okSoftInk: '#065f46',
      warn: '#b45309', warnSoft: '#fbf1df', warnSoftInk: '#92400e',
      err: '#d92d20', errSoft: '#fdebe9', errSoftInk: '#b42318',
      info: '#1d64e8', infoSoft: '#e8f0fe', infoSoftInk: '#1d4ed8'
    },
    dark: {
      ok: '#4ade80', okSoft: '#0d2f23', okSoftInk: '#86efac',
      warn: '#fbbf24', warnSoft: '#33240b', warnSoftInk: '#fcd34d',
      err: '#f87171', errSoft: '#3b1514', errSoftInk: '#fca5a5',
      info: '#60a5fa', infoSoft: '#12233f', infoSoftInk: '#93c5fd'
    }
  };

  /* ---------- 颜色空间：sRGB ↔ OKLab/OKLCH ---------- */
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
  const toLinear = (c) => (c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
  const toGamma = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * Math.pow(c, 1 / 2.4) - 0.055);
  function hexToRgb(hex) {
    let h = String(hex || '').replace('#', '').trim();
    if (h.length === 3) h = h.split('').map((x) => x + x).join('');
    if (!/^[0-9a-f]{6}$/i.test(h)) h = '10b981';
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
    if (contrastRatio(hex, bg) >= min) return hex;
    const lch = hexToOklch(hex);
    let best = hex;
    for (let i = 1; i <= 50; i++) {
      const L = clamp(lch.l + dir * i * 0.011, 0.03, 0.99);
      const cand = oklch(L, lch.c * (1 - i * 0.008), lch.h);
      best = cand;
      if (contrastRatio(cand, bg) >= min) return cand;
    }
    return best;
  }

  function normalize(input) {
    const p = input && typeof input === 'object' ? input : {};
    let seed = /^#[0-9a-f]{6}$/i.test(String(p.seed || '')) ? String(p.seed).toLowerCase() : DEFAULT_SEED;
    let variant = VARIANTS.includes(p.variant) ? p.variant : DEFAULT_PREFS.variant;
    // 旧引擎值折叠到三档风格；旧默认玄墨（#18181b / #09090b 等）视为默认翡翠，让老用户也看到全新品牌色。
    if (variant === 'vibrant') variant = 'fidelity';
    if (variant === 'expressive') variant = 'fidelity';
    if (variant === 'monochrome' || variant === 'neutral') variant = 'neutral';
    if (seed === '#18181b' || seed === '#09090b' || seed === '#171717' || seed === '#4b5563' || seed === '#52525b') seed = DEFAULT_SEED;
    return {
      seed,
      variant,
      paper: PAPERS.includes(p.paper) ? p.paper : DEFAULT_PREFS.paper,
      mode: MODES.includes(p.mode) ? p.mode : DEFAULT_PREFS.mode,
      contrast: CONTRASTS.includes(p.contrast) ? p.contrast : DEFAULT_PREFS.contrast
    };
  }

  function styleProfile(variant) {
    if (variant === 'fidelity') return { chroma: 1.18, soft: 0.30, label: '鲜明' };
    if (variant === 'neutral') return { chroma: 0.22, soft: 0.10, label: '克制' };
    return { chroma: 0.88, soft: 0.22, label: '平衡' };
  }

  /* 语义令牌：一套 palette 同时产出 CSS 声明与色板样本。 */
  function declarations(mode, prefs, high) {
    const paper = (PAPER[prefs.paper] || PAPER.white)[mode];
    const dark = mode === 'dark';
    const base = hexToOklch(prefs.seed);
    const prof = styleProfile(prefs.variant);
    const neutral = base.c < 0.022;
    const H = base.h;
    const C = clamp(base.c * prof.chroma, 0, 0.19);
    const t = (L, c, h) => oklch(L, c, h === undefined ? H : h);
    const surface = paper.surface;
    const st = STATUS[mode];
    const dir = dark ? 1 : -1;

    // 强调色：亮色压到文字级对比度，暗色提亮；中性种子退化为墨色。
    let accent = neutral
      ? (dark ? '#f4f4f5' : '#17171a')
      : t((dark ? 0.81 : 0.545) + (high ? (dark ? 0.04 : -0.03) : 0), C, H);
    accent = ensureContrast(accent, dark ? paper.bg : surface, dark ? 8.0 : 4.7, dir);
    if (!dark) {
      accent = ensureContrast(accent, paper.s2, neutral ? 10.5 : 4.7, -1);
      if (!neutral) {
        accent = ensureContrast(accent, paper.bg, 4.6, -1);
        accent = ensureContrast(accent, paper.s3, 4.55, -1);
      }
    } else {
      accent = ensureContrast(accent, paper.s3, 4.6, 1);
    }
    const aL = hexToOklch(accent);
    const accentHover = neutral
      ? (dark ? '#ffffff' : '#000000')
      : t(clamp(aL.l + (dark ? 0.055 : -0.055), 0.2, 0.97), aL.c, aL.h);
    const accentInk = neutral ? (dark ? '#111113' : '#fafafa') : ensureContrast(t(dark ? 0.17 : 0.99, Math.min(C * 0.32, 0.04), H), accent, 7.0, dark ? -1 : 1);
    const accentSoft = neutral ? paper.s2 : t(dark ? 0.255 : 0.955, Math.min(C * prof.soft, 0.038), H);
    let accentSoftInk = neutral ? paper.ink : t(dark ? 0.885 : 0.36, Math.min(C * 0.62, 0.105), H);
    accentSoftInk = ensureContrast(accentSoftInk, accentSoft, high ? 9.0 : 6.6, dir);
    const accentLine = neutral ? paper.line2 : t(dark ? 0.39 : 0.845, Math.min(C * 0.42, 0.065), H);
    const ring = neutral ? 'rgba(120,120,128,.38)' : (dark ? 'rgba(255,255,255,.26)' : 'rgba(0,0,0,.16)');

    // 状态色：基础模式保证在纸面与卡片上都 ≥ 4.6:1，高对比模式再提到 ≥ 7:1。
    const sMin = high ? 7.0 : 4.6;
    const statusTone = (c) => { let x = ensureContrast(c, paper.bg, sMin, dir); x = ensureContrast(x, surface, sMin, dir); return x; };
    const ok = statusTone(st.ok);
    const warn = statusTone(st.warn);
    const err = statusTone(st.err);
    const info = statusTone(st.info);
    const okSoftInk = high ? ensureContrast(st.okSoftInk, st.okSoft, 9.0, dir) : ensureContrast(st.okSoftInk, st.okSoft, 6.2, dir);
    const warnSoftInk = high ? ensureContrast(st.warnSoftInk, st.warnSoft, 9.0, dir) : ensureContrast(st.warnSoftInk, st.warnSoft, 6.2, dir);
    const errSoftInk = high ? ensureContrast(st.errSoftInk, st.errSoft, 9.0, dir) : ensureContrast(st.errSoftInk, st.errSoft, 6.2, dir);
    const infoSoftInk = high ? ensureContrast(st.infoSoftInk, st.infoSoft, 9.0, dir) : ensureContrast(st.infoSoftInk, st.infoSoft, 6.2, dir);

    // 分区色板：六种语义色相，低彩度底 + 深字色。
    const tone = (h) => {
      const hue = (h + (dark ? 12 : 0)) % 360;
      const bg = dark ? t(0.275, 0.045, hue) : t(0.945, 0.038, hue);
      let fg = dark ? t(0.86, 0.095, hue) : t(0.42, 0.115, hue);
      fg = ensureContrast(fg, bg, high ? 8.0 : 5.2, dir);
      return [bg, fg];
    };
    const [aiBg, aiFg] = neutral ? [dark ? '#0d2f23' : '#e3f4ed', dark ? '#86efac' : '#047857'] : [accentSoft, accentSoftInk];
    const [chatBg, chatFg] = tone(28);
    const [groupBg, groupFg] = tone(252);
    const [mediaBg, mediaFg] = tone(305);
    const [feedBg, feedFg] = tone(78);
    const [systemBg, systemFg] = tone(205);

    // 增强对比度：文字与描边一起加强。
    let ink2 = paper.ink2, ink3 = paper.ink3, line2 = paper.line2;
    ink2 = ensureContrast(ink2, paper.s2, 7.0, dir);
    ink3 = ensureContrast(ink3, paper.s2, 4.55, dir);
    if (high) {
      ink2 = ensureContrast(paper.ink2, surface, 7.0, dir);
      ink3 = ensureContrast(paper.ink3, surface, 5.5, dir);
      line2 = ensureContrast(paper.line2, surface, 2.2, dir);
    }
    const glass = dark ? (prefs.paper === 'cream' ? '#14110d' : prefs.paper === 'fog' ? '#0f1419' : '#111214') : (prefs.paper === 'cream' ? '#faf7f2' : prefs.paper === 'fog' ? '#f7fafc' : '#f8f8f7');
    const glowHue = neutral ? 160 : H;
    const heroGlowA = dark ? t(0.58, Math.min(C * 0.85, 0.14), glowHue) : t(0.88, Math.min(C * 0.55, 0.07), glowHue);
    const heroGlowB = dark ? t(0.52, 0.09, 78) : t(0.9, 0.06, 82);

    const termBg = dark ? paper.bgDim : paper.s2;
    const termInk = ensureContrast(paper.ink2, termBg, 7.0, dir);
    const termDim = ensureContrast(ink3, termBg, 4.6, dir);
    const d = {
      '--bg': paper.bg, '--bg-dim': paper.bgDim, '--surface': paper.surface, '--surface-2': paper.s2,
      '--surface-3': paper.s3, '--surface-4': paper.s4,
      '--ink': paper.ink, '--ink-2': ink2, '--ink-3': ink3, '--ink-4': paper.ink4,
      '--line': paper.line, '--line-2': line2, '--line-3': ensureContrast(line2, surface, 1.8, dir),
      '--accent': accent, '--accent-hover': accentHover, '--accent-ink': accentInk,
      '--accent-soft': accentSoft, '--accent-soft-ink': accentSoftInk, '--accent-line': accentLine,
      '--ring': ring,
      '--ok': ok, '--ok-soft': st.okSoft, '--ok-soft-ink': okSoftInk,
      '--warn': warn, '--warn-soft': st.warnSoft, '--warn-soft-ink': warnSoftInk,
      '--err': err, '--err-soft': st.errSoft, '--err-soft-ink': errSoftInk,
      '--info': info, '--info-soft': st.infoSoft, '--info-soft-ink': infoSoftInk,
      '--inverse': dark ? paper.ink : '#17181b', '--inverse-ink': dark ? '#111113' : '#f7f7f6',
      '--glass': glass, '--glass-line': dark ? 'rgba(255,255,255,.09)' : 'rgba(15,18,22,.08)',
      '--hero-glow-a': heroGlowA, '--hero-glow-b': heroGlowB,
      '--term-bg': termBg, '--term-ink': termInk,
      '--term-dim': termDim, '--term-line': paper.line,
      '--tone-ai-bg': aiBg, '--tone-ai-fg': aiFg,
      '--tone-chat-bg': chatBg, '--tone-chat-fg': chatFg,
      '--tone-group-bg': groupBg, '--tone-group-fg': groupFg,
      '--tone-media-bg': mediaBg, '--tone-media-fg': mediaFg,
      '--tone-feed-bg': feedBg, '--tone-feed-fg': feedFg,
      '--tone-system-bg': systemBg, '--tone-system-fg': systemFg,
      '--meta-theme': paper.bg
    };
    return Object.keys(d).map((k) => k + ':' + d[k] + ';').join('');
  }

  function build(input) {
    const prefs = normalize(input);
    const forceHigh = prefs.contrast === 'high' || prefs.contrast === 'medium';
    const light = declarations('light', prefs, false);
    const dark = declarations('dark', prefs, false);
    const blocks = [
      ':root[data-theme="light"]:root{color-scheme:light;' + light + '}',
      ':root[data-theme="dark"]:root{color-scheme:dark;' + dark + '}'
    ];
    if (forceHigh) {
      blocks.push(':root[data-theme="light"][data-contrast="high"]:root{color-scheme:light;' + declarations('light', prefs, true) + '}');
      blocks.push(':root[data-theme="dark"][data-contrast="high"]:root{color-scheme:dark;' + declarations('dark', prefs, true) + '}');
    } else {
      blocks.push('@media (prefers-contrast: more){:root[data-theme="light"]:root{color-scheme:light;' + declarations('light', prefs, true) + '}}');
      blocks.push('@media (prefers-contrast: more){:root[data-theme="dark"]:root{color-scheme:dark;' + declarations('dark', prefs, true) + '}}');
    }
    const lp = (PAPER[prefs.paper] || PAPER.white).light, dp = (PAPER[prefs.paper] || PAPER.white).dark;
    return { prefs, css: blocks.join('\n'), surface: { light: lp.bg, dark: dp.bg }, highContrast: forceHigh };
  }

  function sample(seed, variant) {
    const prefs = normalize({ seed, variant });
    const css = declarations('light', prefs, false);
    const get = (k) => (css.match(new RegExp(k + ':([^;]+);')) || [])[1] || '';
    return { accent: get('--accent'), soft: get('--accent-soft'), ink: get('--accent-soft-ink') };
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
      const mid = 1 - Math.abs(lch.l - 0.55) * 1.25;
      return { hex: rgbToHex(rgb), score: lch.c * 1.6 + Math.max(0, mid) * 0.5, l: lch.l, c: lch.c, h: lch.h };
    }).filter((x) => x.l > 0.16 && x.l < 0.9 && x.c > 0.03);
    scored.sort((a, b) => b.score - a.score);
    const picked = [];
    for (const item of scored) {
      if (picked.some((p) => Math.abs(p.h - item.h) < 26 && Math.abs(p.l - item.l) < 0.2)) continue;
      picked.push({ hex: oklch(clamp(item.l, 0.36, 0.64), clamp(item.c, 0.05, 0.17), item.h), h: item.h, l: item.l });
      if (picked.length >= max) break;
    }
    return picked.map((p) => p.hex);
  }

  root.ZwTheme = {
    ENGINE: 6, DEFAULT_SEED, DEFAULT_PREFS, PAPERS, VARIANTS, MODES, CONTRASTS, PAPER,
    build, sample, fromImage, normalize, contrastRatio, hexToOklch, oklch
  };
})(typeof window !== 'undefined' ? window : globalThis);
