//! Spreadsheets.

use crate::doc::{Block, Cell as DocCell, Document, Inline, ParaFmt, Table};
use crate::{Format, Result, invalid};
use calamine::{Data, Reader};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    /// Excel day number, and whether there is a time of day.
    Date(f64),
}

impl Value {
    pub fn show(&self) -> String {
        match self {
            Value::Empty => String::new(),
            Value::Text(s) => s.clone(),
            Value::Number(n) => number(*n),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Value::Date(d) => date(*d),
        }
    }
}

/// Shortest text that gives the same number back, without the noise of binary fractions.
fn number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    // Excel keeps 15 significant digits: 0.1+0.2 shows as 0.3.
    let r: f64 = format!("{n:.14e}").parse().unwrap_or(n);
    format!("{r}")
}

fn date(serial: f64) -> String {
    let days = serial.floor();
    let mut secs = ((serial - days) * 86400.0).round() as i64;
    // Day 60 is a 29 February 1900 that never existed.
    let mut z = days as i64 + if days >= 60.0 { 693_899 + 25_569 - 25_569 } else { 693_900 };
    if secs == 86400 {
        secs = 0;
        z += 1;
    }
    let time = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    if days == 0.0 {
        return time;
    }
    // Days are counted from 1 March of year 0.
    let z = z;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    if secs == 0 { format!("{y:04}-{m:02}-{d:02}") } else { format!("{y:04}-{m:02}-{d:02} {time}") }
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Value>>,
}

pub fn read(path: &Path, from: Format) -> Result<Vec<Sheet>> {
    match from {
        Format::Csv | Format::Tsv => Ok(vec![read_csv(path, from)?]),
        _ => {
            let mut book = calamine::open_workbook_auto(path).map_err(invalid)?;
            let mut out = Vec::new();
            for name in book.sheet_names().to_vec() {
                let Ok(range) = book.worksheet_range(&name) else { continue };
                // The range starts at the first used cell; leading blanks are put back.
                let (r0, c0) = range.start().unwrap_or((0, 0));
                let mut rows = vec![Vec::new(); r0.min(1000) as usize];
                for r in range.rows() {
                    let mut row = vec![Value::Empty; c0.min(200) as usize];
                    row.extend(r.iter().map(|c| match c {
                        Data::Empty => Value::Empty,
                        Data::String(s) => Value::Text(s.clone()),
                        Data::Float(f) => Value::Number(*f),
                        Data::Int(i) => Value::Number(*i as f64),
                        Data::Bool(b) => Value::Bool(*b),
                        Data::DateTime(d) if d.is_datetime() => Value::Date(d.as_f64()),
                        other => Value::Text(other.to_string()),
                    }));
                    while row.last() == Some(&Value::Empty) {
                        row.pop();
                    }
                    rows.push(row);
                }
                out.push(Sheet { name, rows });
            }
            Ok(out)
        }
    }
}

/// The charts of a workbook, none of which is read.
pub(crate) fn charts(path: &Path, from: Format) -> usize {
    let zip = || zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok();
    match from {
        Format::Xlsx | Format::Xlsb => zip().map_or(0, |z| z.file_names().flatten().filter(|n| n.starts_with("xl/charts/chart") && n.ends_with(".xml")).count()),
        Format::Ods => {
            let list = zip().and_then(|mut z| std::io::read_to_string(std::io::Read::take(z.by_name("META-INF/manifest.xml").ok()?, crate::MAX_ENTRY)).ok()).unwrap_or_default();
            list.matches("\"application/vnd.oasis.opendocument.chart\"").count()
        }
        _ => 0,
    }
}

fn read_csv(path: &Path, from: Format) -> Result<Sheet> {
    let text = crate::doc::text::decode(&std::fs::read(path)?);
    let delim = if from == Format::Tsv { b'\t' } else { separator(&text) };
    let mut rd = csv::ReaderBuilder::new().has_headers(false).flexible(true).delimiter(delim).from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for r in rd.records() {
        let r = r.map_err(invalid)?;
        rows.push(r.iter().map(|s| guess(s, delim == b';')).collect());
    }
    Ok(Sheet { name: "Sheet1".into(), rows })
}

/// French and German spreadsheets separate values with semicolons.
fn separator(text: &str) -> u8 {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(20).collect();
    [b',', b';', b'\t', b'|']
        .into_iter()
        .max_by_key(|d| {
            let count: Vec<usize> = lines
                .iter()
                .map(|l| {
                    let mut quoted = false;
                    l.bytes().filter(|b| {
                        quoted ^= *b == b'"';
                        !quoted && b == d
                    }).count()
                })
                .collect();
            let first = count.first().copied().unwrap_or(0);
            // The right separator appears equally often on each line.
            if first == 0 { 0 } else { count.iter().filter(|c| **c == first).count() * 100 + first.min(99) }
        })
        .unwrap_or(b',')
}

