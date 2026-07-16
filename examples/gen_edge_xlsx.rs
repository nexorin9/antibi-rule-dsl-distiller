//! 一次性辅助：生成 `fixtures/edge/formula.xlsx`（T11 边界 fixture #3）。
//!
//! 内容：
//! * sheet `Rules` 包含常规规则行（保留为正常 predicate）
//! * 一段合并单元格 A1:C1（标记 merged=true）
//! * 一段 `=IF(...)` 公式（is_formula=true 触发 EXCEL_FORMULA unmapped）
//!
//! 运行方式：
//! ```text
//! cargo run --example gen_edge_xlsx
//! ```
//!
//! 一次性生成 xlsx 后该示例即完成使命，后续 task 不再调用。已生成的 xlsx
//! 直接 commit 到 git 仓库即可。

use std::path::PathBuf;

use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut wb = Workbook::new();
    let header_fmt = Format::new()
        .set_bold()
        .set_background_color("#D9E1F2")
        .set_align(FormatAlign::Center)
        .set_border(FormatBorder::Thin);

    // ---- sheet 1: Rules（常规 + 合并 + 公式） ----
    let sheet = wb.add_worksheet().set_name("Rules")?;

    sheet.write_string_with_format(0, 0, "drug_class", &header_fmt)?;
    sheet.write_string_with_format(0, 1, "doctor_level", &header_fmt)?;
    sheet.write_string_with_format(0, 2, "dose_mg", &header_fmt)?;
    sheet.write_string_with_format(0, 3, "route", &header_fmt)?;
    sheet.write_string_with_format(0, 4, "evidence", &header_fmt)?;

    // ---- 合并单元格 A2:C2（merged=true 触发 EXCEL_FORMULA？实际是合并触发
    //      EXCEL_FORMULA 的前提是合并单元格含表达式。这里用 A2 写字符串，
    //      B2/C2 写公式，公式触发 EXCEL_FORMULA unmapped） ----
    sheet.merge_range(
        1,
        0,
        1,
        2,
        "美罗培南特殊使用级",
        &Format::new().set_align(FormatAlign::Center),
    )?;

    // ---- R3：碳青霉烯（保留为正常 predicate） ----
    sheet.write_string(2, 0, "CARBAPENEM")?;
    sheet.write_string(2, 1, "副主任医师")?;
    sheet.write_number(2, 2, 1000.0)?;
    sheet.write_string(2, 3, "iv")?;
    sheet.write_string(2, 4, "guideline_v3")?;

    // ---- R4：糖肽类（保留为正常 predicate） ----
    sheet.write_string(3, 0, "GLYCOPEPTIDE")?;
    sheet.write_string(3, 1, "主任医师")?;
    sheet.write_number(3, 2, 500.0)?;
    sheet.write_string(3, 3, "iv")?;
    sheet.write_string(3, 4, "guideline_v3")?;

    // ---- R5：公式行（is_formula=true → EXCEL_FORMULA unmapped） ----
    sheet.write_string_with_format(4, 0, "POLYMYXIN", &header_fmt)?;
    sheet.write_formula(4, 1, "=IF(AND(C5>=1000,D5=\"iv\"),\"special\",\"normal\")")?;
    sheet.write_number(4, 2, 1500.0)?;
    sheet.write_string(4, 3, "iv")?;
    sheet.write_string(4, 4, "")?; // 空白 evidence 列 → EMPTY_PAYER_DOC unmapped

    // ---- sheet 2: Lookup（仅含字符串，避免误触发 EXCEL_FORMULA） ----
    let sheet2 = wb.add_worksheet().set_name("Lookup")?;
    sheet2.write_string(0, 0, "drug_class")?;
    sheet2.write_string(0, 1, "level")?;
    sheet2.write_string(1, 0, "OXAZOLIDINONE")?;
    sheet2.write_string(1, 1, "Attending")?;

    // 写入 fixtures/edge/formula.xlsx
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let out_path = manifest_dir.join("fixtures/edge/formula.xlsx");
    std::fs::create_dir_all(out_path.parent().unwrap())?;
    wb.save(&out_path)?;
    println!("已生成: {}", out_path.display());
    Ok(())
}