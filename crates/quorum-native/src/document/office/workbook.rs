use super::{FORMAT, Node, Package, SIZE, Text, attr, xml};
use crate::Result;

pub(super) fn extract(package: &mut Package<'_>, output: &mut Text) -> Result<()> {
    let sheets = package.ordered_parts("xl", "workbook", "sheet", "worksheets/sheet")?;
    if sheets.is_empty() {
        return Err(FORMAT);
    }
    let strings = if package.files.contains_key("xl/sharedStrings.xml") {
        shared_strings(&package.read("xl/sharedStrings.xml")?)?
    } else {
        Vec::new()
    };
    for (file, name) in sheets {
        let name = if name.is_empty() { file } else { &name };
        sheet(&package.read(file)?, name, &strings, output)?;
    }
    Ok(())
}

fn shared_strings(input: &str) -> Result<Vec<String>> {
    let mut table = Vec::new();
    let mut value = String::new();
    let mut text = false;
    let mut phonetic = false;
    xml(input, "sst", |event| {
        match event {
            Node::Open("rPh", _) => phonetic = true,
            Node::Close("rPh") => phonetic = false,
            Node::Open("t", _) => text = true,
            Node::Close("t") => text = false,
            Node::Text(s) if text && !phonetic => value.push_str(s),
            Node::Close("si") => {
                // A sequence of empty <si/> elements can outgrow the XML budget
                // many times over when turned into a table of owned strings.
                if table.len() >= 250_000 {
                    return Err(SIZE);
                }
                table.push(std::mem::take(&mut value));
            }
            _ => (),
        }
        Ok(())
    })?;
    Ok(table)
}

fn sheet(input: &str, name: &str, strings: &[String], output: &mut Text) -> Result<()> {
    let mut header = false;
    let mut first = true;
    let mut kind = String::new();
    let mut address = String::new();
    let mut value = String::new();
    let mut capture = false;
    let mut phonetic = false;
    xml(input, "worksheet", |event| {
        match event {
            Node::Open("row", _) => first = true,
            Node::Open("c", start) => {
                kind = attr(start, "t")?;
                address = attr(start, "r")?;
                value.clear();
            }
            Node::Open("rPh", _) => phonetic = true,
            Node::Close("rPh") => phonetic = false,
            // For formula cells take only a cached result, never the formula.
            Node::Open("v" | "t", _) => capture = true,
            Node::Close("v" | "t") => capture = false,
            Node::Text(s) if capture && !phonetic => value.push_str(s),
            Node::Close("c") if !value.is_empty() => {
                let displayed = match kind.as_str() {
                    "s" => {
                        let index: usize = value.trim().parse().map_err(|_| FORMAT)?;
                        strings.get(index).ok_or(FORMAT)?.as_str()
                    }
                    "b" if value == "1" => "TRUE",
                    "b" if value == "0" => "FALSE",
                    _ => value.as_str(),
                };
                if !displayed.is_empty() {
                    if !header {
                        output.push("\n[");
                        output.push(name);
                        output.push("]");
                        header = true;
                    }
                    output.push(if first { "\n" } else { "\t" });
                    first = false;
                    if !address.is_empty() {
                        output.push(&address);
                        output.push("=");
                    }
                    output.push(displayed);
                }
            }
            _ => (),
        }
        Ok(())
    })
}
