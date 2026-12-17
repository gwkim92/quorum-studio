use super::{EXPANDED_LIMIT, TEXT_LIMIT};
use crate::Result;
use cfb::CompoundFile;
use flate2::read::DeflateDecoder;
use std::io::{Cursor, Read};

type Ole<'a> = CompoundFile<Cursor<&'a [u8]>>;
const INVALID: &str = "MEDIA_FORMAT";
const LOCKED: &str = "DOCUMENT_LOCKED";

fn header<const N: usize>(ole: &mut Ole<'_>, name: &str) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    ole.open_stream(name)
        .and_then(|mut stream| stream.read_exact(&mut bytes))
        .map_err(|_| INVALID)?;
    Ok(bytes)
}

fn read_bounded(reader: impl Read, remaining: &mut usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader
        .take(*remaining as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| INVALID)?;
    *remaining = remaining.checked_sub(data.len()).ok_or("MEDIA_SIZE")?;
    Ok(data)
}

pub(super) fn extract(ext: &str, bytes: &[u8]) -> Result<String> {
    let mut ole = CompoundFile::open(Cursor::new(bytes)).map_err(|_| INVALID)?;
    match ext {
        "hwp" => return hwp(&mut ole),
        "docx" | "xlsx" | "pptx"
            if ole.is_stream("EncryptedPackage") && ole.is_stream("EncryptionInfo") =>
        {
            return Err(LOCKED);
        }
        "doc" => {
            let fib = header::<32>(&mut ole, "WordDocument")?;
            if !fib.starts_with(&[0xec, 0xa5]) {
                return Err(INVALID);
            }
            if fib[11] & 1 != 0 {
                return Err(LOCKED);
            }
        }
        "ppt" if ole.is_stream("PowerPoint Document") => {
            let user = header::<16>(&mut ole, "Current User")?;
            if !user.starts_with(&[0, 0, 0xf6, 0x0f]) {
                return Err(INVALID);
            }
            match user[12..] {
                [0xdf, 0xc4, 0xd1, 0xf3] => return Err(LOCKED),
                [0x5f, 0xc0, 0x91, 0xe3] => {}
                _ => return Err(INVALID),
            }
        }
        "xls" => {
            let name = if ole.is_stream("Workbook") {
                "Workbook"
            } else {
                "Book"
            };
            let stream = ole.open_stream(name).map_err(|_| INVALID)?;
            let mut limit = EXPANDED_LIMIT;
            workbook(&read_bounded(stream, &mut limit)?)?;
        }
        _ => return Err(INVALID),
    }
    // These streams may contain deleted revisions and hidden cells. Keep the
    // original attachment without scraping strings for a preview.
    Ok(String::new())
}

fn workbook(mut data: &[u8]) -> Result<()> {
    // BIFF5/8 workbook globals begin with BOF. FILEPASS precedes encrypted data.
    if !matches!(data, [9, 8, 8 | 16, 0, 0, 5 | 6, 5, 0, ..]) {
        return Err(INVALID);
    }
    loop {
        let ([a, b, c, d], rest) = data.split_first_chunk::<4>().ok_or(INVALID)?;
        let size = u16::from_le_bytes([*c, *d]) as usize;
        data = rest.get(size..).ok_or(INVALID)?;
        match u16::from_le_bytes([*a, *b]) {
            0x002f => return Err(LOCKED),
            0x000a if size == 0 => return Ok(()),
            _ => {}
        }
    }
}

