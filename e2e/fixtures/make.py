#!/usr/bin/env python3
"""Makes the samples of this folder again: python3 make.py

They are kept in the repository so that the machines that test need none of these
programs: LibreOffice Writer, FFmpeg, Pillow, odfpy, openpyxl, rpmbuild and dpkg-deb.

Not made here: `sample.xls`, `.ppt` and `.pptx` come from Apache POI (Apache-2.0),
`sample.heif` and `.avif` from c2pa-rs (MIT or Apache-2.0), and `sample.dwg` is
`sample.dxf` saved with CADCraft.
"""
import base64, gzip, io, json, math, os, pathlib, shutil, sqlite3, struct, subprocess, tempfile, zipfile, zlib
from PIL import Image, ImageDraw

HERE = pathlib.Path(__file__).parent
CRATES = HERE / "../../crates"
STAMP = (2026, 1, 1, 0, 0, 0)

def put(name, data):
    (HERE / name).write_bytes(data.encode() if isinstance(data, str) else data)

def package(name, files):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for path, body in files.items():
            z.writestr(zipfile.ZipInfo(path, STAMP), body, zipfile.ZIP_DEFLATED)
    put(name, out.getvalue())

def run(*args, **kw):
    subprocess.run([str(a) for a in args], check=True, stdout=subprocess.DEVNULL, **kw)

def picture(fmt, **kw):
    img = Image.new("RGB", (320, 200), "#f4efe4")
    draw = ImageDraw.Draw(img)
    draw.ellipse((40, 30, 180, 170), fill="#5c8a2c")
    draw.rectangle((200, 60, 290, 150), fill="#b5432e")
    out = io.BytesIO()
    img.save(out, fmt, **kw)
    return out.getvalue()

png, jpg = picture("PNG"), picture("JPEG", quality=85)

