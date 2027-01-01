#!/usr/bin/env python3
"""Makes the samples of this folder again: python3 make.py

They are kept in the repository so that the machines that test need none of these
programs: LibreOffice Writer, OpenSSL, FFmpeg, Pillow, odfpy, openpyxl, rpmbuild, dpkg-deb,
GCC, wat2wasm, and Rust with the target x86_64-pc-windows-msvc.

`sample.arrow`, `.feather` and `.avro` are made by
`cargo test -p ferret-plugin-parquet samples -- --ignored`.

The images of disks are made by `disks.sh`, `private.*` by `private.py`,
the keys and requests of certificates by `keys.sh`, and the installers by `packages.sh`.

Not made here: `sample.xls`, `.ppt` and `.pptx` come from Apache POI (Apache-2.0),
`sample.heif` and `.avif` from c2pa-rs (MIT or Apache-2.0), and `sample.dwg` is
`sample.dxf` saved with CADCraft.
"""
import base64, gzip, hashlib, io, json, math, os, pathlib, shutil, sqlite3, struct, subprocess, tempfile, zipfile, zlib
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
package("sample.ora", {"mimetype": "image/openraster", "mergedimage.png": png, "data/0.png": png,
    "stack.xml": '<image w="64" h="40"><stack><layer name="kiwi" src="data/0.png" x="0" y="0"/></stack></image>'})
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
# A form of one field, and a document that is signed; the same one, changed after it.
def pdf(objects):
    body, places = b"%PDF-1.7\n", []
    for i, o in enumerate(objects, 1):
        places.append(len(body)); body += b"%d 0 obj" % i + o.encode() + b"\nendobj\n"
    table = b"".join(b"%010d 00000 n \n" % p for p in places)
    return body + b"xref\n0 %d\n0000000000 65535 f \n" % (len(places) + 1) + table + \
        b"trailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (len(places) + 1, len(body))
FONT = "<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>"
put("form.pdf", pdf([
    f"<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R]/DA(/F 12 Tf 0 g)/DR{FONT}>>>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    f"<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Annots[5 0 R]/Contents 4 0 R/Resources{FONT}>>",
    "<</Length 38>>stream\nBT /F 14 Tf 20 150 Td (Your name) Tj ET\nendstream",
    "<</Type/Annot/Subtype/Widget/FT/Tx/T(name)/TU(Your name)/F 4/Rect[20 110 260 135]/P 3 0 R>>"]))
