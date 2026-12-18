#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Check, start and fill in translations in assets/locales/ (GitHub #12).

The text to translate is the English Kitab shows through `tr(...)`: literal
`tr("...")` calls in crates/kitab-ui, the menu bar's titles and rows, the
command palette's labels and groups, and Settings' sections and groups.

    python tools/check_i18n.py                    # how complete each language is
    python tools/check_i18n.py zh-CN              # every text zh-CN is missing
    python tools/check_i18n.py --fill zh-CN       # add the missing texts to zh-CN.json, blank
    python tools/check_i18n.py --new ja "日本語"   # start a language: every text, blank
    python tools/check_i18n.py --strict           # exit 1 on unused keys (CI)

A blank translation shows the English, so a language can be finished a few
texts at a time. Keys starting with "@" describe the file ("@language", the
language's name in itself; "@translators") and are never shown as text.

Keys a catalog has that Kitab no longer shows are listed as "unused": the
English changed, so the translation needs moving to the new text.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UI = ROOT / "crates" / "kitab-ui" / "src"
LOCALES = ROOT / "assets" / "locales"
# Languages written right to left: --new marks their file "@direction": "rtl".
RTL = {"ar", "ur", "fa", "he", "ps", "sd", "ug", "yi", "dv", "ckb"}


def unescape(s: str) -> str:
    """A Rust string literal's text (the escapes the UI code uses)."""
    return (
        s.replace('\\"', '"')
        .replace("\\n", "\n")
        .replace("\\u{201c}", "“")
        .replace("\\u{201d}", "”")
        .replace("\\u{2019}", "’")
        .replace("\\\\", "\\")
    )


def texts() -> list[str]:
    found: list[str] = []

    def add(t: str) -> None:
        t = unescape(t)
        if t not in found:
            found.append(t)

    lit = r'"((?:[^"\\]|\\.)*)"'
    for path in sorted(UI.rglob("*.rs")):
        src = path.read_text(encoding="utf-8")
        # Text only the tests use isn't shown.
        src = src.split("#[cfg(test)]\nmod tests")[0]
        for m in re.finditer(r"\btrf?\(\s*" + lit, src):
            add(m.group(1))
        for m in re.finditer(r"MenuItem::new\(\s*" + lit, src):
            if m.group(1):
                add(m.group(1))
        for m in re.finditer(r"MenuItem::Heading\(\s*" + lit + r"\.into\(\)\s*\)", src):
            if m.group(1):
                add(m.group(1))
        for m in re.finditer(
            r"\b(?:TextField::new|new_field)\([^;]{0,80}?,\s*(?:true|false|multiline)\s*,\s*"
            + lit,
            src,
        ):
            if re.search(r"[A-Za-z]{2,}", m.group(1)):
                add(m.group(1))
    side_search = (UI / "shell" / "side_search.rs").read_text(encoding="utf-8")
    for m in re.finditer(r"const PLACEHOLDER:\s*&str\s*=\s*" + lit, side_search):
        add(m.group(1))
    menu = (UI / "shell" / "menu_bar.rs").read_text(encoding="utf-8")
    menu = menu[menu.index("const MENUS") :]
    menu = menu[: menu.index("\n];")]
    for m in re.finditer(r"title: " + lit, menu):
        add(m.group(1))
    for m in re.finditer(r"row!\(\s*" + lit, menu):
        add(m.group(1))
    palette = (UI / "palette.rs").read_text(encoding="utf-8")
    for m in re.finditer(r"cmd!\(\s*" + lit + r",\s*" + lit, palette):
        add(m.group(1))
        add(m.group(2))
    settings = (UI / "settings_view.rs").read_text(encoding="utf-8")
    # Settings groups: their titles and notes are shown through tr_any.
    group = r"(?<!\.)\bgroup\(\s*" + lit + r"\s*,\s*(?:Some\(\s*" + lit + r"\s*,?\s*\))?"
    # Groups can live in settings_view.rs or any file in settings_view/.
    every = settings + "".join(
        p.read_text(encoding="utf-8") for p in sorted((UI / "settings_view").glob("*.rs"))
    )
    for m in re.finditer(group, every):
        add(m.group(1))
        if m.group(2) is not None:
            add(m.group(2))
    # Settings rows and buttons: their literal titles, bodies and labels are shown through tr_any.
    every_no_tests = settings.split("#[cfg(test)]\nmod tests")[0] + "".join(
        p.read_text(encoding="utf-8").split("#[cfg(test)]\nmod tests")[0]
        for p in sorted((UI / "settings_view").glob("*.rs"))
    )
    for m in re.finditer(r"\bwell_row\(\s*" + lit + r"\s*,\s*(?:" + lit + r")?", every_no_tests):
        if m.group(1):
            add(m.group(1))
        if m.group(2):
            add(m.group(2))
    for m in re.finditer(
        r"\bicon_row\(\s*(?:Some\(" + lit + r"\)|None)\s*,\s*" + lit + r"\s*,(?:\s*" + lit + r")?",
        every_no_tests,
    ):
        if m.group(2):
            add(m.group(2))
        if m.group(3):
            add(m.group(3))
    for m in re.finditer(
        r"\blink\(\s*" + lit + r"\s*,\s*" + lit + r"\s*,\s*" + lit + r"\s*,\s*" + lit,
        every_no_tests,
    ):
        if m.group(3):
            add(m.group(3))
        body = m.group(4)
        if body and (" " in body or "." not in body):
            add(body)
    for m in re.finditer(
        r"\bbutton\(\s*(?:" + lit + r"|[A-Za-z0-9_\[\]\.% ]+)\s*,\s*" + lit,
        every_no_tests,
    ):
        if m.group(2):
            add(m.group(2))
    for m in re.finditer(
        r"\bchoice_card\([^;]*?" + lit + r"\.into\(\)\s*,\s*(?:Some\(\s*" + lit + r"\s*\)|None)",
        every_no_tests,
    ):
        if m.group(1):
            add(m.group(1))
        if m.group(2):
            add(m.group(2))
    search_rs = (UI / "settings_view" / "search.rs").read_text(encoding="utf-8")
    search_items = search_rs[search_rs.index("const INDEX") :]
    search_items = search_items[: search_items.index("\n];")]
    for m in re.finditer(r"\(\s*Section::[A-Za-z]+\s*,\s*" + lit, search_items):
        add(m.group(1))
    english = settings[settings.index("fn english(self)") :]
    english = english[: english.index("\n    }")]
    for m in re.finditer(r"=> " + lit, english):
        add(m.group(1))
    # Tables and enums shown through tr_any across Settings, menus, toolbar and Document info.
    menu_prefs = (UI / "menu_prefs.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    kinds_sec = menu_prefs[menu_prefs.index("pub const KINDS") : menu_prefs.index("pub struct Entry")]
    for m in re.finditer(r"\(\s*" + lit + r"\s*,", kinds_sec):
        add(m.group(1))
    entries_start = menu_prefs.index("pub const ENTRIES")
    entries_sec = menu_prefs[entries_start : menu_prefs.index("\n];", entries_start)]
    for m in re.finditer(r"\be\(\s*" + lit + r"\s*,\s*" + lit + r"\s*,\s*" + lit, entries_sec):
        add(m.group(2))
        add(m.group(3))
    keys_edit = (UI / "keys_edit.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    ctx_start = keys_edit.index("pub fn context_name")
    ctx_sec = keys_edit[ctx_start : keys_edit.index("\n}", ctx_start)]
    for m in re.finditer(r"=>\s*" + lit, ctx_sec):
        if m.group(1):
            add(m.group(1))
    extra_start = keys_edit.index("const EXTRA")
    extra_sec = keys_edit[extra_start : keys_edit.index("\n];", extra_start)]
    for m in re.finditer(lit, extra_sec):
        add(m.group(1))
    settings_rs = (UI / "settings.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    for m in re.finditer(
        r"pub fn (?:label|hint)\(self\) -> &'static str \{([^}]+)\}", settings_rs
    ):
        for lm in re.finditer(r"=>\s*" + lit, m.group(1)):
            add(lm.group(1))
    tones_m = re.search(r"pub const TONES:[^=]+=\s*\[([^\]]+)\]", settings_rs)
    if tones_m:
        for lm in re.finditer(lit, tones_m.group(1)):
            add(lm.group(1))
    toolbar_rs = (UI / "toolbar.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    for m in re.finditer(r"pub fn label\(self\) -> &'static str \{([^}]+)\}", toolbar_rs):
        for lm in re.finditer(r"=>\s*" + lit, m.group(1)):
            add(lm.group(1))
    only_start = toolbar_rs.index("pub fn only_in")
    only_sec = toolbar_rs[only_start : toolbar_rs.index("\n    }", only_start)]
    for m in re.finditer(r"Some\(\s*" + lit + r"\s*\)", only_sec):
        add(m.group(1))
    kinds_rs = (UI / "reader" / "kinds.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    for m in re.finditer(r"\bkind\(\s*" + lit, kinds_rs):
        add(m.group(1))
    info_rs = (UI / "reader" / "info.rs").read_text(encoding="utf-8").split("#[cfg(test)]")[0]
    for m in re.finditer(r"\brow\(\s*" + lit, info_rs):
        add(m.group(1))
    if '"Saved on disk"' in info_rs:
        add("Saved on disk")
    mupdf_doc = (ROOT / "crates" / "kitab-mupdf" / "src" / "doc.rs").read_text(encoding="utf-8")
    det_start = mupdf_doc.index("pub(crate) fn details(")
    det_sec = mupdf_doc[det_start : mupdf_doc.index("\n}", det_start)]
    for m in re.finditer(r"\(\s*" + lit + r"\s*,\s*MetadataName::", det_sec):
        lbl = m.group(1)
        add("Version" if lbl == "Format" else lbl)
    assoc_rs = (ROOT / "crates" / "kitab-os" / "src" / "assoc.rs").read_text(encoding="utf-8")
    icon_start = assoc_rs.index("pub fn name(self)")
    icon_sec = assoc_rs[icon_start : assoc_rs.index("\n    }", icon_start)]
    for m in re.finditer(r"=>\s*" + lit, icon_sec):
        add(m.group(1))
    ft_start = assoc_rs.index("pub const FILE_TYPES")
    ft_sec = assoc_rs[ft_start : assoc_rs.index("\n];", ft_start)]
    for m in re.finditer(r"description:\s*" + lit, ft_sec):
        add(m.group(1))
    update_rs = (ROOT / "crates" / "kitab-os" / "src" / "update.rs").read_text(encoding="utf-8")
    mh_start = update_rs.index("pub fn managed_hint")
    mh_sec = update_rs[mh_start : update_rs.index("\n}", mh_start)]
    for m in re.finditer(lit, mh_sec):
        if m.group(1) != "Flatpak":
            add(m.group(1))
    fl_sec = update_rs[update_rs.index("pub fn parse_release") : update_rs.index("/// The newest answer")]
    for m in re.finditer(r"(?:Err\(|bad = \|\| |map_err\(\|_\| )\s*" + lit, fl_sec):
        if re.search(r"[A-Za-z]{2,}", m.group(1)):
            add(m.group(1))
    theme_src = ROOT / "crates" / "kitab-theme" / "src"
    accent_rs = (theme_src / "accent.rs").read_text(encoding="utf-8")
    an_start = accent_rs.index("pub fn name(self)")
    an_sec = accent_rs[an_start : accent_rs.index("\n    }", an_start)]
    for m in re.finditer(r"=>\s*" + lit, an_sec):
        add(m.group(1))
    code_rs = (theme_src / "code.rs").read_text(encoding="utf-8")
    ch_start = code_rs.index("pub fn hint(self)")
    ch_sec = code_rs[ch_start : code_rs.index("\n    }", ch_start)]
    for m in re.finditer(r"=>\s*" + lit, ch_sec):
        add(m.group(1))
    for fname in ("paper.rs", "markup.rs"):
        src_t = (theme_src / fname).read_text(encoding="utf-8").split("#[cfg(test)]")[0]
        for m in re.finditer(r"\(\s*" + lit + r"\s*,", src_t):
            if re.match(r"^[A-Z][a-z]+$", m.group(1)):
                add(m.group(1))
    for tf in sorted((ROOT / "assets" / "themes").glob("*.json")):
        name = json.loads(tf.read_text(encoding="utf-8")).get("name", "")
        if name:
            add(name)
    md_model = (ROOT / "crates" / "kitab-md" / "src" / "model.rs").read_text(encoding="utf-8")
    ct_start = md_model.index("pub fn callout_tone")
    ct_sec = md_model[ct_start : md_model.index("\n}", ct_start)]
    for m in re.finditer(lit, ct_sec):
        w = m.group(1)
        if w:
            add(w[0].upper() + w[1:])
    return found


def write(path: Path, catalog: dict) -> None:
    text = json.dumps(catalog, ensure_ascii=False, indent=2) + "\n"
    path.write_text(text, encoding="utf-8", newline="\n")


def ordered(have: dict, want: list[str]) -> dict:
    """The file's details first, then every text in the order Kitab has it
    (blank where untranslated), then translations no longer used."""
    out = {k: v for k, v in have.items() if k.startswith("@")}
    for t in want:
        out[t] = have.get(t, "")
    for k, v in have.items():
        if k not in out:
            out[k] = v
    return out


def main() -> int:
    # Language names and translations print on any console (Windows' is cp1252).
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    argv = sys.argv[1:]
    want = texts()
    if argv[:1] == ["--new"]:
        if len(argv) != 3:
            print('usage: check_i18n.py --new CODE "Name in the language"')
            return 2
        code, name = argv[1], argv[2]
        path = LOCALES / f"{code}.json"
        if path.exists():
            print(f"{path.name} already exists: use --fill {code}")
            return 1
        meta = {"@language": name, "@translators": ""}
        if code.split("-")[0].lower() in RTL:
            meta["@direction"] = "rtl"
        write(path, ordered(meta, want))
        print(f"wrote {path.relative_to(ROOT)}: {len(want)} texts to translate")
        return 0
    if argv[:1] == ["--fill"]:
        for code in argv[1:]:
            path = LOCALES / f"{code}.json"
            have = json.loads(path.read_text(encoding="utf-8"))
            added = [t for t in want if t not in have]
            write(path, ordered(have, want))
            print(f"{path.name}: added {len(added)} blank texts")
        return 0
    args = [a for a in argv if not a.startswith("--")]
    strict = "--strict" in argv
    bad = False
    for cat in sorted(LOCALES.glob("*.json")):
        code = cat.stem
        if args and code not in args:
            continue
        have = json.loads(cat.read_text(encoding="utf-8"))
        have = {k: v for k, v in have.items() if not k.startswith("@")}
        done = [t for t in want if have.get(t, "").strip()]
        missing = [t for t in want if t not in done]
        unused = [k for k in have if k not in want]
        pct = 100 * len(done) // max(len(want), 1)
        name = json.loads(cat.read_text(encoding="utf-8")).get("@language", "?")
        print(f"{code} ({name}): {len(done)}/{len(want)} ({pct} %), {len(missing)} missing, {len(unused)} unused")
        if args:
            for t in missing:
                print(f"  missing: {t!r}")
        for t in unused:
            print(f"  unused:  {t!r}")
        bad |= strict and bool(unused)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
