//! Filters the rows of an archive's data files

use std::io::{Read, Write};

/// How a data file is delimited
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Dialect {
    pub delimiter: u8,
    /// None if quotes have no special meaning, as in most of GBIF's files
    pub quote: Option<u8>,
    pub has_header: bool,
}

impl From<char> for Dialect {
    fn from(delimiter: char) -> Self {
        Self {
            delimiter: u8::try_from(delimiter).unwrap_or(b','),
            quote: Some(b'"'),
            has_header: true,
        }
    }
}

impl Dialect {
    pub fn reader<R: Read>(&self, source: R) -> csv::Reader<R> {
        csv::ReaderBuilder::new()
            .delimiter(self.delimiter)
            .quoting(self.quote.is_some())
            .quote(self.quote.unwrap_or(b'"'))
            .has_headers(self.has_header)
            .flexible(true)
            .from_reader(source)
    }

    pub fn writer<W: Write>(&self, dest: W) -> csv::Writer<W> {
        csv::WriterBuilder::new()
            .delimiter(self.delimiter)
            .quote(self.quote.unwrap_or(b'"'))
            .quote_style(match self.quote {
                Some(_) => csv::QuoteStyle::Necessary,
                None => csv::QuoteStyle::Never,
            })
            .flexible(true)
            .from_writer(dest)
    }
}

/// Copies the header, if there is one, and the rows that `keep` returns true for
pub(super) fn copy_rows<R: Read, W: Write>(
    reader: &mut csv::Reader<R>,
    writer: &mut csv::Writer<W>,
    mut keep: impl FnMut(&csv::ByteRecord) -> bool,
) -> csv::Result<()> {
    if reader.has_headers() {
        let headers = reader.byte_headers()?;
        if !headers.is_empty() {
            writer.write_byte_record(headers)?;
        }
    }
    let mut record = csv::ByteRecord::new();
    while reader.read_byte_record(&mut record)? {
        if keep(&record) {
            writer.write_byte_record(&record)?;
        }
    }
    writer.flush()?;
    Ok(())
}