def signed():
    room, here = b"0" * 16000, pathlib.Path(tempfile.mkdtemp())
    def ssl(*args): run("openssl", *args, cwd=here, stderr=subprocess.DEVNULL)
    ssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem", "-days", "9000", "-subj", "/CN=Autoridad de Prueba/O=Kiwi CA")
    ssl("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "a.key", "-out", "a.csr", "-subj", "/CN=Ana Prueba/O=Kiwi SA")
    ssl("x509", "-req", "-in", "a.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-out", "a.pem", "-days", "8000")
    whole = pdf(["<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R]/SigFlags 3>>>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>",
        f"<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Annots[5 0 R]/Contents 4 0 R/Resources{FONT}>>",
        "<</Length 47>>stream\nBT /F 18 Tf 40 100 Td (Contrato firmado) Tj ET \nendstream",
        "<</Type/Annot/Subtype/Widget/FT/Sig/T(s1)/F 132/Rect[0 0 0 0]/P 3 0 R/V 6 0 R>>",
        "<</Type/Sig/Filter/Adobe.PPKLite/SubFilter/adbe.pkcs7.detached/M(D:20260101100000Z)/Reason(Acepto el contrato)"
        "/ByteRange[0 AAAAAAAAAA BBBBBBBBBB CCCCCCCCCC]/Contents<" + room.decode() + ">>>"])
    at = whole.index(room); start, end = at - 1, at + len(room) + 1
    for mark, value in ((b"A" * 10, start), (b"B" * 10, end), (b"C" * 10, len(whole) - end)):
        whole = whole.replace(mark, b"%010d" % value)
    (here / "part").write_bytes(whole[:start] + whole[end:])
    ssl("cms", "-sign", "-binary", "-in", "part", "-signer", "a.pem", "-inkey", "a.key", "-certfile", "ca.pem", "-outform", "DER", "-out", "p7", "-md", "sha256")
    made = (here / "p7").read_bytes().hex().encode()
    shutil.rmtree(here)
    whole = whole[:at] + made + whole[at + len(made):]
    put("signed.pdf", whole); put("changed.pdf", whole.replace(b"Contrato", b"contrato"))
signed()

# A walk, as each device and program writes it.
import math, struct
def walk():
    walked = [(-34.6 + 0.004 * math.sin(i / 8), -58.38 + i / 5000, 20 + 15 * math.sin(i / 10), i * 20) for i in range(60)]
    at = lambda s: f"2026-05-01T10:{s // 60:02}:{s % 60:02}Z"
    put("sample.gpx", '<?xml version="1.0"?><gpx version="1.1" creator="kiwi" xmlns="http://www.topografix.com/GPX/1/1"><metadata><name>kiwi</name></metadata>'
        '<wpt lat="-34.6" lon="-58.376"><name>kiwi stand</name></wpt><trk><name>kiwi walk</name><trkseg>' + "".join(
        f'<trkpt lat="{a:.6f}" lon="{o:.6f}"><ele>{h:.1f}</ele><time>{at(s)}</time></trkpt>' for a, o, h, s in walked) + "</trkseg></trk></gpx>")
    kml = '<?xml version="1.0"?><kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>kiwi</name><Placemark><name>kiwi walk</name><LineString><coordinates>' + \
        " ".join(f"{o:.6f},{a:.6f},{h:.1f}" for a, o, h, _ in walked) + "</coordinates></LineString></Placemark></Document></kml>"
    put("sample.kml", kml)
    with zipfile.ZipFile(HERE / "sample.kmz", "w", zipfile.ZIP_DEFLATED) as z: z.writestr("doc.kml", kml)
    put("sample.geojson", json.dumps({"type": "FeatureCollection", "name": "kiwi", "features": [{"type": "Feature", "properties": {"name": "kiwi walk"},
        "geometry": {"type": "LineString", "coordinates": [[round(o, 6), round(a, 6), round(h, 1)] for a, o, h, _ in walked]}}]}))
    put("sample.tcx", '<?xml version="1.0"?><TrainingCenterDatabase xmlns="http://www.garmin.com/xmlschemas/TrainingCenterDatabase/v2"><Courses><Course><Name>kiwi walk</Name><Track>' + "".join(
        f"<Trackpoint><Time>{at(s)}</Time><Position><LatitudeDegrees>{a:.6f}</LatitudeDegrees><LongitudeDegrees>{o:.6f}</LongitudeDegrees></Position>"
        f"<AltitudeMeters>{h:.1f}</AltitudeMeters></Trackpoint>" for a, o, h, s in walked) + "</Track></Course></Courses></TrainingCenterDatabase>")
    turn = lambda v: int(v / 180 * 2**31)
    data = bytes([0x40, 0, 0, 20, 0, 4, 253, 4, 134, 0, 4, 133, 1, 4, 133, 2, 2, 132])
    for a, o, h, s in walked: data += b"\0" + struct.pack("<IiiH", 1_146_564_000 + s, turn(a), turn(o), int((h + 500) * 5))
    put("sample.fit", bytes([14, 0x10, 0, 0]) + struct.pack("<I", len(data)) + b".FIT\0\0" + data + b"\0\0")
walk()

# A song with everything, as each program writes it, and one that FFmpeg takes its tags from.
def songs():
    with tempfile.TemporaryDirectory() as tmp:
        cover = pathlib.Path(tmp) / "cover.png"; cover.write_bytes(png)
        song = HERE / "song.mp3"
        run("ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "aevalsrc='0.6*sin(2*PI*(200+300*t)*t)':d=3:s=44100", "-i", cover, "-map", "0", "-map", "1",
            "-c:v", "copy", "-disposition:v", "attached_pic", "-id3v2_version", "3", "-fflags", "+bitexact", "-flags:a", "+bitexact",
            "-metadata", "title=kiwi song", "-metadata", "artist=Ana", "-metadata", "track=3", "-metadata", "date=2026", song)
        for ext, more in [("flac", []), ("ogg", []), ("opus", []), ("m4a", []), ("wav", []), ("aiff", ["-write_id3v2", "1"]), ("aac", [])]:
            run("ffmpeg", "-v", "error", "-y", "-i", song, *(["-c:v", "copy", "-disposition:v", "attached_pic"] if ext in ("flac", "m4a") else ["-vn"]), "-fflags", "+bitexact", "-flags:a", "+bitexact", *more, HERE / f"song.{ext}")
    put("song.lrc", "[ti:kiwi song]\n[00:00.50]Green\n[00:01.50]and round kiwi\n")
songs()

# Two boxes of 10 x 20 x 30 mm, a red one and the same one moved, as a CAD program gives them.
def step():
    lines = []
    def add(text): lines.append(f"#{len(lines) + 1}={text};"); return f"#{len(lines)}"
    where = add("APPLICATION_CONTEXT('automotive design')")
    context = add(f"PRODUCT_CONTEXT('',{where},'mechanical')")
    stage = add(f"PRODUCT_DEFINITION_CONTEXT('part definition',{where},'design')")
    mm = add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))")
    rad = add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))")
    sr = add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())")
    near = add(f"UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),{mm},'distance_accuracy_value','')")
    space = add(f"(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT(({near}))GLOBAL_UNIT_ASSIGNED_CONTEXT(({mm},{rad},{sr}))REPRESENTATION_CONTEXT('','3D'))")
    def axis(x):
        at = add(f"CARTESIAN_POINT('',({x}.,0.,0.))"); up = add("DIRECTION('',(0.,0.,1.))"); side = add("DIRECTION('',(1.,0.,0.))")
        return add(f"AXIS2_PLACEMENT_3D('',{at},{up},{side})")
    def product(name, items):
        one = add(f"PRODUCT('{name}','{name}','',({context}))")
        form = add(f"PRODUCT_DEFINITION_FORMATION('','',{one})")
        what = add(f"PRODUCT_DEFINITION('design','',{form},{stage})")
        shape = add(f"PRODUCT_DEFINITION_SHAPE('','',{what})")
        rep = add(f"SHAPE_REPRESENTATION('{name}',({','.join(items)}),{space})")
        add(f"SHAPE_DEFINITION_REPRESENTATION({shape},{rep})")
        return what, rep
    corners = [add(f"CARTESIAN_POINT('',({i & 1}0.,{(i >> 1 & 1) * 20}.,{(i >> 2) * 30}.))") for i in range(8)]
    faces = []
    for side in [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4), (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)]:
        loop = add(f"POLY_LOOP('',({','.join(corners[i] for i in side)}))")
        bound = add(f"FACE_OUTER_BOUND('',{loop},.T.)")
        faces.append(add(f"FACE('',({bound}))"))
    solid = add(f"FACETED_BREP('kiwi box',{add('CLOSED_SHELL(' + chr(39) * 2 + ',(' + ','.join(faces) + '))')})")
    red = add("COLOUR_RGB('',0.8,0.1,0.1)")
    fill = add(f"FILL_AREA_STYLE('',({add(f'FILL_AREA_STYLE_COLOUR({chr(39) * 2},{red})')}))")
    look = add(f"SURFACE_SIDE_STYLE('',({add(f'SURFACE_STYLE_FILL_AREA({fill})')}))")
    style = add(f"PRESENTATION_STYLE_ASSIGNMENT(({add(f'SURFACE_STYLE_USAGE(.BOTH.,{look})')}))")
    styled = add(f"STYLED_ITEM('',({style}),{solid})")
    add(f"MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({styled}),{space})")
    origin = axis(0); places = [axis(0), axis(40)]
    box, box_rep = product("kiwi box", [origin, solid])
    both, both_rep = product("kiwi boxes", places)
    for i, place in enumerate(places):
        use = add(f"NEXT_ASSEMBLY_USAGE_OCCURRENCE('{i}','box {i}','',{both},{box},$)")
        shape = add(f"PRODUCT_DEFINITION_SHAPE('','',{use})")
        move = add(f"ITEM_DEFINED_TRANSFORMATION('','',{origin},{place})")
        way = add(f"(REPRESENTATION_RELATIONSHIP('','',{box_rep},{both_rep})REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION({move})SHAPE_REPRESENTATION_RELATIONSHIP())")
        add(f"CONTEXT_DEPENDENT_SHAPE_REPRESENTATION({way},{shape})")
    text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('kiwi','2026-01-01T00:00:00',(''),(''),'','','');\n" \
        "FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n" + "\n".join(lines) + "\nENDSEC;\nEND-ISO-10303-21;\n"
    put("sample.step", text); put("sample.stp", text)
