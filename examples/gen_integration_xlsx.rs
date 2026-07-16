//! 一次性辅助：生成 `fixtures/integration/excel_only/sample.xlsx` 与
//! `fixtures/integration/mixed/sample.xlsx`（T12 集成测试 fixture）。
//!
//! 内容：
//! * sheet `Rules` 包含常规规则行（CARBAPENEM / GLYCYLCYCLINE / POLYMYXIN 等）
//! * 一段合并单元格（merged=true）
//! * 不含公式（避免触发 EXCEL_FORMULA unmapped；这是 T11 / T12 边界差异的关键）
//!
//! 运行方式：
//! ```text
//! cargo run --example gen_integration_xlsx
//! ```
//!
//! 一次性生成 xlsx 后该示例即完成使命。

use std::path::PathBuf;

use rust_xlsxwriter::{Format, FormatAlign, Workbook};

fn write_rules_sheet(sheet: &mut rust_xlsxwriter::Worksheet) -> Result<(), Box<dyn std::error::Error>> {
    let header_fmt = Format::new()
        .set_bold()
        .set_background_color("#D9E1F2")
        .set_align(FormatAlign::Center);

    sheet.write_string_with_format(0, 0, "drug_class", &header_fmt)?;
    sheet.write_string_with_format(0, 1, "doctor_level", &header_fmt)?;
    sheet.write_string_with_format(0, 2, "dose_mg", &header_fmt)?;
    sheet.write_string_with_format(0, 3, "route", &header_fmt)?;
    sheet.write_string_with_format(0, 4, "evidence", &header_fmt)?;

    // 合并 A2:C2（merged=true；纯字符串，避免 EXCEL_FORMULA 触发）
    let merge_fmt = Format::new().set_align(FormatAlign::Center);
    sheet.merge_range(1, 0, 1, 2, "美罗培南特殊使用级", &merge_fmt)?;

    sheet.write_string(2, 0, "CARBAPENEM")?;
    sheet.write_string(2, 1, "副主任医师")?;
    sheet.write_number(2, 2, 1000.0)?;
    sheet.write_string(2, 3, "iv")?;
    sheet.write_string(2, 4, "guideline_v3")?;

    sheet.write_string(3, 0, "GLYCYLCYCLINE")?;
    sheet.write_string(3, 1, "主任医师")?;
    sheet.write_number(3, 2, 500.0)?;
    sheet.write_string(3, 3, "iv")?;
    sheet.write_string(3, 4, "guideline_v3")?;

    sheet.write_string(4, 0, "GLYCOPEPTIDE")?;
    sheet.write_string(4, 1, "副主任医师")?;
    sheet.write_number(4, 2, 800.0)?;
    sheet.write_string(4, 3, "iv")?;
    sheet.write_string(4, 4, "guideline_v3")?;

    sheet.write_string(5, 0, "POLYMYXIN")?;
    sheet.write_string(5, 1, "主任医师")?;
    sheet.write_number(5, 2, 1500.0)?;
    sheet.write_string(5, 3, "iv")?;
    sheet.write_string(5, 4, "guideline_v3")?;

    sheet.write_string(6, 0, "OXAZOLIDINONE")?;
    sheet.write_string(6, 1, "副主任医师")?;
    sheet.write_number(6, 2, 600.0)?;
    sheet.write_string(6, 3, "po")?;
    sheet.write_string(6, 4, "guideline_v3")?;

    sheet.write_string(7, 0, "CEPHALOSPORIN_4TH")?;
    sheet.write_string(7, 1, "Attending")?;
    sheet.write_number(7, 2, 1000.0)?;
    sheet.write_string(7, 3, "iv")?;
    sheet.write_string(7, 4, "guideline_v3")?;

    sheet.write_string(8, 0, "QUINOLONE")?;
    sheet.write_string(8, 1, "Attending")?;
    sheet.write_number(8, 2, 400.0)?;
    sheet.write_string(8, 3, "po")?;
    sheet.write_string(8, 4, "guideline_v3")?;

    sheet.write_string(9, 0, "LIPOPEPTIDE")?;
    sheet.write_string(9, 1, "Chief")?;
    sheet.write_number(9, 2, 350.0)?;
    sheet.write_string(9, 3, "iv")?;
    sheet.write_string(9, 4, "guideline_v3")?;

    sheet.write_string(10, 0, "CEPHALOSPORIN_3RD")?;
    sheet.write_string(10, 1, "Resident")?;
    sheet.write_number(10, 2, 1000.0)?;
    sheet.write_string(10, 3, "iv")?;
    sheet.write_string(10, 4, "guideline_v3")?;

    Ok(())
}

fn generate(
    manifest_dir: &PathBuf,
    rel_path: &str,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet().set_name("Rules")?;
    write_rules_sheet(sheet)?;
    let out_path = manifest_dir.join(rel_path);
    std::fs::create_dir_all(out_path.parent().unwrap())?;
    wb.save(&out_path)?;
    Ok(out_path)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let excel_only = generate(
        &manifest_dir,
        "fixtures/integration/excel_only/sample.xlsx",
    )?;
    println!("已生成: {}", excel_only.display());

    let mixed = generate(&manifest_dir, "fixtures/integration/mixed/sample.xlsx")?;
    println!("已生成: {}", mixed.display());

    Ok(())
}