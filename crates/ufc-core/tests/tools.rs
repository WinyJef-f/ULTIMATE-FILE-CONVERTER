//! File Tools integration tests.

use std::path::{Path, PathBuf};
use ufc_core::config::{Collision, Limits};
use ufc_core::tools;
use ufc_core::{CancelToken, ErrorKind};

fn fixture(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/files")
        .join(n)
}

fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF, marker];
    v.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(payload);
    v
}

#[test]
fn strip_jpeg_metadata_keeps_pixels_and_icc() {
    let t = tempfile::tempdir().unwrap();
    let jpg = std::fs::read(fixture("jpeg.jpg")).unwrap();
    let mut data = jpg[..2].to_vec();
    data.extend(segment(0xE1, b"Exif\0\0MM\0*\0\0\0\x08\0\0SECRET-GPS"));
    data.extend(segment(
        0xE1,
        b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta>SECRET-XMP</x:xmpmeta>",
    ));
    data.extend(segment(0xED, b"Photoshop 3.0\0SECRET-IPTC"));
    data.extend(segment(0xFE, b"SECRET-COMMENT"));
    data.extend(segment(0xE2, b"ICC_PROFILE\0\x01\x01fake-icc"));
    data.extend_from_slice(&jpg[2..]);
    let input = t.path().join("photo.jpg");
    std::fs::write(&input, &data).unwrap();

    let rep = tools::strip_metadata(
        &input,
        t.path(),
        true,
        Collision::Rename,
        &Limits::default(),
    )
    .unwrap();
    let out = std::fs::read(&rep.output).unwrap();
    assert!(
        !out.windows(6).any(|w| w == b"SECRET"),
        "metadata left in output"
    );
    assert!(
        out.windows(11).any(|w| w == b"ICC_PROFILE"),
        "ICC profile should be kept"
    );
    for k in ["EXIF", "XMP", "IPTC/Photoshop", "comment"] {
        assert!(
            rep.removed.iter().any(|r| r == k),
            "{k} not reported: {:?}",
            rep.removed
        );
    }
    assert_eq!(std::fs::read(&input).unwrap(), data, "input modified");

    let rep = tools::strip_metadata(
        &input,
        t.path(),
        false,
        Collision::Rename,
        &Limits::default(),
    )
    .unwrap();
    assert!(
        !std::fs::read(&rep.output)
            .unwrap()
            .windows(11)
            .any(|w| w == b"ICC_PROFILE")
    );
}

#[test]
fn strip_png_text_chunks() {
    let t = tempfile::tempdir().unwrap();
    let png = std::fs::read(fixture("png.png")).unwrap();
    let mut chunk = Vec::new();
    let body = b"tEXtAuthor\0SECRET-NAME";
    chunk.extend_from_slice(&((body.len() - 4) as u32).to_be_bytes());
    chunk.extend_from_slice(body);
    chunk.extend_from_slice(&crc32fast::hash(body).to_be_bytes());
    let ihdr_end = 8 + 25;
    let mut data = png[..ihdr_end].to_vec();
    data.extend(chunk);
    data.extend_from_slice(&png[ihdr_end..]);
    let input = t.path().join("a.png");
    std::fs::write(&input, &data).unwrap();
    let rep = tools::strip_metadata(
        &input,
        t.path(),
        true,
        Collision::Rename,
        &Limits::default(),
    )
    .unwrap();
    assert!(
        !std::fs::read(rep.output)
            .unwrap()
            .windows(6)
            .any(|w| w == b"SECRET")
    );
    assert_eq!(rep.removed, vec!["text".to_string()]);
}

