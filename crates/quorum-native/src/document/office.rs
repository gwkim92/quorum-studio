//! Read only the document's text-bearing parts, in memory. Attachments, macros,
//! external relationships and XML entity declarations are never evaluated.
use crate::Result;
use flate2::bufread::DeflateDecoder;
use quick_xml::{
    Reader, XmlVersion,
    escape::resolve_xml_entity,
    events::{BytesStart, Event},
};
use rawzip::{CompressionMethod, ZipArchive, ZipSliceArchive, ZipSliceEntry};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

mod legacy;
#[cfg(test)]
mod tests;
mod workbook;

const TEXT_LIMIT: usize = 64_000;
const EXPANDED_LIMIT: usize = 32 * 1024 * 1024;
const MAX_PARTS: usize = 4096;
const FORMAT: &str = "MEDIA_FORMAT";
const SIZE: &str = "MEDIA_SIZE";

pub(super) fn extract(ext: &str, bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        return legacy::extract(ext, bytes);
    }
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(FORMAT);
    }
    let zip = ZipArchive::from_slice(bytes).map_err(|_| FORMAT)?;
    let mut package = Package::open(&zip)?;
    let mut text = Text::default();
    match ext {
        "docx" => paragraphs(&package.read("word/document.xml")?, "document", &mut text)?,
        "xlsx" => workbook::extract(&mut package, &mut text)?,
        "pptx" => {
            for (file, _) in
                package.ordered_parts("ppt", "presentation", "sldId", "slides/slide")?
            {
                paragraphs(&package.read(file)?, "sld", &mut text)?;
            }
        }
        "hwpx" => {
            if package.files.contains_key("mimetype")
                && package.read("mimetype")?.trim() != "application/hwp+zip"
            {
                return Err(FORMAT);
            }
            if package.files.contains_key("META-INF/manifest.xml") {
                xml(&package.read("META-INF/manifest.xml")?, "manifest", |_| {
                    Ok(())
                })?;
            }
            let sections = package.numbered("Contents/section");
            if sections.is_empty() {
                return Err(FORMAT);
            }
            for file in sections {
                paragraphs(&package.read(file)?, "sec", &mut text)?;
            }
        }
        _ => return Err(FORMAT),
    }
    Ok(text.value.trim().to_owned())
}

struct Package<'a> {
    files: BTreeMap<&'a str, ZipSliceEntry<'a>>,
    remaining: usize,
}

impl<'a> Package<'a> {
    fn open(zip: &'a ZipSliceArchive<&[u8]>) -> Result<Self> {
        let mut files = BTreeMap::new();
        let mut ranges = Vec::new();
        for header in zip.entries() {
            if files.len() == MAX_PARTS {
                return Err(SIZE);
            }
            let header = header.map_err(|_| FORMAT)?;
            let entry = zip.get_entry(header.wayfinder()).map_err(|_| FORMAT)?;
            let local = entry.local_header();
            if header.flags().is_encrypted() || local.flags().is_encrypted() {
                return Err("DOCUMENT_LOCKED");
            }
            let name = std::str::from_utf8(header.file_path().as_bytes()).map_err(|_| FORMAT)?;
            let end = entry.compressed_data_range().1;
            if name.len() > 1024
                || name.contains(['\\', ':', '\0'])
                || name
                    .trim_end_matches('/')
                    .split('/')
                    .any(|s| matches!(s, "" | "." | ".."))
                || local.file_path().as_bytes() != name.as_bytes()
                || local.compression_method() != header.compression_method()
                || header.mode().is_symlink()
                || end > zip.directory_offset()
                || files.insert(name, entry).is_some()
            {
                return Err(FORMAT);
            }
            ranges.push((header.local_header_offset(), end));
        }
        ranges.sort_unstable();
        if files.len() as u64 != zip.entries_hint()
            || zip.end_offset() != zip.get_ref().len() as u64
            || ranges.windows(2).any(|p| p[0].1 > p[1].0)
        {
            return Err(FORMAT);
        }
        Ok(Self {
            files,
            remaining: EXPANDED_LIMIT,
        })
    }