/// Numbers become numbers, but codes such as 007 or long identifiers stay text.
fn guess(s: &str, decimal_comma: bool) -> Value {
    let t = s.trim();
    if t.is_empty() {
        return Value::Empty;
    }
    let digits = t.trim_start_matches('-');
    let plain = digits.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b','))
        && digits.starts_with(|c: char| c.is_ascii_digit())
        && digits.len() <= 15
        && !(digits.len() > 1 && digits.starts_with('0') && !digits[1..].starts_with(['.', ',']));
    if plain {
        let n = if decimal_comma && !t.contains('.') { t.replace(',', ".") } else { t.to_string() };
        if let Ok(v) = n.parse::<f64>()
            && !n.contains(',')
        {
            return Value::Number(v);
        }
    }
    match t {
        "TRUE" | "true" => Value::Bool(true),
        "FALSE" | "false" => Value::Bool(false),
        _ => Value::Text(s.to_string()),
    }
}

pub fn write_csv(sheet: &Sheet, to: Format) -> Result<Vec<u8>> {
    let delim = if to == Format::Tsv { b'\t' } else { b',' };
    // The mark makes Excel read accents correctly.
    let mut out = if to == Format::Csv && sheet.rows.iter().flatten().any(|v| matches!(v, Value::Text(s) if !s.is_ascii())) {
        vec![0xef, 0xbb, 0xbf]
    } else {
        Vec::new()
    };
    let width = sheet.rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut w = csv::WriterBuilder::new().delimiter(delim).from_writer(&mut out);
    for r in &sheet.rows {
        w.write_record((0..width).map(|i| r.get(i).map(Value::show).unwrap_or_default())).map_err(invalid)?;
    }
    w.flush()?;
    drop(w);
    Ok(out)
}

pub fn write_xlsx(sheets: &[Sheet]) -> Result<Vec<u8>> {
    use rust_xlsxwriter::{Format as Fmt, Workbook};
    let mut book = Workbook::new();
    let bold = Fmt::new().set_bold();
    let day = Fmt::new().set_num_format("yyyy-mm-dd");
    let time = Fmt::new().set_num_format("yyyy-mm-dd hh:mm");
    let mut used: Vec<String> = Vec::new();
    for (i, s) in sheets.iter().enumerate() {
        let ws = book.add_worksheet();
        ws.set_name(sheet_name(&s.name, i, &mut used)).map_err(invalid)?;
        let head = header(&s.rows);
        for (y, r) in s.rows.iter().enumerate() {
            for (x, v) in r.iter().enumerate() {
                let (y, x) = (y as u32, x as u16);
                match v {
                    Value::Empty => continue,
                    Value::Text(t) if y == 0 && head => ws.write_with_format(y, x, t, &bold),
                    // Excel refuses cells above 32767 characters.
                    Value::Text(t) => ws.write(y, x, t.chars().take(32767).collect::<String>()),
                    Value::Number(n) => ws.write(y, x, *n),
                    Value::Bool(b) => ws.write(y, x, *b),
                    Value::Date(d) => ws.write_with_format(y, x, *d, if d.fract() == 0.0 { &day } else { &time }),
                }
                .map_err(invalid)?;
            }
        }
        if head {
            ws.set_freeze_panes(1, 0).map_err(invalid)?;
        }
        ws.autofit();
    }
    if sheets.is_empty() {
        book.add_worksheet();
    }
    book.save_to_buffer().map_err(invalid)
}

fn sheet_name(name: &str, i: usize, used: &mut Vec<String>) -> String {
    let clean: String = name.chars().filter(|c| !"[]:*?/\\'".contains(*c)).take(28).collect();
    let mut n = if clean.trim().is_empty() { format!("Sheet{}", i + 1) } else { clean };
    let mut k = 2;
    let base = n.clone();
    while used.iter().any(|u| u.eq_ignore_ascii_case(&n)) {
        n = format!("{base} {k}");
        k += 1;
    }
    used.push(n.clone());
    n
}

/// The first row is a header when it is all text above rows that are not.
pub fn header(rows: &[Vec<Value>]) -> bool {
    let text = |r: &Vec<Value>| !r.is_empty() && r.iter().all(|v| matches!(v, Value::Text(_)));
    rows.len() > 1 && text(&rows[0]) && (rows[1..].iter().take(20).any(|r| !text(r)) || rows[0].len() > 1)
}