step()

# Diagrams. The second sheet of the one of draw.io is compressed, as it saves them.
sheet = """<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>
<mxCell id="a" value="kiwi" style="rounded=1;fillColor=#d5e8d4;html=1;" vertex="1" parent="1"><mxGeometry x="10" y="10" width="120" height="60" as="geometry"/></mxCell>
<mxCell id="b" value="fruit?" style="rhombus;fillColor=#fff2cc;html=1;" vertex="1" parent="1"><mxGeometry x="230" y="100" width="120" height="80" as="geometry"/></mxCell>
<mxCell id="c" value="yes" style="edgeStyle=orthogonalEdgeStyle;" edge="1" source="a" target="b" parent="1"><mxGeometry relative="1" as="geometry"/></mxCell>
</root></mxGraphModel>"""
squeeze = zlib.compressobj(9, zlib.DEFLATED, -15)
packed = base64.b64encode(squeeze.compress("".join(f"%{b:02X}" for b in sheet.encode()).encode()) + squeeze.flush()).decode()
for ext in ("drawio", "dio"):
    put(f"sample.{ext}", f'<mxfile><diagram name="One">{sheet}</diagram><diagram name="Two">{packed}</diagram></mxfile>\n')
shape = {"x": 0, "y": 0, "width": 200, "height": 90, "strokeColor": "#1e1e1e", "strokeWidth": 2, "roughness": 1, "seed": 3}
ideas = [{"title": name, "rootTopic": {"title": "fruit", "children": {"attached": [{"title": "kiwi"}]}}} for name in ("One", "Two")]
with zipfile.ZipFile(HERE / "sample.xmind", "w", zipfile.ZIP_DEFLATED) as z:
    z.writestr(zipfile.ZipInfo("content.json", STAMP), json.dumps(ideas), zipfile.ZIP_DEFLATED)
