"""Render the UI overview pages of the pinned reference manuals to PNG.

The output goes to docs/reference/_external/ui/ (gitignored, copyrighted material for local study
only, see docs/REFERENCES.md section 2). Run tools/fetch_references.ps1 first so the PDFs exist and
their SHA-256 has been verified against docs/reference/MANIFEST.toml.

Usage:  python -I tools/render_reference_pages.py [--zoom 1.5]
Requires: pymupdf (pip install pymupdf).
"""

import argparse
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXT = ROOT / "docs" / "reference" / "_external"

# (manifest id, printed page number, output name). Page numbers equal PDF page indices (1-based).
PAGES = [
    ("RM18", 48, "rm18_p0048_interface_overview"),
    ("RM18", 49, "rm18_p0049_interface_panels"),
    ("RM18", 345, "rm18_p0345_media_page"),
    ("RM18", 346, "rm18_p0346_media_page_layout"),
    ("RM18", 599, "rm18_p0599_edit_page"),
    ("RM18", 600, "rm18_p0600_edit_page_layout"),
    ("RM18", 2828, "rm18_p2828_color_page"),
    ("RM18", 2829, "rm18_p2829_color_page_layout"),
    ("RM18", 3568, "rm18_p3568_fairlight_page"),
    ("RM18", 3569, "rm18_p3569_fairlight_page_layout"),
    ("RM18", 4023, "rm18_p4023_deliver_page"),
    ("RM18", 4024, "rm18_p4024_deliver_page_layout"),
    ("RM18", 3168, "rm18_p3168_image_processing_order"),
    ("RM18", 3169, "rm18_p3169_corrector_order"),
]

FILES = {"RM18": "DaVinci_Resolve_18_Reference_Manual.pdf"}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--zoom", type=float, default=1.5)
    args = ap.parse_args()
    try:
        import pymupdf  # noqa: PLC0415
    except ImportError:
        print("pymupdf is required: pip install pymupdf")
        return 2
    out = EXT / "ui"
    out.mkdir(parents=True, exist_ok=True)
    docs = {}
    for doc_id, page, name in PAGES:
        pdf = EXT / FILES[doc_id]
        if not pdf.exists():
            print(f"missing {pdf}; run tools/fetch_references.ps1 first")
            return 1
        doc = docs.setdefault(doc_id, pymupdf.open(pdf))
        pix = doc[page - 1].get_pixmap(matrix=pymupdf.Matrix(args.zoom, args.zoom))
        target = out / f"{name}.png"
        pix.save(target)
        print(f"{doc_id} p.{page} -> {target.relative_to(ROOT).as_posix()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
