#!/usr/bin/env python3
"""Makes the samples `private.*` again: python3 private.py

Needs LibreOffice, Pillow and openpyxl. Nobody in them is real."""
import pathlib, shutil, subprocess, tempfile
import openpyxl
from openpyxl.comments import Comment
from PIL import Image, ImageDraw

HERE = pathlib.Path(__file__).parent
HTML = """<html><head><meta name="author" content="Ana Pérez"><title>Secreto</title></head><body><h1>Kiwi report</h1>
<p>Write to <b>ana.p</b>@example.com or call 612 34 56 78.</p><p>IBAN ES91 2100 0418 4502 0005 1332 &amp; card 4111 1111 1111 1111</p>
<p><a href="mailto:ana.p@example.com">mail</a></p><p style="page-break-before:always">The second page, by Ana Pérez, is green.</p></body></html>"""

with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    (tmp / "private.html").write_text(HTML)
    for source, kind in (("html", "odt:writer8"), ("odt", "docx:MS Word 2007 XML"), ("odt", "pdf:writer_pdf_Export")):
        subprocess.run(["soffice", f"-env:UserInstallation=file://{tmp}/profile", "--headless", "--convert-to", kind,
                        "--outdir", tmp, tmp / f"private.{source}"], check=True)
        ext = kind.split(":")[0]
        shutil.copy(tmp / f"private.{ext}", HERE)

book = openpyxl.Workbook()
book.properties.creator = "Ana Pérez"
sheet = book.active
sheet.append(["name", "phone", "mail", "index"])
sheet.append(["kiwi", 612345678, "ana.p@example.com", 3])
sheet["A2"].comment = Comment("see ana.p@example.com", "Ana Pérez")
book.save(HERE / "private.xlsx")

picture = Image.new("RGB", (320, 200), "#f4efe4")
ImageDraw.Draw(picture).ellipse((40, 30, 180, 170), fill="#5c8a2c")
exif = Image.Exif()
exif.update({0x010F: "KiwiCam", 0x0110: "K-1", 0x0112: 6, 0x013B: "Ana Perez", 0x0132: "2026:12:28 10:00:00"})
exif.get_ifd(0x8825).update({1: "N", 2: (40.0, 25.0, 1.0), 3: "W", 4: (3.0, 42.0, 1.0)})
for ext in ("jpg", "png", "webp"):
    picture.save(HERE / f"private.{ext}", exif=exif)