put("sample.mm", '<map version="1.0.1"><node TEXT="fruit"><node TEXT="kiwi"/></node></map>\n')
put("sample.opml", '<opml version="2.0"><head><title>fruit</title></head><body><outline text="kiwi"/><outline text="pear"/></body></opml>\n')
put("sample.excalidraw", json.dumps({"type": "excalidraw", "version": 2, "elements": [
    {**shape, "id": "a", "type": "rectangle", "backgroundColor": "#b2f2bb", "fillStyle": "hachure", "roundness": {"type": 3}},
    {**shape, "id": "b", "type": "text", "x": 70, "y": 32, "width": 60, "height": 25, "text": "kiwi", "fontSize": 20, "fontFamily": 5, "textAlign": "center"},
    {**shape, "id": "c", "type": "arrow", "x": 210, "y": 45, "width": 120, "height": 40, "points": [[0, 0], [120, 40]], "endArrowhead": "arrow"},
], "appState": {"viewBackgroundColor": "#ffffff"}, "files": {}}, indent=1) + "\n")
for ext in ("mmd", "mermaid"):
    put(f"sample.{ext}", "flowchart TD\n  A[kiwi] -->|yes| B{fruit?}\n  B --> C[(shop)]\n")
for ext in ("dot", "gv"):
    put(f"sample.{ext}", 'digraph fruit {\n  kiwi [shape=box];\n  kiwi -> shop [label="yes"];\n}\n')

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
GREEN = b"The kiwi is green, and the lime is as well"
put("sample.torrent", b"d8:announce20:http://example.com/a4:infod6:lengthi42e4:name8:kiwi.txt12:piece lengthi16384e6:pieces20:"
    + hashlib.sha1(GREEN).digest() + b"ee")
package("sample.epub", {"mimetype": "application/epub+zip",
    "META-INF/container.xml": '<container><rootfiles><rootfile full-path="b.opf"/></rootfiles></container>',
    "b.opf": '<package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Kiwi</dc:title><dc:creator>Ana</dc:creator></metadata><manifest><item id="t" href="t.xhtml"/><item id="n" href="n.xhtml" properties="nav"/></manifest><spine><itemref idref="t"/></spine></package>',
    "n.xhtml": '<html xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="t.xhtml#a">Plums</a></li><li><a href="t.xhtml#b">Pears</a></li></ol></nav></body></html>',
    "t.xhtml": '<html><body><h1 id="a">Plums</h1><p>The plum is purple.</p><h1 id="b">Pears</h1><p>The pear is green.</p></body></html>'})
put("sample.fb2", '<?xml version="1.0" encoding="utf-8"?><FictionBook><description><title-info><author><first-name>Ana</first-name></author><book-title>Kiwi</book-title></title-info></description>'
    '<body><section><title><p>Plums</p></title><p>The plum is purple.</p></section><section><title><p>Pears</p></title><p>The pear is green.</p></section></body></FictionBook>')
package("sample.cbz", {"1.png": png, "2.png": png})
package("sample.jar", {"META-INF/MANIFEST.MF": "Manifest-Version: 1.0\r\nImplementation-Title: Kiwi\r\nImplementation-Version: 2\r\n"})
package("sample.whl", {"kiwi-1.dist-info/METADATA": "Name: kiwi\nVersion: 1\nSummary: A fruit\n"})
package("sample.nupkg", {"Kiwi.nuspec": '<?xml version="1.0"?><package xmlns="http://schemas.microsoft.com/packaging/2013/05/nuspec.xsd"><metadata><id>Kiwi</id><version>2.0.1</version><authors>Ana</authors><description>A green fruit</description></metadata></package>', "lib/net8.0/Kiwi.dll": "kiwi"})
package("sample.vsix", {"extension/package.json": '{"name":"kiwi","displayName":"Kiwi","version":"3","publisher":"me"}'})
package("sample.apk", {"AndroidManifest.xml": b"\x03\0\x08\0", "classes.dex": "kiwi", "res/kiwi.txt": "kiwi"})
pem = (CRATES / "ferret-plugin-cert/tests/cert.pem").read_text()
der = base64.b64decode("".join(l for l in pem.split("-----BEGIN CERTIFICATE-----")[1].split("-----END")[0].split()))
for ext in "pem", "crt", "cer": put(f"sample.{ext}", pem)
put("sample.der", der)

