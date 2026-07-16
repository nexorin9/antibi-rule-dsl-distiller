use calamine::{Data, Dimensions, ExcelDateTime, Range, Reader, Xlsx};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Classification of a single Excel cell value.
///
/// `Empty` is kept distinct from `String("")` so downstream predicate
/// identification can treat intentional blanks (e.g. a missing drug_class on a
/// new rule row) as different from cells that contain an explicit empty
/// string. `Date` vs `DateTime` mirrors what calamine emits through
/// `Data::DateTime` (date-only vs. date+time, encoded as a single f64) so the
/// loader does not have to interpret the value itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcelValueKind {
    Empty,
    String,
    Int,
    Float,
    Bool,
    Date,
    DateTime,
    DateTimeIso,
    DurationIso,
    Error,
}

/// One anchored cell of a worksheet. Coordinates are 1-based for `row_1based`
/// (matches Excel's display) and 0-based for `col_0based` (matches the
/// internal byte/column indexing the predicate-identification layer in T07 /
/// T08 uses). `col_letter` carries the A1-style letter for human auditing and
/// `is_formula` + `merged` keep downstream consumers from silently dropping
/// formula cells or expanding merged regions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExcelCell {
    pub sheet: String,
    pub row_1based: u32,
    pub col_0based: u32,
    pub col_letter: String,
    pub value: String,
    pub value_kind: ExcelValueKind,
    pub is_formula: bool,
    pub merged: bool,
}

/// Errors that the Excel loader can return to the caller. I/O errors from
/// calamine are normalised here so the rest of the pipeline can rely on a
/// single error type.
#[derive(Debug, Error)]
pub enum ExcelLoadError {
    #[error("无法打开 Excel 文件: {path}")]
    Open { path: PathBuf },
    #[error("Sheet 不存在: {sheet}")]
    SheetNotFound { sheet: String },
    #[error("读取 Excel 公式失败: {sheet}")]
    Formula { sheet: String },
}

/// Stateless loader for .xlsx files. The struct is kept around so callers can
/// share a single instance across many files; calamine mutates its own state
/// internally so the loader itself does not need fields.
pub struct ExcelLoader;

impl ExcelLoader {
    pub fn new() -> Self {
        Self
    }

