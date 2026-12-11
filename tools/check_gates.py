#!/usr/bin/env python3
"""DSD Umbra static gates (G0). Pure standard library; exit 1 on any violation.

HR-11  No emoji or pictographs in any tracked text file (docs, code, configs).
HR-09  Every TODO/FIXME must carry a task id, e.g. `TODO(M4-07): ...`.
HR-09  `docs/STATUS.md` must exist and list every `Status::Unsupported` source file.
HR-03  No `todo!()`, `unimplemented!()` or `dbg!()` in Rust sources (also enforced by clippy).
VG-STU-001  Every task id (`M4-07`) cited in `docs/**/*.md`, `AGENTS.md` or `README.md` exists in `TASKS.md`.
"""
from __future__ import annotations

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TEXT_EXT = {".rs", ".toml", ".md", ".wgsl", ".hpp", ".cpp", ".cc", ".h", ".txt", ".json",
            ".yml", ".yaml", ".ps1", ".py", ".cmake", ".html", ".svg", ".css"}
SKIP_DIRS = {
    "target",
    "build",
    "dist",
    "vcpkg_installed",
    ".git",
    "_external",
    "_upstream",
    "node_modules",
    "__pycache__",
}

# Emoji / pictograph ranges (Unicode 15): symbols & pictographs, transport, supplemental,
# dingbats, misc symbols, regional indicators, variation selector 16, ZWJ sequences.
EMOJI = re.compile(
    "[\U0001F000-\U0001FAFF\U00002600-\U000027BF\U0001F1E6-\U0001F1FF\U00002B00-\U00002BFF\uFE0F\u200D]"
)
TODO = re.compile(r"\b(TODO|FIXME|XXX)\b(?!\([A-Z0-9]+-[A-Z0-9-]+\))")
RUST_BANNED = re.compile(r"\b(todo|unimplemented|dbg)!\s*\(")
TASK_ID = re.compile(r"\bM\d{1,2}-\d{2}\b")
HEX_COLOR_LITERAL = re.compile(r'"#[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?"')
FORBIDDEN_BRAND_TERMS = (
    "DaVinci",
    "Resolve FX",
    "Fairlight",
    "Blackmagic",
    "Magic Mask",
    "Super Scale",
    "Speed Warp",
)
ALLOWED_BRAND_EXCEPTIONS = (
    '"DaVinci Resolve"',
    '"davinci"',
)
STRING_LITERAL = re.compile(r'"([^"\\]*(?:\\.[^"\\]*)*)"')


def files():
    for p in ROOT.rglob("*"):
        if p.is_file() and p.suffix.lower() in TEXT_EXT and not (set(p.relative_to(ROOT).parts) & SKIP_DIRS):
            yield p


def main() -> int:
    errors: list[str] = []
    for p in files():
        rel = p.relative_to(ROOT).as_posix()
        try:
            text = p.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            errors.append(f"{rel}: not valid UTF-8")
            continue
        for n, line in enumerate(text.splitlines(), 1):
            if EMOJI.search(line):
                errors.append(f"{rel}:{n}: emoji/pictograph is forbidden (HR-11)")
            if rel != "tools/check_gates.py" and TODO.search(line):
                errors.append(f"{rel}:{n}: TODO/FIXME without task id, use TODO(M4-07) (HR-09)")
            if p.suffix == ".rs" and RUST_BANNED.search(line):
                errors.append(f"{rel}:{n}: todo!/unimplemented!/dbg! is forbidden (HR-03)")
    status = ROOT / "docs" / "STATUS.md"
    if not status.exists():
        errors.append("docs/STATUS.md missing (HR-09)")
    else:
        listed = status.read_text(encoding="utf-8")
        for p in list((ROOT / "cpp").rglob("*.cpp")) + list((ROOT / "crates").rglob("*.rs")):
            rel = p.relative_to(ROOT).as_posix()
            src = p.read_text(encoding="utf-8")
            if ("Status::Unsupported" in src or "EXIT_UNSUPPORTED" in src) and rel not in listed:
                errors.append(f"{rel}: returns Unsupported but is not listed in docs/STATUS.md (HR-09)")
    tasks_md = ROOT / "TASKS.md"
    defined = set(re.findall(r"\*\*(M\d{1,2}-\d{2})\b", tasks_md.read_text(encoding="utf-8"))) if tasks_md.exists() else set()
    cited_files = [p for p in (ROOT / "docs").rglob("*.md") if "_external" not in p.parts]
    cited_files += [ROOT / "AGENTS.md", ROOT / "README.md"]
    for p in cited_files:
        if not p.exists():
            continue
        rel = p.relative_to(ROOT).as_posix()
        for n, line in enumerate(p.read_text(encoding="utf-8").splitlines(), 1):
            for tid in TASK_ID.findall(line):
                if tid not in defined:
                    errors.append(f"{rel}:{n}: task id {tid} is not defined in TASKS.md (VG-STU-001)")
    panels_dir = ROOT / "crates" / "umbra-ui" / "src" / "panels"
    panel_files = list(panels_dir.rglob("*.rs")) if panels_dir.exists() else []
    panels_rs = ROOT / "crates" / "umbra-ui" / "src" / "panels.rs"
    if panels_rs.exists():
        panel_files.append(panels_rs)
    for pf in panel_files:
        rel = pf.relative_to(ROOT).as_posix()
        for n, line in enumerate(pf.read_text(encoding="utf-8").splitlines(), 1):
            if "#[cfg(test)]" in line:
                break
            stripped = line.lstrip()
            if not stripped.startswith("//") and HEX_COLOR_LITERAL.search(line):
                errors.append(f"{rel}:{n}: literal hex colour in panel code; use Theme tokens (HR-07)")
    i18n_dir = ROOT / "assets" / "i18n"
    ui_src_dir = ROOT / "crates" / "umbra-ui" / "src"
    brand_targets = []
    if i18n_dir.exists():
        brand_targets.extend(sorted(i18n_dir.rglob("*.toml")))
    if ui_src_dir.exists():
        brand_targets.extend(sorted(ui_src_dir.rglob("*.rs")))
    for bf in brand_targets:
        rel = bf.relative_to(ROOT).as_posix()
        is_rust = bf.suffix == ".rs"
        for n, line in enumerate(bf.read_text(encoding="utf-8").splitlines(), 1):
            if is_rust and "#[cfg(test)]" in line:
                break
            stripped = line.lstrip()
            if (is_rust and stripped.startswith("//")) or (not is_rust and stripped.startswith("#")):
                continue
            for m in STRING_LITERAL.finditer(line):
                lit = m.group(0)
                if lit in ALLOWED_BRAND_EXCEPTIONS:
                    continue
                for term in FORBIDDEN_BRAND_TERMS:
                    if term.lower() in lit.lower():
                        errors.append(
                            f"{rel}:{n}: forbidden Resolve brand string {term!r} in UI string (UI_TOKENS 8.3)"
                        )
    for e in errors:
        print(e)
    print(f"check_gates: {len(errors)} violation(s)")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
