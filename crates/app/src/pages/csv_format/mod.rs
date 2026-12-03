//! CSV formats of a bank (RUST/20): the card of the bank page, the editor and the wizard.
//!
//! The editor and the wizard are the same page (`CsvFormatPage`) over the same state: the
//! wizard only presents it step by step.

mod bank_formats;
mod editor;
mod fields;
mod wizard;

use std::path::{Path, PathBuf};

use gpui_kit::{App, Hsla, PathPromptOptions, SharedString};
use paraige_core::csv_import::{
    ColumnRole, CompiledFormat, CsvFormat, FormatError, ParseOutput, RawTable, decode, parse_text,
    read_sample,
};

pub use bank_formats::render_formats_card;
pub use editor::{CsvFormatPage, skipped_list};

use crate::app_state::{self, Notice};
use crate::i18n::tr;
use crate::ui::palette;

/// Larger files are refused as samples (a statement is a few hundred KB).
const MAX_SAMPLE_BYTES: u64 = 20 * 1024 * 1024;

/// Raw lines shown in the preview.
pub const RAW_PREVIEW_ROWS: usize = 15;

/// A CSV file loaded to try a format on.
#[derive(Debug, Clone)]
pub struct SampleFile {
    pub name: String,
    pub text: String,
    pub encoding: &'static str,
}

impl SampleFile {
    pub fn read(path: &Path) -> anyhow::Result<SampleFile> {
        let size = std::fs::metadata(path)?.len();
        anyhow::ensure!(size <= MAX_SAMPLE_BYTES, "file too large ({size} bytes)");
        let bytes = std::fs::read(path)?;
        let (text, encoding) = decode(&bytes);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(SampleFile {
            name,
            text,
            encoding,
        })
    }
}

/// What the preview shows for a format and a sample.
#[derive(Debug, Default)]
pub struct DraftPreview {
    pub errors: Vec<FormatError>,
    /// The first raw lines, read with the CSV settings of the format.
    pub raw: Option<RawTable>,
    /// Analysed rows and skipped rows (only when the format is valid).
    pub output: Option<ParseOutput>,
}

impl DraftPreview {
    pub fn compute(format: &CsvFormat, sample: Option<&SampleFile>) -> DraftPreview {
        let raw = sample.map(|sample| read_sample(&sample.text, &format.csv, RAW_PREVIEW_ROWS));
        match CompiledFormat::new(format.clone()) {
            Ok(compiled) => DraftPreview {
                errors: Vec::new(),
                raw,
                output: sample.map(|sample| parse_text(&sample.text, sample.encoding, &compiled)),
            },
            Err(errors) => DraftPreview {
                errors,
                raw,
                output: None,
            },
        }
    }
}

/// "regex invalide (filtre 2) : …": a format error in the interface language.
pub fn format_error_text(error: &FormatError) -> SharedString {
    use paraige_core::csv_import::RegexPlace;
    let place = |place: &RegexPlace| match place {
        RegexPlace::Cleanup => tr("csv_format.place.cleanup").to_string(),
        RegexPlace::DateOverride => tr("csv_format.place.date_override").to_string(),
        RegexPlace::Filter(n) => rust_i18n::t!("csv_format.place.filter", n = n).into_owned(),
        RegexPlace::Transform(n) => rust_i18n::t!("csv_format.place.transform", n = n).into_owned(),
    };
    let detail = match error {
        FormatError::InvalidDatePattern(text) | FormatError::InvalidOverridePattern(text) => {
            text.clone()
        }
        FormatError::IndexTooLarge(index) => index.to_string(),
        FormatError::InvalidRegex { place: p, message }
        | FormatError::InvalidReplacement { place: p, message } => {
            format!("{} — {message}", place(p))
        }
        _ => String::new(),
    };
    let label = tr(error.i18n_key());
    if detail.is_empty() {
        label
    } else {
        format!("{label} : {detail}").into()
    }
}

/// Colour of a column role in the raw preview.
pub fn role_color(role: ColumnRole, cx: &App) -> Option<Hsla> {
    let index = match role {
        ColumnRole::BookingDate => 0,
        ColumnRole::ValueDate => 1,
        ColumnRole::Description => 2,
        ColumnRole::Amount | ColumnRole::Debit => 3,
        ColumnRole::Credit => 4,
        ColumnRole::Balance => 5,
        ColumnRole::Currency => 6,
        ColumnRole::OperationType => 7,
        ColumnRole::Ignore => return None,
    };
    Some(palette::series(index, cx))
}

/// "3 · Libellé" (or "3" without header): how a column is named in the selects.
pub fn column_label(index: usize, header: Option<&[String]>) -> String {
    match header.and_then(|names| names.get(index)) {
        Some(name) if !name.trim().is_empty() => format!("{index} · {}", name.trim()),
        _ => index.to_string(),
    }
}

/// Asks for a CSV file, then calls `on_file` with its path (nothing if cancelled).
pub fn pick_csv_file(cx: &mut App, on_file: impl FnOnce(PathBuf, &mut App) + 'static) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(tr("csv_format.choose_file")),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = receiver.await else {
            return;
        };
        if let Some(path) = paths.into_iter().next() {
            cx.update(|cx| on_file(path, cx));
        }
    })
    .detach();
}

/// Reads a sample file; an error is shown as a notification.
pub fn read_sample_file(path: &Path, cx: &mut App) -> Option<SampleFile> {
    match SampleFile::read(path) {
        Ok(sample) => Some(sample),
        Err(error) => {
            app_state::push_notice(Notice::error(format!("{} : {error:#}", path.display())), cx);
            None
        }
    }
}