# Documents ------------------------------------------------------------------
page = "<html><body><h1>Kiwi report</h1><p>The kiwi is green.</p>" \
    "<p style='page-break-before: always'>The second page.</p></body></html>"
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    home = f"-env:UserInstallation=file://{tmp}/profile"
    def office(source, *formats):
        for f in formats:
            run("soffice", home, "--headless", "--convert-to", f, "--outdir", tmp / "out", source, cwd=tmp)
            ext = f.split(":")[0]
            shutil.copy(tmp / "out" / f"{pathlib.Path(source).stem}.{ext}", HERE / f"sample.{ext}")
    (tmp / "a.html").write_text(page)
    run("soffice", home, "--headless", "--convert-to", "odt:writer8", "--outdir", tmp, tmp / "a.html", cwd=tmp)
    office(tmp / "a.odt", "docx:MS Word 2007 XML", "doc:MS Word 97", "rtf:Rich Text Format", "fodt:OpenDocument Text Flat XML", "odt:writer8")
    office(tmp / "a.odt", "pdf:writer_pdf_Export")
    slides = """<?xml version="1.0"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" office:version="1.3"
 office:mimetype="application/vnd.oasis.opendocument.presentation"><office:body><office:presentation>%s
 </office:presentation></office:body></office:document>""" % "".join(
        f'<draw:page draw:name="p{i}"><draw:frame svg:x="2cm" svg:y="2cm" svg:width="20cm" svg:height="4cm">'
        f"<draw:text-box><text:p>{t}</text:p></draw:text-box></draw:frame></draw:page>"
        for i, t in enumerate(["Kiwi slides", "The second one"]))
    slides = slides.replace("office:document ", "office:document-content ").replace("</office:document>", "</office:document-content>")
    package("sample.odp", {"mimetype": "application/vnd.oasis.opendocument.presentation", "content.xml": slides,
        "META-INF/manifest.xml": '<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.presentation"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>'})

    # Sheets -----------------------------------------------------------------
    from odf.opendocument import OpenDocumentSpreadsheet
    from odf.table import Table, TableCell, TableRow
    from odf.text import P
    import openpyxl
    rows = [("fruit", "price"), ("kiwi", 3.5), ("apple", 2)]
    book, sheet = OpenDocumentSpreadsheet(), Table(name="Fruit")
    other = openpyxl.Workbook(); other.active.title = "Fruit"
    for values in rows:
        other.active.append(values)
        row = TableRow()
        for v in values:
            number = {} if isinstance(v, str) else {"value": v}
            cell = TableCell(valuetype="float" if number else "string", **number)
            cell.addElement(P(text=str(v))); row.addElement(cell)
        sheet.addElement(row)
    book.spreadsheet.addElement(sheet); book.save(HERE / "sample.ods"); other.save(HERE / "sample.xlsx")
    shutil.copy(HERE / "sample.xlsx", HERE / "sample.xlsm")

    # Packages ---------------------------------------------------------------
    deb = tmp / "deb"
    (deb / "DEBIAN").mkdir(parents=True)
    (deb / "usr/share/kiwi").mkdir(parents=True)
    (deb / "usr/share/kiwi/a.txt").write_text("kiwi\n")
    (deb / "DEBIAN/control").write_text("Package: kiwi\nVersion: 1.2\nArchitecture: all\nMaintainer: Nobody <n@example.com>\nDescription: A fruit\n")
    run("dpkg-deb", "--root-owner-group", "-b", deb, HERE / "sample.deb")
    (tmp / "kiwi.spec").write_text("Name: kiwi\nVersion: 1.2\nRelease: 1\nSummary: A fruit\nLicense: MIT\nBuildArch: noarch\n"
        "%description\nA fruit.\n%install\nmkdir -p %{buildroot}/usr/share/kiwi\necho kiwi > %{buildroot}/usr/share/kiwi/a.txt\n%files\n/usr/share/kiwi\n")
    run("rpmbuild", "-bb", "--define", f"_topdir {tmp}/rpm", tmp / "kiwi.spec", stderr=subprocess.DEVNULL)
    shutil.copy(next((tmp / "rpm/RPMS").rglob("*.rpm")), HERE / "sample.rpm")

    # Video and sound --------------------------------------------------------
    source = ["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25:duration=4",
        "-f", "lavfi", "-i", "sine=duration=4"]
    h264 = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "8", "-c:a", "aac", "-b:a", "96k"]
    small = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "34", "-c:a", "aac", "-b:a", "32k"]
    run(*source, *h264, HERE / "sample.mp4")
    run(*source, *small, HERE / "sample.mov")
    run(*source, *small, HERE / "sample.m4v")
    run(*source, "-c:v", "libvpx-vp9", "-crf", "45", "-b:v", "0", "-c:a", "libopus", "-b:a", "32k", HERE / "sample.webm")
    run(*source, *small, HERE / "sample.mkv")
    run(*source, "-c:v", "mpeg4", "-q:v", "20", "-c:a", "libmp3lame", "-b:a", "32k", HERE / "sample.avi")
    sound = ["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=4:sample_rate=16000"]
    for ext, codec in dict(mp3="libmp3lame", m4a="aac", wav="pcm_s16le", ogg="libvorbis", opus="libopus", flac="flac").items():
        rate = ["-ar", "16000"]
        run(*sound, "-c:a", codec, *([] if ext in ("wav", "flac") else ["-b:a", "32k"]), *rate, "-ac", "1", HERE / f"sample.{ext}")
    (tmp / "p.png").write_bytes(png)
    run("ffmpeg", "-v", "error", "-y", "-i", tmp / "p.png", "-c:v", "libjxl", HERE / "sample.jxl")

# An invoice inside a PDF ----------------------------------------------------
def pdf_with(attached, xml):
    objs = [b"<</Type/Catalog/Pages 2 0 R/Names<</EmbeddedFiles<</Names[(%b)5 0 R]>>>>/AF[5 0 R]>>" % attached.encode(),
        b"<</Type/Pages/Kids[3 0 R]/Count 1>>", b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R>>",
        b"<</Length 26>>stream\n0.2 0.5 0.1 rg 40 40 90 90 re f\nendstream".replace(b"26", b"31"),
        b"<</Type/Filespec/F(%b)/UF(%b)/AFRelationship/Data/EF<</F 6 0 R>>>>" % (attached.encode(), attached.encode()),
        b"<</Type/EmbeddedFile/Subtype/text#2Fxml/Length %d>>stream\n" % len(xml) + xml + b"\nendstream"]
    out, at = b"%PDF-1.7\n", []
    for i, o in enumerate(objs, 1):
        at.append(len(out)); out += b"%d 0 obj" % i + o + b"\nendobj\n"
    start = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1) + b"".join(b"%010d 00000 n \n" % a for a in at)
    return out + b"trailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, start)
put("invoice.pdf", pdf_with("factur-x.xml", (CRATES / "ferret-plugin-bills/tests/factur-x.xml").read_bytes()))