    fn read(&mut self, path: &str) -> Result<String> {
        let entry = self.files.get(path).ok_or(FORMAT)?;
        let expected = entry.claim_verifier();
        if expected.uncompressed_size > self.remaining as u64 {
            return Err(SIZE);
        }
        // Do not trust either ZIP header to bound the inflater.
        let mut output = Vec::new();
        let data = entry.data();
        match entry.local_header().compression_method() {
            CompressionMethod::STORE => {
                if data.len() > self.remaining {
                    return Err(SIZE);
                }
                output.extend_from_slice(data);
            }
            CompressionMethod::DEFLATE => {
                DeflateDecoder::new(data)
                    .take(self.remaining as u64 + 1)
                    .read_to_end(&mut output)
                    .map_err(|_| FORMAT)?;
            }
            _ => return Err(FORMAT),
        }
        self.remaining = self.remaining.checked_sub(output.len()).ok_or(SIZE)?;
        if output.len() as u64 != expected.uncompressed_size
            || rawzip::crc32(&output) != expected.crc
        {
            return Err(FORMAT);
        }
        String::from_utf8(output).map_err(|_| FORMAT)
    }

    fn numbered(&self, prefix: &str) -> Vec<&'a str> {
        let mut parts: Vec<_> = self
            .files
            .keys()
            .filter_map(|&name| {
                let n = name.strip_prefix(prefix)?.strip_suffix(".xml")?;
                n.parse::<u32>().ok().map(|index| (index, name))
            })
            .collect();
        parts.sort_unstable();
        parts.into_iter().map(|(_, name)| name).collect()
    }

    // Sheet and slide numbers are storage IDs. A reordered workbook or deck
    // specifies display order via relationship IDs in the parent part.
    fn ordered_parts(
        &mut self,
        dir: &str,
        parent: &str,
        item: &str,
        prefix: &str,
    ) -> Result<Vec<(&'a str, String)>> {
        let mut order = Vec::new();
        let mut depth = 0usize;
        let mut main_slide_list = false;
        xml(
            &self.read(&format!("{dir}/{parent}.xml"))?,
            parent,
            |event| {
                match event {
                    Node::Open(tag, start) => {
                        depth += 1;
                        // PowerPoint sections repeat numeric slide IDs under a
                        // nested sldIdLst. Only the main list carries slide links.
                        if depth == 2 {
                            main_slide_list = tag == "sldIdLst";
                        }
                        if tag == item && (item != "sldId" || (depth == 3 && main_slide_list)) {
                            if order.len() == MAX_PARTS {
                                return Err(SIZE);
                            }
                            order.push((attr(start, ":id")?, attr(start, "name")?));
                        }
                    }
                    Node::Close(_) => depth -= 1,
                    Node::Text(_) => (),
                }
                Ok(())
            },
        )?;
        let files = self.numbered(&format!("{dir}/{prefix}"));
        let rels = format!("{dir}/_rels/{parent}.xml.rels");
        if !self.files.contains_key(rels.as_str()) {
            let names = order
                .into_iter()
                .map(|(_, name)| name)
                .chain(std::iter::repeat_with(String::new));
            return Ok(files.into_iter().zip(names).collect());
        }
        let mut files: BTreeSet<_> = files.into_iter().collect();
        let mut targets = BTreeMap::new();
        xml(&self.read(&rels)?, "Relationships", |event| {
            if let Node::Open("Relationship", start) = event {
                let target = attr(start, "Target")?;
                let path = target
                    .strip_prefix('/')
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("{dir}/{target}"));
                // Only refer to the exact in-memory sheet/slide parts indexed above.
                if attr(start, "TargetMode")? != "External" {
                    if let Some(file) = files.take(path.as_str()) {
                        targets.insert(attr(start, "Id")?, file);
                    }
                }
            }
            Ok(())
        })?;
        let mut selected = Vec::new();
        for (id, name) in order {
            if let Some(file) = targets.remove(&id) {
                selected.push((file, name));
            } else if item == "sldId" {
                return Err(FORMAT);
            }
        }
        Ok(selected)
    }
}