    /// Load every non-empty cell from every sheet of `path`, including the
    /// formula and merged-region metadata. See the module-level docs on
    /// `ExcelCell` for coordinate conventions.
    pub fn ingest_excel(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<Vec<ExcelCell>, ExcelLoadError> {
        let path = path.as_ref();
        let mut workbook: Xlsx<_> = calamine::open_workbook(path).map_err(|_| {
            ExcelLoadError::Open {
                path: path.to_path_buf(),
            }
        })?;

        // merged regions must be loaded before being queried. Failing silently
        // would leave downstream skeleton grouping unable to detect merged
        // header cells; we therefore surface the I/O error rather than ignore.
        workbook
            .load_merged_regions()
            .map_err(|_| ExcelLoadError::Open {
                path: path.to_path_buf(),
            })?;

        let mut out: Vec<ExcelCell> = Vec::new();
        for sheet in workbook.sheet_names() {
            let data_range = workbook.worksheet_range(&sheet).map_err(|_| {
                ExcelLoadError::SheetNotFound {
                    sheet: sheet.clone(),
                }
            })?;
            let formula_range = workbook.worksheet_formula(&sheet).map_err(|_| {
                ExcelLoadError::Formula {
                    sheet: sheet.clone(),
                }
            })?;

            // merged regions for this sheet only
            let merged_regions = workbook
                .merged_regions_by_sheet(&sheet)
                .into_iter()
                .map(|(_, _, dims)| *dims)
                .collect::<Vec<_>>();

            // Cells that are inside a merged region but are NOT the top-left
            // (start) cell are skipped — the value of the top-left cell is
            // the canonical value, per the task contract "合并单元格仅记录首格".
            let followers = collect_merged_followers(&merged_regions);

            // The formula range returned by calamine is sparse and only
            // covers the bounding box of formula cells. Build an absolute
            // (row, col) -> formula-text map so the data-cell loop can look
            // each anchor up without juggling relative coordinates.
            let formula_map = collect_formula_map(&formula_range);

            append_sheet_cells(
                &sheet,
                &data_range,
                &formula_map,
                &merged_regions,
                &followers,
                &mut out,
            );
        }

        // Stable ordering so JSON diffs stay readable across runs.
        out.sort_by(|a, b| {
            a.sheet
                .cmp(&b.sheet)
                .then(a.row_1based.cmp(&b.row_1based))
                .then(a.col_0based.cmp(&b.col_0based))
        });
        Ok(out)
    }
}

impl Default for ExcelLoader {
    fn default() -> Self {
        Self::new()
    }
}

/// Convenience wrapper used by tests / the T05 unified IR layer.
pub fn ingest_excel(path: impl AsRef<Path>) -> Result<Vec<ExcelCell>, ExcelLoadError> {
    ExcelLoader::new().ingest_excel(path)
}

fn append_sheet_cells(
    sheet: &str,
    data: &Range<Data>,
    formula_map: &HashMap<(u32, u32), String>,
    merged_regions: &[Dimensions],
    followers: &HashSet<(u32, u32)>,
    out: &mut Vec<ExcelCell>,
) {
    let merged_starts: HashSet<(u32, u32)> = merged_regions
        .iter()
        .map(|dims| dims.start)
        .collect();

    for (row, col, value) in data.cells() {
        let row = row as u32;
        let col = col as u32;
        if followers.contains(&(row, col)) {
            continue;
        }

        // Empty cells: the task says "空值 / 数字 0 / 日期格式都被显式记录".
        // Only skip cells where calamine reports Data::Empty AND no formula
        // reference points at them — that means a truly blank area of the
        // worksheet. Anything else, including explicit empties from a
        // `=""` formula, is recorded.
        let value_kind = classify(value);
        let _is_empty_cell = matches!(value, Data::Empty);

        let formatted = format_value(value);

        // Formula text: lookup in the pre-built map by absolute coordinates.
        // The map only contains non-empty formula text; cells without a
        // formula are simply absent and fall through to the formatted value.
        let formula_text = formula_map.get(&(row, col)).cloned();
        let (value, is_formula) = if let Some(formula) = formula_text {
            // Always prefer the original formula text when the cell is a
            // formula, so the audit trail shows what the workbook says, not
            // what Excel last computed.
            (formula, true)
        } else {
            (formatted, false)
        };

        out.push(ExcelCell {
            sheet: sheet.to_string(),
            row_1based: row + 1,
            col_0based: col,
            col_letter: col_to_letter(col),
            value,
            value_kind,
            is_formula,
            merged: merged_starts.contains(&(row, col)),
        });
    }
}

/// Flatten calamine's sparse formula range into an absolute (row, col) -> text
/// map. Empty entries (cells inside the bounding box without a formula) are
/// filtered out so the data-cell loop can use `.get(...)` cleanly. The keys
/// are translated to absolute coordinates by adding the range's start — the
/// raw `cells()` iterator yields positions *relative* to `range.start()`.
fn collect_formula_map(range: &Range<String>) -> HashMap<(u32, u32), String> {
    let mut map = HashMap::new();
    let (row_offset, col_offset) = match range.start() {
        Some(start) => (start.0, start.1),
        None => return map,
    };
    for (row, col, value) in range.cells() {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        let abs_row = row_offset + row as u32;
        let abs_col = col_offset + col as u32;
        map.insert((abs_row, abs_col), trimmed.to_string());
    }
    map
}

fn collect_merged_followers(regions: &[Dimensions]) -> HashSet<(u32, u32)> {
    let mut followers = HashSet::new();
    for dims in regions {
        let (r0, c0) = dims.start;
        let (r1, c1) = dims.end;
        for r in r0..=r1 {
            for c in c0..=c1 {
                if (r, c) != (r0, c0) {
                    followers.insert((r, c));
                }
            }
        }
    }
    followers
}

/// Convert a 0-based column index to A1-style letters (0 → A, 25 → Z, 26 → AA).
fn col_to_letter(mut col: u32) -> String {
    let mut out = String::new();
    loop {
        let r = col % 26;
        out.insert(0, (b'A' + r as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out
}

/// Map a calamine `Data` variant to our flat enum. We keep `DateTimeIso` and
/// `DurationIso` separate from `Date` / `DateTime` because those variants
/// carry pre-formatted strings and are not subject to the Excel serial date
/// conversion path used by `Data::DateTime`.
fn classify(data: &Data) -> ExcelValueKind {
    match data {
        Data::Empty => ExcelValueKind::Empty,
        Data::String(_) => ExcelValueKind::String,
        Data::Int(_) => ExcelValueKind::Int,
        Data::Float(_) => ExcelValueKind::Float,
        Data::Bool(_) => ExcelValueKind::Bool,
        Data::DateTime(dt) => match dt.as_datetime() {
            Some(chrono_dt) => {
                if chrono_dt.time() == chrono::NaiveTime::MIN {
                    ExcelValueKind::Date
                } else {
                    ExcelValueKind::DateTime
                }
            }
            None => ExcelValueKind::Date,
        },
        Data::DateTimeIso(_) => ExcelValueKind::DateTimeIso,
        Data::DurationIso(_) => ExcelValueKind::DurationIso,
        Data::Error(_) => ExcelValueKind::Error,
    }
}

/// Render a `Data` cell to its string form for the audit trail. Empty cells
/// yield an empty string so downstream JSON stays consistent.
fn format_value(data: &Data) -> String {
    match data {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            // Avoid trailing ".0" for whole-number floats so cell "1" stays
            // identical whether stored as Int or Float; otherwise downstream
            // diff would flag a phantom type change.
            if f.fract() == 0.0 {
                format!("{}", *f as i64)
            } else {
                f.to_string()
            }
        }
        Data::Bool(b) => b.to_string(),
        Data::DateTime(dt) => format_datetime(dt),
        Data::DateTimeIso(s) => s.clone(),
        Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("{e:?}"),
    }
}

fn format_datetime(dt: &ExcelDateTime) -> String {
    match dt.as_datetime() {
        Some(chrono_dt) => {
            if chrono_dt.time() == chrono::NaiveTime::MIN {
                chrono_dt.date().format("%Y-%m-%d").to_string()
            } else {
                chrono_dt.format("%Y-%m-%d %H:%M:%S").to_string()
            }
        }
        None => dt.as_f64().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn col_to_letter_covers_single_and_double_letters() {
        assert_eq!(col_to_letter(0), "A");
        assert_eq!(col_to_letter(1), "B");
        assert_eq!(col_to_letter(25), "Z");
        assert_eq!(col_to_letter(26), "AA");
        assert_eq!(col_to_letter(27), "AB");
        assert_eq!(col_to_letter(701), "ZZ");
        assert_eq!(col_to_letter(702), "AAA");
    }

    #[test]
    fn classify_handles_all_data_variants() {
        assert_eq!(classify(&Data::Empty), ExcelValueKind::Empty);
        assert_eq!(
            classify(&Data::String("x".into())),
            ExcelValueKind::String
        );
        assert_eq!(classify(&Data::Int(1)), ExcelValueKind::Int);
        assert_eq!(classify(&Data::Float(1.5)), ExcelValueKind::Float);
        assert_eq!(classify(&Data::Bool(true)), ExcelValueKind::Bool);
        assert_eq!(
            classify(&Data::DateTimeIso("2024-01-01".into())),
            ExcelValueKind::DateTimeIso
        );
    }

    #[test]
    fn format_value_keeps_empty_as_empty_string() {
        assert_eq!(format_value(&Data::Empty), "");
        assert_eq!(format_value(&Data::String("CARBAPENEM".into())), "CARBAPENEM");
        assert_eq!(format_value(&Data::Int(0)), "0");
        assert_eq!(format_value(&Data::Float(0.0)), "0");
        assert_eq!(format_value(&Data::Bool(true)), "true");
    }

    #[test]
    fn merged_followers_skip_cells_below_top_left() {
        let regions = vec![
            Dimensions::new((0, 0), (1, 1)),
            Dimensions::new((2, 3), (2, 3)),
        ];
        let followers = collect_merged_followers(&regions);
        assert!(followers.contains(&(0, 1)));
        assert!(followers.contains(&(1, 0)));
        assert!(followers.contains(&(1, 1)));
        assert!(followers.contains(&(2, 3)) == false);
        assert!(!followers.contains(&(0, 0)));
    }
}