"""Regression checks for the legacy Android WebView console path.

These checks are intentionally static.  The browser capability probe and the
fallback stylesheet run before the API is available, so a small source-level
contract catches accidental removal during a CSS or minifier refactor.
"""

from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "res" / "console-src"


def test_compatibility_layer_is_last_in_build():
    build = (ROOT / "scripts" / "build_console.mjs").read_text(encoding="utf-8")
    assert "'compatibility.css'" in build
    assert build.index("'compatibility.css'") > build.index("'brand.css'")


def test_boot_probe_marks_legacy_webview_before_css():
    index = (ROOT / "res" / "console" / "index.html").read_text(encoding="utf-8")
    assert "document.documentElement.dataset.cap" in index
    assert "color-mix(in srgb" in index
    assert "light-dark(#000, #fff)" in index
    assert index.index("dataset.cap") < index.index('rel="stylesheet"')


def test_legacy_sheet_has_opaque_surface_and_no_blur():
    css = (SRC / "compatibility.css").read_text(encoding="utf-8")
    assert 'html[data-cap~="legacy"] .sheet' in css
    assert "background: var(--popover) !important" in css
    assert "backdrop-filter: none !important" in css
    assert ".scrim:not(.show)" in css


def test_console_bundle_avoids_known_old_webview_apis():
    app = (SRC / "app.js").read_text(encoding="utf-8")
    assert ".replaceAll(" not in app
    assert "Object.hasOwn(" not in app
    assert ".at(-1)" not in app
    assert "addListener(syncSystemTheme)" in app


def test_build_targets_old_webview_baseline():
    build = (ROOT / "scripts" / "build_console.mjs").read_text(encoding="utf-8")
    assert "chrome88" in build and "es2017" in build
    assert build.index("'express.css'") < build.index("'compatibility.css'")


def test_inline_boot_scripts_avoid_modern_syntax():
    index = (ROOT / "res" / "console" / "index.html").read_text(encoding="utf-8")
    assert "raw?.prefs" not in index
    assert "raw?.engine" not in index
    assert "raw?.scale" not in index
    assert "raw?.surface" not in index
    assert "supports('selector(:is(a))')" in index


def test_legacy_has_fallbacks_use_mirrored_state():
    app = (SRC / "app.js").read_text(encoding="utf-8")
    assert "function syncChoiceMarks" in app
    assert "replaceChildren(" not in app
    assert "dataset.topBadge" in app
    assert "has-savebar" in app
    css = (SRC / "compatibility.css").read_text(encoding="utf-8")
    assert "@supports not (height: 100dvh)" in css
    assert '.segment[data-on]' in css
    assert "@supports not (color: light-dark(#000, #fff))" in css
    assert "--md-sys-elevation-level2:" in css