# Pictures -------------------------------------------------------------------
put("sample.png", png); put("sample.jpg", jpg); put("sample.jpeg", jpg)
for ext, fmt in dict(webp="WEBP", bmp="BMP", tif="TIFF", tiff="TIFF", gif="GIF").items():
    put(f"sample.{ext}", picture(fmt, **({"compression": "tiff_lzw"} if fmt == "TIFF" else {})))
svg = '<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><circle cx="40" cy="40" r="30" fill="#5c8a2c"/></svg>'
put("sample.svg", svg)
put("sample.svgz", gzip.compress(svg.encode(), mtime=0))
for ext in "cr2 cr3 nef arw dng orf rw2 raf".split():
    put(f"sample.{ext}", b"II*\0\x08\0\0\0\0\0\0\0\0\0" + jpg)
flat = Image.open(io.BytesIO(png)).convert("RGB").resize((64, 40))
planes = b"".join(bytes(flat.getchannel(c).tobytes()) for c in "RGB")
for ext, version, size in ("psd", 1, ">I"), ("psb", 2, ">Q"):
    put(f"sample.{ext}", b"8BPS" + struct.pack(">H6xHIIHH", version, 3, 40, 64, 8, 3) + bytes(8) + bytes(struct.calcsize(size)) + bytes(2) + planes)
package("sample.kra", {"mimetype": "application/x-krita", "mergedimage.png": png})
package("sample.ora", {"mimetype": "image/openraster", "mergedimage.png": png})
def xcf():
    rgba = flat.convert("RGBA").tobytes()
    s = lambda t: struct.pack(">I", len(t) + 1) + t + b"\0"
    end = struct.pack(">II", 0, 0)
    head = b"gimp xcf v003\0" + struct.pack(">III", 64, 40, 0) + struct.pack(">IIB", 17, 1, 0) + end
    layer_at = len(head) + 8 + 4
    layer = struct.pack(">III", 64, 40, 1) + s(b"kiwi") + struct.pack(">III", 6, 4, 255) + struct.pack(">III", 8, 4, 1) + end
    hier_at = layer_at + len(layer) + 8
    level_at = hier_at + 12 + 8
    tile_at = level_at + 8 + 8
    planar = b"".join(rgba[c::4] for c in range(4))
    return head + struct.pack(">III", layer_at, 0, 0) + layer + struct.pack(">II", hier_at, 0) \
        + struct.pack(">III", 64, 40, 4) + struct.pack(">II", level_at, 0) + struct.pack(">II", 64, 40) + struct.pack(">II", tile_at, 0) + planar
put("sample.xcf", xcf())

# Data, books and text -------------------------------------------------------
put("sample.csv", "fruit;price\nkiwi;3\napple;2\n"); put("sample.tsv", "fruit\tprice\nkiwi\t3\n")
put("sample.jsonl", '{"fruit":"kiwi","price":3}\n{"fruit":"apple","price":2}\n')
db = HERE / "sample.sqlite"; db.unlink(missing_ok=True)
con = sqlite3.connect(db); con.executescript("CREATE TABLE fruit(name TEXT, price REAL); INSERT INTO fruit VALUES ('kiwi', 3.5);"); con.close()
for ext in "sqlite3", "db": shutil.copy(db, HERE / f"sample.{ext}")
put("sample.ipynb", json.dumps({"nbformat": 4, "nbformat_minor": 5, "metadata": {}, "cells": [
    {"cell_type": "markdown", "metadata": {}, "source": ["# Kiwi"]},
    {"cell_type": "code", "metadata": {}, "source": ["print(1)"], "outputs": [], "execution_count": 1}]}))
for ext in "md", "markdown", "mdx": put(f"sample.{ext}", "# Kiwi\n\n- One\n  - Two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n")
for ext in "html", "htm", "xhtml": put(f"sample.{ext}", "<html><body><h1>Kiwi</h1><p>text</p></body></html>")
put("sample.torrent", "d8:announce20:http://example.com/a4:infod6:lengthi42e4:name8:kiwi.txt12:piece lengthi16384e6:pieces0:ee")
package("sample.epub", {"mimetype": "application/epub+zip",
    "META-INF/container.xml": '<container><rootfiles><rootfile full-path="b.opf"/></rootfiles></container>',
    "b.opf": '<package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Kiwi</dc:title><dc:creator>Ana</dc:creator></metadata></package>'})