# 3D: a cube, and a plan -----------------------------------------------------
corners = [(x, y, z) for x in (0, 9) for y in (0, 9) for z in (0, 9)]
faces = [(0, 1, 3), (0, 3, 2), (4, 6, 7), (4, 7, 5), (0, 4, 5), (0, 5, 1), (2, 3, 7), (2, 7, 6), (0, 2, 6), (0, 6, 4), (1, 5, 7), (1, 7, 3)]
put("sample.obj", "".join("v %d %d %d\n" % c for c in corners) + "".join(("o Left\n" if n == 0 else "o Right\n" if n == 6 else "") + "f %d %d %d\n" % tuple(i + 1 for i in f) for n, f in enumerate(faces)))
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
        "sample.cbr": "comic/tests/two-pages.cbr", "sample.cb7": "comic/tests/two-pages.cb7", "ticket.png": "ocr/tests/ticket.png", "signed.jpg": "origin/tests/signed.jpg",
        "invoice.xml": "bills/tests/facturae.xml", "signed.xsig": "bills/tests/signed-facturae.xsig"}.items():
    shutil.copy(CRATES / f"ferret-plugin-{source}", HERE / name)

# Microscopes ----------------------------------------------------------------
def scan(version="0x05120000", stopped=False):
    """A scan of an atomic force microscope: a tilted surface with a step of 10 nm."""
    side = 64
    height, phase = [], []
    for y in range(side):
        for x in range(side):
            missing = stopped and y >= 48
            # 20 V are the whole range; 10 nm of height are 1 V.
            volts = 0 if missing else x * 0.05 + y * 0.02 + (x >= 32)
            height.append(round(volts / 20 * 65536) - 8000)
            phase.append(0 if missing else x * (y + 1) % 900)
    head = [r"\*File list", rf"\Version: {version}", r"\Date: 10:00:00 AM Thu Jan 01 2026",
        r"\*Equipment list", r"\Microscope: kiwi", r"\*Scanner list", r"\@Sens. Zsens: V 10.00000 nm/V",
        r"\*Ciao scan list", r"\Lines: 64", r'\@MicroscopeList: S [TMMode] "Tapping"']
    size = len(height) * 2
    for i, (name, soft, value) in enumerate([("Height", "Sens. Zsens", "20.00000 V"), ("Phase", "Sens. Phase", "360.0000 \xba")]):
        head += [r"\*Ciao image list", rf"\Data offset: {4096 + i * size}", rf"\Data length: {size}",
            r"\Bytes/pixel: 2", rf"\Samps/line: {side}", rf"\Number of lines: {side}", r"\Aspect Ratio: 1:1",
            r"\Scan Size: 2 2 ~m", r"\Line Direction: Trace", rf'\@2:Image Data: S [{name}] "{name}"',
            r"\@Z magnify: C [2:Z scale] 0.1000000", rf"\@2:Z scale: V [{soft}] (0.0003 V/LSB) {value}"]
    head = "\r\n".join(head + [r"\*File list end", ""]).encode("latin-1") + b"\x1a"
    return head.ljust(4096, b"\0") + struct.pack(f"<{len(height) * 2}h", *height, *phase)

def tiff(images, last=b""):
    """A TIFF of 16 bits. Each image: width, height, its samples (one list each), more tags."""
    out = bytearray(b"II*\0\0\0\0\0")
    link = 4
    for width, height, samples, more in images:
        strips = []
        for s in samples:
            strips.append(len(out))
            out += struct.pack(f"<{len(s)}H", *s)
        size, n = width * height * 2, len(samples)
        tags = {256: (4, [width]), 257: (4, [height]), 258: (3, [16] * n), 259: (3, [1]), 262: (3, [1]),
            273: (4, strips), 277: (3, [n]), 278: (4, [height]), 279: (4, [size] * n), 284: (3, [2]), **more}
        entries = b""
        for tag, (kind, values) in sorted(tags.items()):
            data = bytes(values) if kind in (1, 2, 7) else struct.pack(f"<{len(values)}{'H' if kind == 3 else 'I'}", *values)
            if len(data) > 4:
                at, data = len(out), data + b"\0" * (len(data) % 2)
                out += data
                data = struct.pack("<I", at)
            entries += struct.pack("<HHI", tag, kind, len(values)) + data.ljust(4, b"\0")
        struct.pack_into("<I", out, link, len(out))
        out += struct.pack("<H", len(tags)) + entries + b"\0" * 4
        link = len(out) - 4
    return bytes(out)