#[derive(Default)]
struct Text {
    value: String,
    len: usize,
}

impl Text {
    fn push(&mut self, s: &str) {
        if self.len < TEXT_LIMIT {
            let before = self.value.len();
            self.value.extend(s.chars().take(TEXT_LIMIT - self.len));
            self.len += self.value[before..].chars().count();
        }
    }
}

enum Node<'a> {
    Open(&'a str, &'a BytesStart<'a>),
    Text(&'a str),
    Close(&'a str),
}

fn attr(start: &BytesStart<'_>, key: &str) -> Result<String> {
    for a in start.attributes() {
        let a = a.map_err(|_| FORMAT)?;
        if a.key.0 == key || (key == ":id" && a.key.0.ends_with(key)) {
            return a
                .normalized_value(XmlVersion::Implicit1_0)
                .map(|s| s.into_owned())
                .map_err(|_| FORMAT);
        }
    }
    Ok(String::new())
}

fn xml(input: &str, root: &str, mut visit: impl FnMut(Node<'_>) -> Result<()>) -> Result<()> {
    if input.contains('\0') {
        return Err(FORMAT);
    }
    let mut reader = Reader::from_str(input);
    reader.config_mut().expand_empty_elements = true;
    let mut depth = 0usize;
    let mut seen = false;
    loop {
        match reader.read_event().map_err(|_| FORMAT)? {
            Event::Start(start) => {
                let tag = start.local_name().into_inner();
                if depth == 0 && (seen || tag != root) {
                    return Err(FORMAT);
                }
                if depth >= 128 {
                    return Err(SIZE);
                }
                for (index, attribute) in start.attributes().enumerate() {
                    if index >= 256 {
                        return Err(SIZE);
                    }
                    attribute.map_err(|_| FORMAT)?;
                }
                if tag == "encryption-data" {
                    return Err("DOCUMENT_LOCKED");
                }
                seen = true;
                depth += 1;
                visit(Node::Open(tag, &start))?;
            }
            Event::End(end) => {
                depth = depth.checked_sub(1).ok_or(FORMAT)?;
                visit(Node::Close(end.local_name().as_ref()))?;
            }
            Event::Text(s) if depth > 0 => visit(Node::Text(&s.xml10_content()))?,
            Event::Text(s) if s.trim().is_empty() => (),
            Event::CData(s) if depth > 0 => visit(Node::Text(&s.xml10_content()))?,
            Event::GeneralRef(s) if depth > 0 => {
                if let Some(c) = s.resolve_char_ref().map_err(|_| FORMAT)? {
                    visit(Node::Text(c.encode_utf8(&mut [0; 4])))?;
                } else {
                    visit(Node::Text(resolve_xml_entity(&s).ok_or(FORMAT)?))?;
                }
            }
            Event::Decl(_) if !seen => (),
            Event::Comment(_) | Event::PI(_) => (),
            Event::Eof if seen && depth == 0 => return Ok(()),
            _ => return Err(FORMAT),
        }
    }
}

fn paragraphs(input: &str, root: &str, output: &mut Text) -> Result<()> {
    let mut text = false;
    xml(input, root, |event| {
        match event {
            Node::Open("t", _) => text = true,
            Node::Text(s) if text => output.push(s),
            Node::Close("t") => text = false,
            Node::Open("tab", _) => output.push("\t"),
            Node::Open("br" | "cr" | "lineBreak", _) | Node::Close("p") => output.push("\n"),
            _ => (),
        }
        Ok(())
    })?;
    output.push("\n");
    Ok(())
}