#[test]
fn pdf_merge_and_split() {
    let t = tempfile::tempdir().unwrap();
    let merged = t.path().join("m.pdf");
    let n = tools::pdf_merge(
        &[fixture("pdf.pdf"), fixture("pdf.pdf")],
        &merged,
        &Limits::default(),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(n, 2);
    // Never overwrites.
    let again = tools::pdf_merge(
        &[fixture("pdf.pdf"), fixture("pdf.pdf")],
        &merged,
        &Limits::default(),
        &CancelToken::new(),
    );
    assert!(again.is_err());
    let parts = tools::pdf_split(
        &merged,
        &t.path().join("s"),
        None,
        Collision::Rename,
        &Limits::default(),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(parts.len(), 2);
    let bad = tools::pdf_split(
        &merged,
        t.path(),
        Some("3"),
        Collision::Rename,
        &Limits::default(),
        &CancelToken::new(),
    );
    assert_eq!(bad.unwrap_err().kind, ErrorKind::InvalidInput);
    let not_pdf = tools::pdf_merge(
        &[fixture("png.png"), fixture("pdf.pdf")],
        &t.path().join("x.pdf"),
        &Limits::default(),
        &CancelToken::new(),
    );
    assert_eq!(not_pdf.unwrap_err().kind, ErrorKind::InvalidInput);
}

#[test]
fn resize_never_enlarges_and_keeps_format() {
    let t = tempfile::tempdir().unwrap();
    let out = tools::resize_image(
        &fixture("jpeg.jpg"),
        t.path(),
        16,
        0,
        Collision::Rename,
        &Limits::default(),
    )
    .unwrap();
    let img = image::open(&out).unwrap();
    assert_eq!((img.width(), img.height()), (16, 12));
    assert_eq!(out.extension().unwrap(), "jpg");
    let out = tools::resize_image(
        &fixture("png.png"),
        t.path(),
        1000,
        1000,
        Collision::Rename,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(image::image_dimensions(out).unwrap(), (64, 48));
}

#[test]
fn extract_refuses_slip_and_cleans_up() {
    let t = tempfile::tempdir().unwrap();
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("ok.txt", o).unwrap();
        std::io::Write::write_all(&mut z, b"ok").unwrap();
        z.start_file("../../escape.txt", o).unwrap();
        std::io::Write::write_all(&mut z, b"bad").unwrap();
        z.finish().unwrap();
    }
    let input = t.path().join("evil.zip");
    std::fs::write(&input, buf.into_inner()).unwrap();
    let out = t.path().join("out");
    let r = tools::extract_archive(&input, &out, &Limits::default(), &CancelToken::new());
    assert_eq!(r.unwrap_err().kind, ErrorKind::InvalidInput);
    assert!(!t.path().join("escape.txt").exists());
    assert_eq!(
        std::fs::read_dir(&out).unwrap().count(),
        0,
        "partial extraction left behind"
    );

    let (dir, n, _) = tools::extract_archive(
        &fixture("zip.zip"),
        &out,
        &Limits::default(),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(n, 2);
    assert_eq!(dir.file_name().unwrap(), "zip");
    let (dir2, ..) = tools::extract_archive(
        &fixture("zip.zip"),
        &out,
        &Limits::default(),
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(dir2.file_name().unwrap(), "zip (1)");
}

#[test]
fn pdf_to_images_renders_each_requested_page() {
    let t = tempfile::tempdir().unwrap();
    let merged = t.path().join("two.pdf");
    tools::pdf_merge(
        &[fixture("pdf.pdf"), fixture("pdf.pdf")],
        &merged,
        &Limits::default(),
        &CancelToken::new(),
    )
    .unwrap();
    let (l, c) = (Limits::default(), CancelToken::new());
    let all = tools::pdf_to_images(
        &merged,
        &t.path().join("png"),
        &tools::PageImages {
            format: "png",
            dpi: 72,
            pages: None,
        },
        Collision::Rename,
        &l,
        &c,
    )
    .unwrap();
    assert_eq!(all.len(), 2);
    assert!(all[0].ends_with("png/two-p1.png") && all[1].ends_with("png/two-p2.png"));
    let (w, h) = image::image_dimensions(&all[0]).unwrap();
    // 72 DPI renders at the page's size in points (A4/Letter-class pages).
    assert!(
        (500..=700).contains(&w) && (700..=900).contains(&h),
        "{w}x{h}"
    );
    // Doubling the DPI doubles the pixel size.
    let hi = tools::pdf_to_images(
        &merged,
        &t.path().join("hi"),
        &tools::PageImages {
            format: "jpeg",
            dpi: 144,
            pages: Some("2"),
        },
        Collision::Rename,
        &l,
        &c,
    )
    .unwrap();
    assert_eq!(hi.len(), 1);
    assert!(hi[0].ends_with("hi/two-p2.jpg"));
    let (w2, h2) = image::image_dimensions(&hi[0]).unwrap();
    assert!(
        w2.abs_diff(2 * w) <= 1 && h2.abs_diff(2 * h) <= 1,
        "{w2}x{h2} vs {w}x{h}"
    );
    // Invalid requests are refused with input errors, writing nothing.
    for (fmt, dpi, pages) in [
        ("gif", 72, None),
        ("png", 5000, None),
        ("png", 72, Some("3")),
    ] {
        let e = tools::pdf_to_images(
            &merged,
            &t.path().join("bad"),
            &tools::PageImages {
                format: fmt,
                dpi,
                pages,
            },
            Collision::Rename,
            &l,
            &c,
        )
        .unwrap_err();
        assert_eq!(e.kind, ErrorKind::InvalidInput, "{fmt} {dpi} {pages:?}");
    }
    assert!(
        !t.path().join("bad").exists()
            || std::fs::read_dir(t.path().join("bad"))
                .unwrap()
                .next()
                .is_none()
    );
    // Pixel limit applies before allocation.
    let tiny = Limits {
        max_image_pixels: 1000,
        ..Limits::default()
    };
    let e = tools::pdf_to_images(
        &merged,
        &t.path().join("lim"),
        &tools::PageImages {
            format: "png",
            dpi: 72,
            pages: None,
        },
        Collision::Rename,
        &tiny,
        &c,
    )
    .unwrap_err();
    assert_eq!(e.kind, ErrorKind::ResourceExhaustion);
    // Not a PDF.
    let e = tools::pdf_to_images(
        &fixture("png.png"),
        t.path(),
        &tools::PageImages {
            format: "png",
            dpi: 72,
            pages: None,
        },
        Collision::Rename,
        &l,
        &c,
    )
    .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
}