def spot(cx, cy, side=64, light=900):
    return [100 + round(light * math.exp(-((x - cx) ** 2 + (y - cy) ** 2) / 100)) for y in range(side) for x in range(side)]

put("sample.003", scan())
put("sample.spm", scan(stopped=True))
put("stack.tif", tiff([(64, 64, [spot(20 + 8 * i, 30)], {270: (2, b"kiwi\0")}) for i in range(3)]))
# Zeiss: two channels, two heights, and a small copy after each image.
names = b"".join(struct.pack("<I", len(n)) + n for n in (b"Kiwi green\0", b"Kiwi red\0"))
colors = struct.pack("<10i", 48 + len(names), 2, 2, 40, 48, 0, 0, 0, 0, 0) + bytes([0, 255, 0, 0, 255, 0, 0, 0]) + names
def lsm(at):
    info = bytearray(struct.pack("<7I", 0x0400494C, 512, 64, 64, 2, 2, 1).ljust(512, b"\0"))
    struct.pack_into("<3d", info, 40, 2e-7, 2e-7, 1e-6)
    struct.pack_into("<I", info, 108, at)
    images = []
    for z in range(2):
        first = {34412: (1, info)} if z == 0 else {}
        images.append((64, 64, [spot(20, 20 + 20 * z), spot(44, 30)], first))
        images.append((4, 4, [[0] * 16, [0] * 16], {254: (4, [1])}))
    return tiff(images)
put("sample.lsm", lsm(len(lsm(0))) + colors)


# The second channel of the Zeiss file in JPEG XR without losses: spot(40, 30) of 16 bits.
JXR = base64.b64decode(
    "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"
)


def czi():
    """A Zeiss file of two scenes and two channels of 16 bits, each a spot, with its names and
    colors. The second channel is in JPEG XR."""
    def segment(name, body):
        body += bytes(-len(body) % 32)
        return name.ljust(16, b"\0") + struct.pack("<QQ", len(body), len(body)) + body
    out = segment(b"ZISRAWFILE", bytes(512))
    for scene, channel in ((0, 0), (0, 1), (1, 0), (1, 1)):
        squeezed = channel == 1
        data = JXR if squeezed else struct.pack("<4096H", *spot(20, 30))
        sizes = [(b"X", 100 * scene, 64), (b"Y", 0, 64), (b"C", channel, 1), (b"S", scene, 1)]
        entry = b"DV" + struct.pack("<iqiiB5xi", 1, 0, 0, 4 if squeezed else 0, 0, len(sizes))
        entry += b"".join(struct.pack("<4siifi", d, start, size, 0, size) for d, start, size in sizes)
        head = struct.pack("<iiq", 0, 0, len(data)) + entry
        out += segment(b"ZISRAWSUBBLOCK", head.ljust(256, b"\0") + data)
    names = [("Kiwi green", "#FF00FF00"), ("Kiwi red", "#FFFF0000")]
    channels = "".join(f'<Channel Name="{n}"><Color>{c}</Color></Channel>' for n, c in names)
    xml = ("<ImageDocument><Metadata><Information><Image><Dimensions><Channels>" + channels
           + "</Channels></Dimensions></Image></Information><Scaling><ObjectiveName>Kiwi 63x</ObjectiveName><Items>"
           + '<Distance Id="X"><Value>5E-07</Value></Distance><Distance Id="Y"><Value>5E-07</Value></Distance>'
           + "</Items></Scaling></Metadata></ImageDocument>").encode()
    return out + segment(b"ZISRAWMETADATA", struct.pack("<ii", len(xml), 0).ljust(256, b"\0") + xml)


put("sample.czi", czi())


def fits():
    def card(text):
        return text.ljust(80).encode()

    cards = [card("SIMPLE  =                    T"), card("BITPIX  =                   16"),
             card("NAXIS   =                    2"), card("NAXIS1  =                   64"),
             card("NAXIS2  =                   64"), card("OBJECT  = 'kiwi nebula'"),
             card("END")]
    head = b"".join(cards).ljust(2880, b" ")
    data = b"".join(struct.pack(">h", x * y % 4000) for y in range(64) for x in range(64))
    return head + data.ljust(2880 * 3, b"\0")


put("sample.fits", fits())
# The same with its short name.
put("sample.fts", fits())

# Games and 3D ----------------------------------------------------------------
def dds():
    """4 x 4 pixels, red above and blue below, in one DXT1 block."""
    head = [124, 0x1007, 4, 4] + [0] * 14 + [32, 4] + [0] * 11
    head[20] = struct.unpack("<I", b"DXT1")[0]
    head[26] = 0x1000
    return b"DDS " + struct.pack("<31I", *head) + bytes([0, 0xF8, 0x1F, 0, 0, 0, 0x55, 0x55])


