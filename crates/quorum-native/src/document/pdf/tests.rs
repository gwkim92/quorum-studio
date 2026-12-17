use super::*;
use std::fmt::Write;

fn fixture(content: &str, locked: bool) -> tempfile::NamedTempFile {
    // A single page, with the text encoded in the content stream rather
    // than a searchable literal. The lock fixture has dummy password fields.
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
    ];
    let mut extra = String::new();
    if locked {
        let bits = "00".repeat(32);
        objects.push(format!(
            "<< /Filter /Standard /V 1 /R 2 /Length 40 /P -4 /O <{bits}> /U <{bits}> >>"
        ));
        extra = format!(" /Encrypt 6 0 R /ID [<{}> <{}>]", &bits[..32], &bits[..32]);
    }
    let size = objects.len() + 1;
    let mut pdf = String::from("%PDF-1.4\n");
    let mut xref = format!("xref\n0 {size}\n0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        writeln!(xref, "{:010} 00000 n ", pdf.len()).unwrap();
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", i + 1).unwrap();
    }
    let start = pdf.len();
    writeln!(
        pdf,
        "{xref}trailer\n<< /Size {size} /Root 1 0 R{extra} >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), pdf).unwrap();
    file
}

#[test]
fn text_is_decoded_without_unnecessary_previews() {
    let file = fixture("BT /F1 12 Tf 40 700 Td <73616D706C65> Tj ET\n", false);
    let (text, previews) = extract(file.path(), 3).unwrap();
    if cfg!(quorum_pdf_helper) || Path::new("/usr/bin/pdftotext").is_file() {
        assert_eq!(text.trim(), "sample");
        let locked = fixture("", true);
        assert_eq!(extract(locked.path(), 0), Err("DOCUMENT_LOCKED"));
        fs::write(file.path(), "%PDF-1.4\ninvalid\n%%EOF\n").unwrap();
        assert_eq!(extract(file.path(), 1), Err("MEDIA_FORMAT"));
    } else {
        assert!(text.is_empty());
    }
    assert!(previews.is_empty());
}

#[cfg(quorum_pdf_helper)]
#[test]
fn graphics_have_bounded_previews_only_when_requested() {
    let file = fixture("0 0 1 rg 0 0 200 100 re f\n", false);
    assert!(extract(file.path(), 0).unwrap().1.is_empty());
    let (_, pages) = extract(file.path(), 1).unwrap();
    assert_eq!(pages.len(), 1);
    let png = &pages[0];
    assert_eq!(&png[12..16], b"IHDR");
    let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
    assert!(width > 0 && width < height);
    assert_eq!(height, 1280);
}

#[test]
fn reject_truncated_or_oversize_helper_output() {
    assert_eq!(decode(&[0, 0, 0, 2, b'x'], 0), Err("MEDIA_FORMAT"));
    assert_eq!(decode(&[255; 4], 0), Err("DOCUMENT_LIMIT"));
    assert_eq!(decode(&[0; 8], 0), Err("DOCUMENT_LIMIT"));
    assert_eq!(decode(&[0; 8], 1), Err("MEDIA_FORMAT"));
}

#[test]
fn execution_caps_time_and_output() {
    let input = || File::open("/dev/null").unwrap();
    let short = Duration::from_millis(25);
    let mut sleep = Command::new("/bin/sleep");
    assert_eq!(
        run(sleep.arg("5"), input(), 10, short),
        Err("DOCUMENT_LIMIT")
    );
    let mut yes = Command::new("/usr/bin/yes");
    assert_eq!(
        run(&mut yes, input(), 10, TIME_LIMIT),
        Err("DOCUMENT_LIMIT")
    );
}