package("sample.cbz", {"1.png": png, "2.png": png})
package("sample.jar", {"META-INF/MANIFEST.MF": "Manifest-Version: 1.0\r\nImplementation-Title: Kiwi\r\nImplementation-Version: 2\r\n"})
package("sample.whl", {"kiwi-1.dist-info/METADATA": "Name: kiwi\nVersion: 1\nSummary: A fruit\n"})
package("sample.vsix", {"extension/package.json": '{"name":"kiwi","displayName":"Kiwi","version":"3","publisher":"me"}'})
package("sample.apk", {"AndroidManifest.xml": b"\x03\0\x08\0", "classes.dex": "kiwi", "res/kiwi.txt": "kiwi"})
pem = (CRATES / "ferret-plugin-cert/tests/cert.pem").read_text()
der = base64.b64decode("".join(l for l in pem.split("-----BEGIN CERTIFICATE-----")[1].split("-----END")[0].split()))
for ext in "pem", "crt", "cer": put(f"sample.{ext}", pem)
put("sample.der", der)

# 3D: a cube, and a plan -----------------------------------------------------
corners = [(x, y, z) for x in (0, 9) for y in (0, 9) for z in (0, 9)]
faces = [(0, 1, 3), (0, 3, 2), (4, 6, 7), (4, 7, 5), (0, 4, 5), (0, 5, 1), (2, 3, 7), (2, 7, 6), (0, 2, 6), (0, 6, 4), (1, 5, 7), (1, 7, 3)]
put("sample.obj", "".join("v %d %d %d\n" % c for c in corners) + "".join("f %d %d %d\n" % tuple(i + 1 for i in f) for f in faces))
put("sample.ply", "ply\nformat ascii 1.0\nelement vertex 8\nproperty float x\nproperty float y\nproperty float z\nelement face 12\n"
    "property list uchar int vertex_indices\nend_header\n" + "".join("%d %d %d\n" % c for c in corners) + "".join("3 %d %d %d\n" % f for f in faces))
put("sample.stl", bytes(80) + struct.pack("<I", 12) + b"".join(
    struct.pack("<12fH", 0, 0, 0, *(float(v) for i in f for v in corners[i]), 0) for f in faces))
package("sample.3mf", {"[Content_Types].xml": "<Types/>",
    "_rels/.rels": '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="r" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>',
    "3D/3dmodel.model": '<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><object id="1" type="model"><mesh><vertices>'
    + "".join('<vertex x="%d" y="%d" z="%d"/>' % c for c in corners) + "</vertices><triangles>" + "".join('<triangle v1="%d" v2="%d" v3="%d"/>' % f for f in faces)
    + '</triangles></mesh></object></resources><build><item objectid="1"/></build></model>'})
points = b"".join(struct.pack("<3f", *c) for c in corners); index = b"".join(struct.pack("<3H", *f) for f in faces)
def gltf(uri):
    buf = {"byteLength": len(points + index), **uri}
    return json.dumps({"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}], "buffers": [buf],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
        "bufferViews": [{"buffer": 0, "byteLength": 96}, {"buffer": 0, "byteOffset": 96, "byteLength": 72}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3", "min": [0, 0, 0], "max": [9, 9, 9]},
            {"bufferView": 1, "componentType": 5123, "count": 36, "type": "SCALAR"}]})
put("sample.gltf", gltf({"uri": "data:application/octet-stream;base64," + base64.b64encode(points + index).decode()}))
text = gltf({}).encode(); text += b" " * (-len(text) % 4)
put("sample.glb", b"glTF" + struct.pack("<II", 2, 12 + 8 + len(text) + 8 + 168) + struct.pack("<I", len(text)) + b"JSON" + text + struct.pack("<I", 168) + b"BIN\0" + points + index)
put("sample.dxf", "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n200\n21\n90\n0\nCIRCLE\n8\n0\n10\n100\n20\n50\n40\n40\n0\nTEXT\n8\n0\n10\n10\n20\n80\n40\n8\n1\nKiwi\n0\nENDSEC\n0\nEOF\n")

# Those of the tests of each plugin ------------------------------------------
for name, source in {"sample.ttf": "font/tests/tiny.ttf", "sample.otf": "font/tests/tiny.ttf", "sample.woff": "font/tests/tiny.woff",
        "sample.woff2": "font/tests/tiny.woff2", "sample.parquet": "parquet/tests/alltypes_plain.snappy.parquet",
        "sample.cbr": "comic/tests/two-pages.cbr", "ticket.png": "ocr/tests/ticket.png", "signed.jpg": "origin/tests/signed.jpg",
        "invoice.xml": "bills/tests/facturae.xml", "signed.xsig": "bills/tests/signed-facturae.xsig"}.items():
    shutil.copy(CRATES / f"ferret-plugin-{source}", HERE / name)