def ktx2():
    """4 x 4 pixels of RGBA."""
    identifier = b"\xabKTX 20\xbb\r\n\x1a\n"
    header = struct.pack("<9I", 37, 1, 4, 4, 0, 0, 1, 1, 0)
    # The description of the format: one basic block of four channels.
    samples = b"".join(struct.pack("<HBBIII", i * 8, 7, c, 0, 0, 255) for i, c in enumerate((0, 1, 2, 15)))
    block = struct.pack("<IHH4B4B8B", 0, 2, 24 + len(samples), 1, 1, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0) + samples
    dfd = struct.pack("<I", 4 + len(block)) + block
    start = 12 + 36 + 32 + 24
    index = struct.pack("<4I2Q", start, len(dfd), 0, 0, 0, 0)
    pixels = bytes([0, 200, 0, 255]) * 8 + bytes([200, 0, 0, 255]) * 8
    level = struct.pack("<3Q", start + len(dfd), len(pixels), len(pixels))
    return identifier + header + index + level + dfd + pixels


def hdr():
    return b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 4 +X 4\n" + bytes([128, 64, 32, 129]) * 8 + bytes([32, 64, 128, 129]) * 8


def exr():
    """4 x 4 pixels, without compression, as 32-bit real numbers."""
    def attribute(name, kind, value):
        return name + b"\0" + kind + b"\0" + struct.pack("<I", len(value)) + value

    channels = b"".join(c + b"\0" + struct.pack("<iB3xii", 2, 0, 1, 1) for c in (b"B", b"G", b"R")) + b"\0"
    window = struct.pack("<4i", 0, 0, 3, 3)
    head = (struct.pack("<II", 20000630, 2)
            + attribute(b"channels", b"chlist", channels)
            + attribute(b"compression", b"compression", b"\0")
            + attribute(b"dataWindow", b"box2i", window)
            + attribute(b"displayWindow", b"box2i", window)
            + attribute(b"lineOrder", b"lineOrder", b"\0")
            + attribute(b"pixelAspectRatio", b"float", struct.pack("<f", 1))
            + attribute(b"screenWindowCenter", b"v2f", struct.pack("<2f", 0, 0))
            + attribute(b"screenWindowWidth", b"float", struct.pack("<f", 1))
            + b"\0")
    rows = [b"".join(struct.pack("<4f", *[v * (y + 1)] * 4) for v in (0.05, 0.1, 0.4)) for y in range(4)]
    first = len(head) + 8 * 4
    offsets = b"".join(struct.pack("<Q", first + y * (8 + len(rows[0]))) for y in range(4))
    return head + offsets + b"".join(struct.pack("<iI", y, len(row)) + row for y, row in enumerate(rows))


def aseprite():
    """Two frames of 8 x 8, with one layer called kiwi."""
    def chunk(kind, body):
        return struct.pack("<IH", 6 + len(body), kind) + body

    layer = chunk(0x2004, struct.pack("<6HB3xH", 1, 0, 0, 0, 0, 0, 255, 4) + b"kiwi")
    def cel(color):
        return chunk(0x2005, struct.pack("<HhhBHh5xHH", 0, 0, 0, 255, 2, 0, 8, 8) + zlib.compress(bytes(color) * 32 + bytes((255, 255, 255, 255)) * 32))

    frames = b""
    for chunks in ([layer, cel((0, 160, 0, 255))], [cel((160, 0, 0, 255))]):
        body = b"".join(chunks)
        frames += struct.pack("<IHHH2xI", 16 + len(body), 0xF1FA, len(chunks), 100, 0) + body
    head = struct.pack("<IHHHHHI", 128 + len(frames), 0xA5E0, 2, 8, 8, 32, 1)
    return head.ljust(128, b"\0") + frames


put("sample.dds", dds())
put("sample.ktx2", ktx2())
put("sample.hdr", hdr())
put("sample.exr", exr())
put("sample.aseprite", aseprite())
tga = Image.new("RGB", (8, 8), (0, 160, 0))
tga.paste((0, 0, 160), (0, 0, 8, 4))
tga.save(HERE / "sample.tga")

