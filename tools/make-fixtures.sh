#!/usr/bin/env bash
# Regenerates fixtures/files/ — the small sample inputs the route test-suite
# (crates/ufc-core/tests/routes.rs) converts through every registered route.
#
# Inputs are produced by tools independent of UFC wherever this machine has
# one (FFmpeg, ImageMagick, Pandoc, LibreOffice, zip/tar/gzip/bzip2/xz,
# Python). Formats with no independent writer here (7z, tar.zst, zst and the
# experimental byte containers) are produced by the `ufc` CLI itself; this is
# recorded in fixtures/PROVENANCE.md. Run from the repository root:
#   cargo build -p ufc-cli && tools/make-fixtures.sh
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT="$ROOT/fixtures/files"
UFC="${UFC:-$ROOT/target/debug/ufc}"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
export UFC_CONFIG="$WORK/cfg.toml" UFC_DATA_DIR="$WORK/data" SOURCE_DATE_EPOCH=1767225600
rm -rf "$OUT" && mkdir -p "$OUT"
cd "$WORK"
ff() { ffmpeg -nostdin -hide_banner -loglevel error -y "$@"; }
S="$ROOT/legacy/samples"

# ---- images: 64x48 test pattern with an alpha gradient
ff -f lavfi -i "testsrc2=size=64x48:rate=1,format=rgba,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255*X/W'" -frames:v 1 "$OUT/png.png"
convert "$OUT/png.png" -background white -flatten -quality 85 "$OUT/jpeg.jpg"
convert "$OUT/png.png" "$OUT/gif.gif"
convert "$OUT/png.png" -define webp:lossless=true "$OUT/webp.webp"
convert "$OUT/png.png" -compress lzw "$OUT/tiff.tiff"
convert "$OUT/png.png" "BMP3:$OUT/bmp.bmp"
convert "$OUT/png.png" "$OUT/ico.ico"
convert "$OUT/png.png" "$OUT/tga.tga"
convert "$OUT/png.png" -background white -flatten "$OUT/pnm.ppm"
convert "$OUT/png.png" "$OUT/dds.dds"
ff -i "$OUT/png.png" -frames:v 1 "$OUT/qoi.qoi"
ff -i "$OUT/png.png" -frames:v 1 -pix_fmt gbrpf32le "$OUT/exr.exr"
ff -i "$OUT/png.png" -frames:v 1 "$OUT/hdr.hdr"
ff -i "$OUT/png.png" -frames:v 1 -c:v libjxl -distance 0 "$OUT/jxl.jxl"
cp "$S/hello.svg" "$OUT/svg.svg"

# ---- audio: 0.6 s stereo tone pair
ff -f lavfi -i "sine=f=440:d=0.6" -f lavfi -i "sine=f=660:d=0.6" -filter_complex "[0][1]amerge=inputs=2" -ar 22050 -c:a pcm_s16le "$OUT/wav.wav"
ff -i "$OUT/wav.wav" -c:a flac "$OUT/flac.flac"
ff -i "$OUT/wav.wav" -c:a libmp3lame -b:a 128k "$OUT/mp3.mp3"
ff -i "$OUT/wav.wav" -c:a aac -b:a 128k -f adts "$OUT/aac.aac"
ff -i "$OUT/wav.wav" -c:a aac -b:a 128k "$OUT/m4a.m4a"
ff -i "$OUT/wav.wav" -c:a libvorbis "$OUT/ogg.ogg"
ff -i "$OUT/wav.wav" -c:a libopus -b:a 64k "$OUT/opus.opus"
ff -i "$OUT/wav.wav" -c:a pcm_s16be "$OUT/aiff.aiff"

