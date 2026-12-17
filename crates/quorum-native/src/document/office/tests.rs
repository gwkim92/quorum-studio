use super::*;
use flate2::{Compression, write::DeflateEncoder};
use rawzip::{ZipArchiveWriter, path::EntryPath};
use std::io::Write;

fn package(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut archive = ZipArchiveWriter::new(Vec::new());
    for &(path, data) in parts {
        let (mut entry, config) = archive
            .new_file(EntryPath::verbatim(path.as_bytes()))
            .compression_method(CompressionMethod::DEFLATE)
            .start()
            .unwrap();
        let mut writer = config.wrap(DeflateEncoder::new(&mut entry, Compression::fast()));
        writer.write_all(data.as_bytes()).unwrap();
        let (encoder, descriptor) = writer.finish().unwrap();
        encoder.finish().unwrap();
        entry.finish(descriptor).unwrap();
    }
    archive.finish().unwrap()
}

const DOC: &str = "word/document.xml";
const WORD: &str = "<w:document><w:body><w:p><w:r><w:t>한글 &amp; A</w:t><w:tab/><w:t>&#x1f600;</w:t></w:r></w:p><w:p><w:t><![CDATA[2 < 4]]></w:t></w:p></w:body></w:document>";

#[test]
fn word_extracts_text_nodes_and_ignores_embedded_files() {
    let file = package(&[(DOC, WORD), ("word/embeddings/data", "private")]);
    assert_eq!(extract("docx", &file).unwrap(), "한글 & A\t😀\n2 < 4");
    assert_eq!(
        extract("docx", &package(&[(DOC, "<w:document/>")])).unwrap(),
        ""
    );
    for ext in ["xlsx", "pptx", "hwp", "hwpx", "doc", "xls", "ppt"] {
        assert_eq!(extract(ext, &file), Err(FORMAT));
    }
}

#[test]
fn hwpx_uses_section_order_and_detects_protection() {
    let mut parts = vec![
        ("mimetype", "application/hwp+zip"),
        (
            "Contents/section10.xml",
            "<hs:sec><hp:p><hp:t>뒤</hp:t></hp:p></hs:sec>",
        ),
        (
            "Contents/section2.xml",
            "<hs:sec><hp:p><hp:t>앞<hp:tab/>칸</hp:t></hp:p></hs:sec>",
        ),
    ];
    assert_eq!(extract("hwpx", &package(&parts)).unwrap(), "앞\t칸\n\n뒤");
    parts.push((
        "META-INF/manifest.xml",
        "<m:manifest><m:encryption-data/></m:manifest>",
    ));
    assert_eq!(extract("hwpx", &package(&parts)), Err("DOCUMENT_LOCKED"));
}

#[test]
fn workbook_keeps_names_rows_cell_addresses_and_cached_values() {
    let book = package(&[
        (
            "xl/workbook.xml",
            r#"<workbook><sheets><sheet name="기준 &amp; 합계" r:id="s2"/><sheet name="입력" r:id="s1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="s1" Target="/xl/worksheets/sheet1.xml"/><Relationship Id="s2" Target="worksheets/sheet2.xml"/></Relationships>"#,
        ),
        (
            "xl/sharedStrings.xml",
            "<sst><si><r><t>서울</t></r><r><t>시</t></r><rPh><t>phonetic</t></rPh></si></sst>",
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet><sheetData><row><c r="B1" t="inlineStr"><is><t>이름</t></is></c></row></sheetData></worksheet>"#,
        ),
        (
            "xl/worksheets/sheet2.xml",
            r#"<worksheet><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="D1"><f>SUM(B1:C1)</f><v>3</v></c></row><row><c r="A3" t="b"><v>1</v></c></row></sheetData></worksheet>"#,
        ),
    ]);
    assert_eq!(
        extract("xlsx", &book).unwrap(),
        "[기준 & 합계]\nA1=서울시\tD1=3\nA3=TRUE\n[입력]\nB1=이름"
    );
}

#[test]
fn presentation_uses_referenced_slides_only() {
    let file = package(&[
        (
            "ppt/presentation.xml",
            r#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="s2"/></p:sldIdLst></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="s2" Target="slides/slide2.xml"/><Relationship Id="s1" TargetMode="External" Target="https://example.invalid/slide1.xml"/></Relationships>"#,
        ),
        (
            "ppt/slides/slide1.xml",
            "<p:sld><a:p><a:t>unused</a:t></a:p></p:sld>",
        ),
        (
            "ppt/slides/slide2.xml",
            "<p:sld><a:p><a:t>보기</a:t></a:p></p:sld>",
        ),
    ]);
    assert_eq!(extract("pptx", &file).unwrap(), "보기");
}

#[test]
fn presentation_section_ids_are_not_slide_relationships() {
    let file = package(&[
        (
            "ppt/presentation.xml",
            r#"<p:presentation>
                <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
                <p:extLst><p:ext><p14:sectionLst><p14:section>
                    <p14:sldIdLst><p14:sldId id="256"/></p14:sldIdLst>
                </p14:section></p14:sectionLst></p:ext></p:extLst>
            </p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="rId1" Target="slides/slide1.xml"/></Relationships>"#,
        ),
        (
            "ppt/slides/slide1.xml",
            "<p:sld><a:p><a:t>본문</a:t></a:p></p:sld>",
        ),
    ]);
    assert_eq!(extract("pptx", &file).unwrap(), "본문");
}

#[test]
fn rejects_malformed_archives_wrong_roots_and_xml_entities() {
    for xml in [
        "",
        "<book/>",
        "<document>",
        "<document/><document/>",
        "<document>&unknown;</document>",
        "<!DOCTYPE document><document/>",
    ] {
        assert_eq!(extract("docx", &package(&[(DOC, xml)])), Err(FORMAT));
    }
    for other in ["../file", "/absolute", "word/../../invalid", DOC] {
        assert_eq!(
            extract("docx", &package(&[(DOC, WORD), (other, WORD)])),
            Err(FORMAT)
        );
    }
    let mut encrypted = package(&[(DOC, WORD)]);
    encrypted[6] |= 1;
    assert_eq!(extract("docx", &encrypted), Err("DOCUMENT_LOCKED"));
    let mut corrupt = package(&[(DOC, WORD)]);
    let pos = ZipArchive::from_slice(&corrupt).unwrap().directory_offset() as usize;
    corrupt[pos + 16] ^= 0x80;
    assert_eq!(extract("docx", &corrupt), Err(FORMAT));
}

#[test]
fn expanded_bytes_and_repeated_text_are_bounded_separately() {
    let data = package(&[(DOC, WORD), ("part", "abcd")]);
    let archive = ZipArchive::from_slice(data.as_slice()).unwrap();
    let mut package = Package::open(&archive).unwrap();
    package.remaining = WORD.len() + 3;
    assert_eq!(package.read(DOC).unwrap(), WORD);
    assert_eq!(package.read("part"), Err(SIZE));
    let mut text = Text::default();
    text.push(&"가".repeat(TEXT_LIMIT + 1));
    text.push("more");
    assert_eq!(text.value.chars().count(), TEXT_LIMIT);
}