# Design files and palettes ----------------------------------------------------
def pictured(kind, size=(64, 48)):
    picture = Image.new("RGB", size, (0, 160, 0))
    picture.paste((200, 0, 0), (0, 0, size[0], size[1] // 2))
    out = io.BytesIO()
    picture.save(out, kind)
    return out.getvalue()


def zipped(entry):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        z.writestr(entry, pictured("PNG"))
    return out.getvalue()


def xmp():
    return b"<x:xmpmeta><xmpGImg:image>" + base64.b64encode(pictured("JPEG")) + b"</xmpGImg:image></x:xmpmeta>"


def ai():
    """A PDF, as Illustrator saves it: one page with a red square."""
    drawing = b"1 0 0 rg 10 10 80 80 re f"
    objects = [b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Kids[3 0 R]/Count 1>>",
               b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R>>",
               b"<</Length %d>>stream\n" % len(drawing) + drawing + b"\nendstream"]
    out, places = b"%PDF-1.6\n", []
    for i, body in enumerate(objects, 1):
        places.append(len(out))
        out += b"%d 0 obj" % i + body + b"endobj\n"
    table = b"xref\n0 5\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % p for p in places)
    return out + table + b"trailer<</Size 5/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % len(out)


def palettes():
    def name(text):
        return (text + "\0").encode("utf-16-be")

    body = struct.pack(">H", 5) + name("kiwi") + b"RGB " + struct.pack(">3fH", 0, 0.6, 0, 2)
    ase = b"ASEF" + struct.pack(">2HIHI", 1, 0, 1, 1, len(body)) + body
    red = struct.pack(">5H", 0, 65535, 0, 0, 0)
    aco = struct.pack(">2H", 1, 1) + red + struct.pack(">2H", 2, 1) + red + struct.pack(">I", 5) + name("kiwi")
    return ase, aco


put("sample.ai", ai())
put("sample.eps", b"%!PS-Adobe-3.0 EPSF-3.0\n" + xmp())
put("sample.indd", b"\x06\x06\xed\xf5" + bytes(60) + xmp())
put("sample.sketch", zipped("previews/preview.png"))
put("sample.fig", zipped("thumbnail.png"))
ase, aco = palettes()
put("sample.ase", ase)
put("sample.aco", aco)

# Programs and libraries ------------------------------------------------------
WINDOWS = """#![no_std]
#![no_main]
#[panic_handler] fn p(_: &core::panic::PanicInfo) -> ! { loop {} }
#[link(name = "kernel32", kind = "raw-dylib")] unsafe extern "system" { fn ExitProcess(c: u32) -> !; }
#[unsafe(no_mangle)] pub extern "system" fn start() -> ! { unsafe { ExitProcess(0) } }
#[unsafe(no_mangle)] pub extern "system" fn kiwi() -> u32 { 7 }
#[unsafe(no_mangle)] pub extern "system" fn _DllMainCRTStartup(_: usize, _: u32, _: usize) -> i32 { 1 }
"""
with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)
    (tmp / "w.rs").write_text(WINDOWS)
    (tmp / "r.rs").write_text("pub fn kiwi()->u32{7}")
    (tmp / "k.c").write_text("int kiwi(void){return 7;} int main(void){return kiwi();}")
    (tmp / "l.c").write_text("int kiwi(void){return 7;} static int seed=3; int melon(void){return seed;}")
    (tmp / "w.wat").write_text('(module (import "env" "log" (func (param i32))) (memory (export "memory") 1)'
                               ' (func (export "kiwi") (result i32) i32.const 7))')
    windows = ["rustc", "--edition", "2024", "w.rs", "--target", "x86_64-pc-windows-msvc", "-Clinker=rust-lld",
               "-Clinker-flavor=lld-link", "-Cpanic=abort", "-Copt-level=s", "-Clink-arg=/nodefaultlib"]
    run(*windows, "--crate-type=bin", "-osample.exe", "-Clink-arg=/entry:start", "-Clink-arg=/subsystem:console", cwd=tmp)
    run(*windows, "--crate-type=cdylib", "-osample.dll", cwd=tmp)
    run("rustc", "--crate-type=rlib", "--crate-name=kiwi", "-O", "r.rs", "-osample.rlib", cwd=tmp)
    run("gcc", "-Os", "-s", "-rdynamic", "k.c", "-osample.elf", cwd=tmp)
    run("gcc", "-Os", "-s", "-shared", "-fPIC", "l.c", "-osample.so", cwd=tmp)
    run("gcc", "-Os", "-c", "l.c", "-osample.o", cwd=tmp)
    run("ar", "rcsD", "sample.a", "sample.o", cwd=tmp)
    run("wat2wasm", "w.wat", "-o", "sample.wasm", cwd=tmp)
    shutil.copy(tmp / "sample.dll", tmp / "sample.sys")
    shutil.copy(tmp / "sample.dll.lib", tmp / "sample.lib")
    for ext in ("exe", "dll", "sys", "lib", "elf", "so", "o", "a", "rlib", "wasm"):
        put(f"sample.{ext}", (tmp / f"sample.{ext}").read_bytes())