# ---- video: 1 s 96x64 test pattern with a tone
V=(-f lavfi -i "testsrc2=size=96x64:rate=12:duration=1" -f lavfi -i "sine=f=440:d=1")
ff "${V[@]}" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$OUT/mp4.mp4"
ff "${V[@]}" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$OUT/mov.mov"
ff "${V[@]}" -c:v libx264 -pix_fmt yuv420p -c:a libvorbis -shortest "$OUT/mkv.mkv"
ff "${V[@]}" -c:v libvpx-vp9 -b:v 200k -c:a libopus -shortest "$OUT/webm.webm"
ff "${V[@]}" -c:v mpeg4 -c:a libmp3lame -shortest "$OUT/avi.avi"
ff "${V[@]}" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest -f mpegts "$OUT/ts.ts"
ff "${V[@]}" -c:v mpeg2video -c:a mp2 -shortest -f mpeg "$OUT/mpeg.mpg"

# ---- text and documents
cat > "$OUT/md.md" <<'EOF'
# Fixture document

A paragraph with **bold**, *italic*, `code` and a [link](https://example.org/).
Unicode: café, naïve, Ελληνικά, € — “quotes”.

- item one
- item two

| a | b |
|---|---|
| 1 | 2 |
EOF
cat > "$OUT/txt.txt" <<'EOF'
Plain text fixture.
Second line with Unicode: café, Ελληνικά, €.

A longer line that is long enough to be wrapped by renderers that wrap at a hundred characters or less, to exercise wrapping.
EOF
for f in html docx odt rtf epub latex rst; do
  ext=$f; [ $f = latex ] && ext=tex
  pandoc --standalone --metadata title=Fixture "$OUT/md.md" -o "$OUT/$f.$ext"
done
pandoc "$OUT/md.md" -t pptx -o "$OUT/pptx.pptx"
LO=(soffice --headless --norestore "-env:UserInstallation=file://$WORK/lo")
"${LO[@]}" --convert-to doc --outdir "$WORK/doc" "$OUT/docx.docx" >/dev/null
mv "$WORK/doc/docx.doc" "$OUT/doc.doc"
"${LO[@]}" --convert-to pdf --outdir "$WORK/pdf" "$OUT/docx.docx" >/dev/null
mv "$WORK/pdf/docx.pdf" "$OUT/pdf.pdf"
"${LO[@]}" --convert-to ppt --outdir "$WORK/ppt" "$OUT/pptx.pptx" >/dev/null
mv "$WORK/ppt/pptx.ppt" "$OUT/ppt.ppt"
"${LO[@]}" --convert-to odp --outdir "$WORK/odp" "$OUT/pptx.pptx" >/dev/null
mv "$WORK/odp/pptx.odp" "$OUT/odp.odp"

# ---- data
cat > "$OUT/csv.csv" <<'EOF'
id,name,price,in_stock
1,Apple,0.5,true
2,"Banana, ripe",0.25,false
3,Café,1.75,true
EOF
tr ',' '\t' < "$OUT/csv.csv" | sed 's/"Banana\t ripe"/Banana ripe/' > "$OUT/tsv.tsv"
cat > "$OUT/json.json" <<'EOF'
{"name": "fixture", "version": 1, "tags": ["a", "b"], "nested": {"ok": true, "ratio": 0.5, "unicode": "café €"}}
EOF
printf '%s\n' '{"id": 1, "name": "Apple"}' '{"id": 2, "name": "Banana"}' > "$OUT/jsonl.jsonl"
cat > "$OUT/yaml.yaml" <<'EOF'
name: fixture
version: 1
tags: [a, b]
nested:
  ok: true
  ratio: 0.5
EOF
cat > "$OUT/toml.toml" <<'EOF'
name = "fixture"
version = 1
tags = ["a", "b"]

[nested]
ok = true
ratio = 0.5
EOF
cat > "$OUT/xml.xml" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<catalog version="1">
  <item id="1">Apple</item>
  <item id="2">Banana</item>
  <note>café €</note>
</catalog>
EOF
for f in xlsx xls ods; do
  "${LO[@]}" --convert-to $f --outdir "$WORK/sheet" "$OUT/csv.csv" >/dev/null
  mv "$WORK/sheet/csv.$f" "$OUT/$f.$f"
done

# ---- subtitles
cp "$S/hello.srt" "$OUT/srt.srt"
cp "$S/hello.sbv" "$OUT/sbv.sbv"
cat > "$OUT/vtt.vtt" <<'EOF'
WEBVTT

00:00:00.500 --> 00:00:02.000
Hello, fixture.

00:00:02.500 --> 00:00:04.000
Second cue — with Unicode.
EOF
cat > "$OUT/ass.ass" <<'EOF'
[Script Info]
ScriptType: v4.00+
PlayResX: 384
PlayResY: 288

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.50,0:00:02.00,Default,,0,0,0,,Hello, fixture.
Dialogue: 0,0:00:02.50,0:00:04.00,Default,,0,0,0,,Second line\Nwith a break.
EOF

# ---- fonts (generated by the legacy repository's own sample script)
for f in ttf otf woff woff2; do cp "$S/hello.$f" "$OUT/$f.$f"; done
# CFF-flavoured web fonts (for the *-to-otf routes) are packed by ufc.
"$UFC" convert "$OUT/otf.otf" --to woff -o "$WORK/f" -q >/dev/null
"$UFC" convert "$OUT/otf.otf" --to woff2 -o "$WORK/f" -q >/dev/null
mv "$WORK/f/otf.woff" "$OUT/woff-cff.woff"; mv "$WORK/f/otf.woff2" "$OUT/woff2-cff.woff2"

# ---- archives
mkdir -p "$WORK/tree/sub"
cp "$OUT/txt.txt" "$WORK/tree/readme.txt"
cp "$OUT/json.json" "$WORK/tree/sub/data.json"
(cd "$WORK/tree" && zip -qrX "$OUT/zip.zip" . && tar --sort=name --owner=0 --group=0 --mtime=@1767225600 -cf "$OUT/tar.tar" .)
gzip -9n -c "$OUT/tar.tar" > "$OUT/tgz.tar.gz"
bzip2 -9 -c "$OUT/tar.tar" > "$OUT/tbz2.tar.bz2"
xz -9 -c "$OUT/tar.tar" > "$OUT/txz.tar.xz"
gzip -9n -c "$OUT/txt.txt" > "$OUT/gz.gz"
bzip2 -9 -c "$OUT/txt.txt" > "$OUT/bz2.bz2"
xz -9 -c "$OUT/txt.txt" > "$OUT/xz.xz"
# No independent 7z/zstd writer on the build machine: produced by ufc.
"$UFC" convert "$OUT/zip.zip" --to 7z -o "$WORK/a" -q >/dev/null
"$UFC" convert "$OUT/tar.tar" --to tzst -o "$WORK/a" -q >/dev/null
"$UFC" convert "$OUT/gz.gz" --to zst -o "$WORK/a" -q >/dev/null
mv "$WORK/a/zip.7z" "$OUT/7z.7z"; mv "$WORK/a/tar.tar.zst" "$OUT/tzst.tar.zst"; mv "$WORK/a/gz.zst" "$OUT/zst.zst"

# ---- experimental byte containers
python3 -I -c 'import sys,hashlib
data=b"".join(hashlib.sha256(bytes([i])).digest() for i in range(64))+bytes(range(256))
open(sys.argv[1],"wb").write(data)' "$OUT/bin.bin"
"$UFC" config experimental on >/dev/null
for t in png wav txt; do
  "$UFC" convert "$OUT/bin.bin" --to $t --experimental -o "$WORK/p" -q >/dev/null
  mv "$WORK/p/bin.$t" "$OUT/$t-packed.$t"
done

cd "$OUT" && sha256sum -- * > ../SHA256SUMS
echo "fixtures: $(ls | wc -l) files"