fn hwp(ole: &mut Ole<'_>) -> Result<String> {
    let file = header::<40>(ole, "FileHeader")?;
    if !file.starts_with(b"HWP Document File") || file[35] != 5 {
        return Err(INVALID);
    }
    let flags = u16::from_le_bytes([file[36], file[37]]);
    // Password, distribution-only, DRM or certificate protection.
    if flags & 0x0516 != 0 {
        return Err(LOCKED);
    }
    let mut sections = Vec::new();
    if ole.is_storage("BodyText") {
        for entry in ole.read_storage("BodyText").map_err(|_| INVALID)? {
            if !entry.is_stream() {
                continue;
            }
            if let Some(n) = entry
                .name()
                .strip_prefix("Section")
                .and_then(|s| s.parse::<u32>().ok())
            {
                sections.push((n, entry.path().to_owned()));
            }
        }
    }
    sections.sort_unstable_by_key(|(n, _)| *n);
    if sections.is_empty() && !ole.is_stream("PrvText") {
        return Err(INVALID);
    }
    let mut remaining = EXPANDED_LIMIT;
    let mut text = Vec::new();
    for (_, path) in sections {
        let stream = ole.open_stream(path).map_err(|_| INVALID)?;
        let data = if flags & 1 != 0 {
            read_bounded(DeflateDecoder::new(stream), &mut remaining)?
        } else {
            read_bounded(stream, &mut remaining)?
        };
        paragraphs(&data, &mut text)?;
    }
    if text.iter().all(|&unit| unit <= 32) && ole.is_stream("PrvText") {
        let preview = ole.open_stream("PrvText").map_err(|_| INVALID)?;
        let data = read_bounded(preview, &mut remaining)?;
        text.clear();
        text.extend(
            utf16(&data)?
                .take(2 * TEXT_LIMIT)
                .filter(|&unit| unit != 0 && unit != 0xfeff),
        );
    }
    let output: String = char::decode_utf16(text)
        .take(TEXT_LIMIT)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    Ok(output.trim().to_owned())
}

fn utf16(data: &[u8]) -> Result<impl Iterator<Item = u16> + '_> {
    if data.len() % 2 != 0 {
        return Err(INVALID);
    }
    Ok(data
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]])))
}