pub fn write_ods(sheets: &[Sheet]) -> Result<Vec<u8>> {
    use crate::doc::xml::{PackageWriter, escape};
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" xmlns:number=\"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0\" office:version=\"1.2\"><office:automatic-styles><number:date-style style:name=\"N1\"><number:year number:style=\"long\"/><number:text>-</number:text><number:month number:style=\"long\"/><number:text>-</number:text><number:day number:style=\"long\"/></number:date-style><style:style style:name=\"D\" style:family=\"table-cell\" style:data-style-name=\"N1\"/></office:automatic-styles><office:body><office:spreadsheet>");
    let mut used = Vec::new();
    for (i, sh) in sheets.iter().enumerate() {
        s.push_str(&format!("<table:table table:name=\"{}\">", escape(&sheet_name(&sh.name, i, &mut used))));
        let width = sh.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
        s.push_str(&format!("<table:table-column table:number-columns-repeated=\"{width}\"/>"));
        for r in &sh.rows {
            s.push_str("<table:table-row>");
            for v in r {
                let show = escape(&v.show()).replace('\n', "</text:p><text:p>");
                let attrs = match v {
                    Value::Empty => {
                        s.push_str("<table:table-cell/>");
                        continue;
                    }
                    Value::Text(_) => "office:value-type=\"string\"".to_string(),
                    Value::Number(n) => format!("office:value-type=\"float\" office:value=\"{n}\""),
                    Value::Bool(b) => format!("office:value-type=\"boolean\" office:boolean-value=\"{b}\""),
                    Value::Date(d) if *d >= 1.0 => format!("table:style-name=\"D\" office:value-type=\"date\" office:date-value=\"{}\"", show.replace(' ', "T")),
                    Value::Date(_) => "office:value-type=\"string\"".to_string(),
                };
                s.push_str(&format!("<table:table-cell {attrs}><text:p>{show}</text:p></table:table-cell>"));
            }
            if r.is_empty() {
                s.push_str("<table:table-cell/>");
            }
            s.push_str("</table:table-row>");
        }
        s.push_str("</table:table>");
    }
    s.push_str("</office:spreadsheet></office:body></office:document-content>");
    let mime = "application/vnd.oasis.opendocument.spreadsheet";
    let mut pkg = PackageWriter::new();
    pkg.add("mimetype", mime.as_bytes())?;
    pkg.add("META-INF/manifest.xml", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\"><manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{mime}\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>").as_bytes())?;
    pkg.add("content.xml", s.as_bytes())?;
    pkg.finish()
}

/// Lays the sheets out as tables, for PDF, Word, HTML and Markdown.
pub fn to_document(sheets: &[Sheet]) -> Document {
    let mut doc = Document::default();
    let filled: Vec<&Sheet> = sheets.iter().filter(|s| s.rows.iter().any(|r| !r.is_empty())).collect();
    let mut wide = 0;
    for s in &filled {
        if filled.len() > 1 {
            if !doc.blocks.is_empty() {
                doc.blocks.push(Block::PageBreak);
            }
            doc.blocks.push(Block::Heading { level: 2, inlines: vec![Inline::text(&s.name)], fmt: ParaFmt::default() });
        }
        let width = s.rows.iter().map(Vec::len).max().unwrap_or(0);
        wide = wide.max(width);
        let rows = s
            .rows
            .iter()
            .map(|r| {
                (0..width)
                    .map(|i| {
                        let v = r.get(i).unwrap_or(&Value::Empty);
                        let mut c = DocCell::text(v.show());
                        if matches!(v, Value::Number(_)) {
                            c.align = crate::doc::Align::Right;
                        }
                        c
                    })
                    .collect()
            })
            .collect();
        doc.blocks.push(Block::Table(Table { rows, header: header(&s.rows), ..Default::default() }));
    }
    doc.meta.size = Some(9.0);
    let p = crate::doc::Page { top: 40.0, right: 40.0, bottom: 40.0, left: 40.0, ..Default::default() };
    doc.meta.page = Some(if wide > 7 { crate::doc::Page { width: p.height, height: p.width, ..p } } else { p });
    doc
}

/// Collects the tables of a document, one sheet each.
pub fn from_document(doc: &Document) -> Vec<Sheet> {
    doc.tables()
        .iter()
        .enumerate()
        .map(|(i, t)| Sheet {
            name: format!("Table {}", i + 1),
            rows: t.grid().into_iter().map(|r| r.into_iter().map(|s| guess(s.trim(), false)).collect()).collect(),
        })
        .collect()
}