fn paragraphs(mut data: &[u8], text: &mut Vec<u16>) -> Result<()> {
    while !data.is_empty() {
        let (raw, rest) = data.split_first_chunk().ok_or(INVALID)?;
        let record = u32::from_le_bytes(*raw);
        let mut size = record >> 20;
        data = rest;
        if size == 0xfff {
            let (raw, rest) = data.split_first_chunk().ok_or(INVALID)?;
            size = u32::from_le_bytes(*raw);
            data = rest;
        }
        let (payload, rest) = data.split_at_checked(size as usize).ok_or(INVALID)?;
        data = rest;
        if record & 0x3ff != 67 {
            continue;
        }
        let mut units = utf16(payload)?;
        while text.len() < 2 * TEXT_LIMIT {
            let Some(unit) = units.next() else { break };
            match unit {
                // Inline and extended controls occupy eight UTF-16 units.
                1..=9 | 11..=12 | 14..=23 => {
                    units.nth(6).ok_or(INVALID)?;
                    if unit == 9 {
                        text.push(9);
                    }
                }
                10 | 13 => text.push(10),
                24 => text.push(45),
                30 | 31 => text.push(32),
                0 | 25..=29 => {}
                _ => text.push(unit),
            }
        }
        if text.len() < 2 * TEXT_LIMIT && text.last() != Some(&10) {
            text.push(10);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    fn compound(streams: &[(&str, &[u8])]) -> Vec<u8> {
        let mut ole = CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        for &(name, data) in streams {
            if name.starts_with("BodyText/") {
                ole.create_storage_all("BodyText").unwrap();
            }
            ole.create_stream(name).unwrap().write_all(data).unwrap();
        }
        ole.flush().unwrap();
        ole.into_inner().into_inner()
    }

    fn file_header(flags: u8) -> [u8; 256] {
        let mut header = [0; 256];
        header[..17].copy_from_slice(b"HWP Document File");
        header[35] = 5;
        header[36] = flags;
        header
    }

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn deflate(data: &[u8]) -> Vec<u8> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn hwp_body_precedes_preview_and_skips_control_payloads() {
        let payload = wide("\u{2}secret\u{2}한글 😀\r");
        let mut section = (67 | ((payload.len() as u32) << 20)).to_le_bytes().to_vec();
        section.extend(payload);
        let mut extended = (0xfff00000u32 | 67).to_le_bytes().to_vec();
        extended.extend(4u32.to_le_bytes());
        extended.extend(wide("끝\r"));
        for compressed in [0, 1] {
            let encode = |data: &[u8]| {
                if compressed == 1 {
                    deflate(data)
                } else {
                    data.to_vec()
                }
            };
            let bytes = compound(&[
                ("FileHeader", &file_header(compressed)),
                ("BodyText/Section10", &encode(&extended)),
                ("BodyText/Section2", &encode(&section)),
                ("PrvText", &wide("미리보기")),
            ]);
            assert_eq!(extract("hwp", &bytes).unwrap(), "한글 😀\n끝");
        }
    }

    #[test]
    fn hwp_preview_never_bypasses_protection_or_corruption() {
        let file = |flags| {
            compound(&[
                ("FileHeader", &file_header(flags)),
                ("PrvText", &wide("문서")),
            ])
        };
        assert_eq!(extract("hwp", &file(0)).unwrap(), "문서");
        assert_eq!(extract("hwp", &file(2)), Err(LOCKED));
        assert_eq!(extract("doc", &file(0)), Err(INVALID));
        let truncated = compound(&[
            ("FileHeader", &file_header(0)),
            ("BodyText/Section0", &[67, 0, 32, 0]),
            ("PrvText", &wide("문서")),
        ]);
        assert_eq!(extract("hwp", &truncated), Err(INVALID));
    }

    #[test]
    fn sections_share_the_same_inflation_budget() {
        let data = deflate(&[0; 500]);
        let mut remaining = 999;
        let read = |budget: &mut usize| read_bounded(DeflateDecoder::new(data.as_slice()), budget);
        assert_eq!(read(&mut remaining).unwrap().len(), 500);
        assert_eq!(read(&mut remaining), Err("MEDIA_SIZE"));
    }

    #[test]
    fn hwp_text_limit_counts_unicode_characters() {
        let bytes = compound(&[
            ("FileHeader", &file_header(0)),
            ("PrvText", &wide(&"😀".repeat(TEXT_LIMIT + 1))),
        ]);
        assert_eq!(extract("hwp", &bytes).unwrap(), "😀".repeat(TEXT_LIMIT));
    }

    #[test]
    fn office_recognizes_file_headers_and_locks_without_scraping_text() {
        let mut fib = [0; 32];
        fib[..2].copy_from_slice(&[0xec, 0xa5]);
        assert_eq!(
            extract("doc", &compound(&[("WordDocument", &fib)])).unwrap(),
            ""
        );
        fib[11] = 1;
        assert_eq!(
            extract("doc", &compound(&[("WordDocument", &fib)])),
            Err(LOCKED)
        );
        let mut book = [9, 8, 8, 0, 0, 5, 5, 0, 0, 0, 0, 0, 10, 0, 0, 0];
        assert_eq!(extract("xls", &compound(&[("Book", &book)])).unwrap(), "");
        book[12] = 0x2f;
        assert_eq!(
            extract("xls", &compound(&[("Workbook", &book)])),
            Err(LOCKED)
        );
        let mut user = [
            0, 0, 0xf6, 15, 32, 0, 0, 0, 20, 0, 0, 0, 0x5f, 0xc0, 0x91, 0xe3,
        ];
        let ppt = |header: &[u8]| {
            compound(&[("PowerPoint Document", b"hidden"), ("Current User", header)])
        };
        assert_eq!(extract("ppt", &ppt(&user)).unwrap(), "");
        user[12..].copy_from_slice(&[0xdf, 0xc4, 0xd1, 0xf3]);
        assert_eq!(extract("ppt", &ppt(&user)), Err(LOCKED));
        let locked = compound(&[("EncryptedPackage", b"x"), ("EncryptionInfo", b"y")]);
        for ext in ["docx", "xlsx", "pptx"] {
            assert_eq!(extract(ext, &locked), Err(LOCKED));
            assert_eq!(extract(ext, &ppt(&user)), Err(INVALID));
        }
    }
}
