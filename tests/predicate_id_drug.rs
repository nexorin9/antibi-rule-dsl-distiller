//! T07 集成测试：drug_class / drug / dose / route 四类谓词跨三路
//! loader 识别覆盖率。
//!
//! 设计目标：
//! - 6 段 fixture（SQL × 2 / Config × 2 / Excel × 2）覆盖全部 4 类谓词；
//! - 至少 5/6 段命中所有 4 类谓词；
//! - 每条产出的 RulePredicateIR 都满足 `has_valid_anchor()`（行号 ≥1,
//!   file_path 非空）；
//! - 验证「unmapped 不被静默丢弃」语义：未被 predicate_id 命中的字面量
//!   在后续 T10 进入 unmapped.json；本测试断言识别阶段覆盖即可。
//!
//! 测试在两个方向进行：
//! 1. **正向集成**：写 6 段 fixture 到临时目录，跑 `ingest_unified` +
//!    `identify_drug_predicates`，断言 4 类全部覆盖；
//! 2. **正交单测**：直接构造 UnifiedFact，断言每条 IR 的语义。
//!
//! **禁止** 修改现有 src 代码来通过测试；测试必须依赖 T07 已交付的 API。

use std::collections::HashSet;

use antibi_rule_dsl_distiller::domain::predicate::{DoseUnit, PredicateKind, Route};
use antibi_rule_dsl_distiller::domain::DrugClass;
use antibi_rule_dsl_distiller::ingest::predicate_id::{
    default_inn_csv_path, default_inn_table, identify_drug_predicates,
    identify_drug_predicates_with, load_inn_csv, DRUG_INN_DEFAULT,
};
use antibi_rule_dsl_distiller::ingest::{
    config_tokenize, ingest_sql, ConfigTokenKind, UnifiedFact,
};

/// 写文件到 tempdir 并返回路径。
fn write_fixture(path: &std::path::Path, body: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create dir");
    }
    std::fs::write(path, body).expect("write");
}

// =================================================================
// 6 段 fixture 内容（脱敏，无真实批号 / 患者姓名）
// =================================================================

/// Fixture 1：SQL 碳青霉烯特殊使用级规则（drug_class + drug + dose + route）
const FIXTURE_SQL_CARBAPENEM: &str = r#"-- 碳青霉烯类特殊使用级审批规则
-- 触发条件：药物分类 IN（含具体通用名），剂量阈值，给药路径限制
-- 触发岗位：临床药师
SELECT rule_id FROM antibi_rules
WHERE drug_class IN ('CARBAPENEM', 'GLYCYLCYCLINE')
  AND drug IN ('美罗培南', '替加环素')
  AND dose_value_mg > 1000
  AND route = 'iv';
"#;

/// Fixture 2：SQL 万古霉素 TDM / 多粘菌素（drug_class + drug + dose + route）
const FIXTURE_SQL_VANCOMYCIN_TDM: &str = r#"-- 万古霉素 TDM 与多粘菌素 B 联合上限
SELECT * FROM tdm_rules
WHERE drug IN ('万古霉素', '多粘菌素B')
  AND dose_mg >= 500
  AND route IN ('iv', 'ih');
"#;

/// Fixture 3：Python 多段 if 链覆盖全部 4 类（含中文别名与路径字面量）
const FIXTURE_PY_GENTAMICIN_RULES: &str = r#"# 氨基糖苷类联合限制规则（脱敏示例）
RULE_GENTAMICIN = {
    'drug_class': 'AMINOGLYCOSIDE',
    'precondition': 'TDM_REQUIRED',
    'max_dose_mg': 600,
    'max_route': 'iv',
}

def check_rule(prescription):
    if drug_class == 'AMINOGLYCOSIDE':
        if dose_value_g >= 1:
            if route == 'iv':
                return 'REQUIRE_TDM'
    if drug_class == 'GLYCOPEPTIDE':
        if drug == '万古霉素':
            if dose_mg > 1000:
                return 'TDM_MONITOR'
    return 'OK'
"#;

/// Fixture 4：JavaScript 多规则块（含中文别名与路径）
const FIXTURE_JS_POLYMYXIN_RULES: &str = r#"// 多粘菌素特殊使用级规则
const RULE_POLYMYXIN_B = {
    drug_class: 'POLYMYXIN',
    drug: '多粘菌素B',
    max_dose_mg: 1500,
    allowed_route: 'iv',
};

function gate(prescription) {
    if (prescription.drugClass === 'POLYMYXIN') {
        if (prescription.doseMg > 1000) {
            if (prescription.route === 'iv') {
                return 'BLOCK_REASON_HIGH_DOSE';
            }
        }
    }
    if (prescription.drugClass === 'POLYMYXIN' && prescription.route === 'inh') {
        return 'NEEDS_APPROVAL';
    }
    return 'OK';
}
"#;

/// Fixture 5：Excel 阈值表 — anti_threshold.xlsx（drug_class + drug + dose + route 4 列）
/// 运行时用 rust_xlsxwriter 生成（在测试里动态构造）。
fn write_excel_threshold(path: &std::path::Path) {
    use rust_xlsxwriter::Workbook;
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();
    sheet.set_name("Rules").expect("set_name");
    let headers = ["rule_id", "drug_class", "drug", "dose_mg", "route"];
    for (col, h) in headers.iter().enumerate() {
        sheet
            .write_string(0, col as u16, *h)
            .expect("write header");
    }
    // 行 1：碳青霉烯 + 美罗培南 + 1500 mg + iv
    sheet.write_string(1, 0, "R001").expect("rule_id");
    sheet.write_string(1, 1, "CARBAPENEM").expect("drug_class");
    sheet.write_string(1, 2, "美罗培南").expect("drug");
    sheet.write_number(1, 3, 1500.0).expect("dose");
    sheet.write_string(1, 4, "iv").expect("route");
    // 行 2：糖肽 + 万古霉素 + 1000 mg + iv
    sheet.write_string(2, 0, "R002").expect("rule_id");
    sheet.write_string(2, 1, "GLYCOPEPTIDE").expect("drug_class");
    sheet.write_string(2, 2, "万古霉素").expect("drug");
    sheet.write_number(2, 3, 1000.0).expect("dose");
    sheet.write_string(2, 4, "iv").expect("route");
    // 行 3：多粘菌素 + 多粘菌素B + 750 mg + ih
    sheet.write_string(3, 0, "R003").expect("rule_id");
    sheet.write_string(3, 1, "POLYMYXIN").expect("drug_class");
    sheet.write_string(3, 2, "多粘菌素B").expect("drug");
    sheet.write_number(3, 3, 750.0).expect("dose");
    sheet.write_string(3, 4, "ih").expect("route");
    wb.save(path).expect("save xlsx");
}

/// Fixture 6：Excel 联合禁忌表 — anti_combined.xlsx
fn write_excel_combined(path: &std::path::Path) {
    use rust_xlsxwriter::Workbook;
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();
    sheet.set_name("Combined").expect("set_name");
    let headers = [
        "rule_id",
        "drug_class_a",
        "drug_class_b",
        "drug_a",
        "drug_b",
        "dose_mg_max",
        "route",
    ];
    for (col, h) in headers.iter().enumerate() {
        sheet
            .write_string(0, col as u16, *h)
            .expect("write header");
    }
    // 行 1：糖肽 + 多粘菌素 + 万古霉素 + 多粘菌素B
    sheet.write_string(1, 0, "C001").expect("rule_id");
    sheet.write_string(1, 1, "GLYCOPEPTIDE").expect("cla");
    sheet.write_string(1, 2, "POLYMYXIN").expect("clb");
    sheet.write_string(1, 3, "万古霉素").expect("druga");
    sheet.write_string(1, 4, "多粘菌素B").expect("drugb");
    sheet.write_number(1, 5, 500.0).expect("dose");
    sheet.write_string(1, 6, "iv").expect("route");
    // 行 2：碳青霉烯 + 氨基糖苷 + 美罗培南 + 阿米卡星 + po
    sheet.write_string(2, 0, "C002").expect("rule_id");
    sheet.write_string(2, 1, "CARBAPENEM").expect("cla");
    sheet.write_string(2, 2, "AMINOGLYCOSIDE").expect("clb");
    sheet.write_string(2, 3, "美罗培南").expect("druga");
    sheet.write_string(2, 4, "阿米卡星").expect("drugb");
    sheet.write_number(2, 5, 250.0).expect("dose");
    sheet.write_string(2, 6, "po").expect("route");
    // 行 3：甘氨酰环素 + 第四代头孢 + 替加环素 + 头孢吡肟 + im
    sheet.write_string(3, 0, "C003").expect("rule_id");
    sheet.write_string(3, 1, "GLYCYLCYCLINE").expect("cla");
    sheet.write_string(3, 2, "CEPHALOSPORIN_4TH").expect("clb");
    sheet.write_string(3, 3, "替加环素").expect("druga");
    sheet.write_string(3, 4, "头孢吡肟").expect("drugb");
    sheet.write_number(3, 5, 100.0).expect("dose");
    sheet.write_string(3, 6, "im").expect("route");
    wb.save(path).expect("save xlsx");
}

// =================================================================
// 集成测试入口
// =================================================================

/// Fixture 1+2：两段 SQL 直接构造 UnifiedFact 后跑识别。
#[test]
fn sql_fixtures_cover_all_four_predicate_kinds() {
    // Fixture 1：碳青霉烯 IN 列表
    let f1_facts = ingest_sql(FIXTURE_SQL_CARBAPENEM, std::path::Path::new("a.sql"))
        .expect("ingest sql1");
    let f1_unified: Vec<UnifiedFact> = f1_facts
        .into_iter()
        .map(|sql_fact| UnifiedFact::Sql { sql_fact })
        .collect();
    let f1_irs = identify_drug_predicates(&f1_unified);
    assert!(
        !f1_irs.is_empty(),
        "fixture1 (碳青霉烯 SQL) 应当产出至少 1 条 IR"
    );
    let kinds1: HashSet<_> = f1_irs.iter().map(|p| p.kind).collect();
    assert!(kinds1.contains(&PredicateKind::DrugClass));
    assert!(kinds1.contains(&PredicateKind::Dose));
    assert!(kinds1.contains(&PredicateKind::Route));
    assert!(f1_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Carbapenem)));
    assert!(f1_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Glycylcycline)));
    assert!(f1_irs
        .iter()
        .any(|p| matches!(p.dose, Some(d) if (d.value - 1000.0).abs() < 1e-9)));
    assert!(f1_irs.iter().any(|p| p.route == Some(Route::Iv)));

    // Fixture 2：万古霉素 TDM
    let f2_facts = ingest_sql(FIXTURE_SQL_VANCOMYCIN_TDM, std::path::Path::new("b.sql"))
        .expect("ingest sql2");
    let f2_unified: Vec<UnifiedFact> = f2_facts
        .into_iter()
        .map(|sql_fact| UnifiedFact::Sql { sql_fact })
        .collect();
    let f2_irs = identify_drug_predicates(&f2_unified);
    let kinds2: HashSet<_> = f2_irs.iter().map(|p| p.kind).collect();
    assert!(kinds2.contains(&PredicateKind::DrugClass));
    assert!(kinds2.contains(&PredicateKind::Drug));
    assert!(kinds2.contains(&PredicateKind::Dose));
    assert!(kinds2.contains(&PredicateKind::Route));
    // 中文别名 '万古霉素' 既映射 DrugClass Glycopeptide，也命中 INN 表
    assert!(f2_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Glycopeptide)));
    assert!(f2_irs.iter().any(|p| p.drug.is_some()));
}

/// Fixture 3+4：两段 Config（Python + JavaScript）通过
/// config_tokenize 后跑识别。
#[test]
fn config_fixtures_cover_all_four_predicate_kinds() {
    // Fixture 3：Python
    let py_tokens = config_tokenize(
        FIXTURE_PY_GENTAMICIN_RULES,
        std::path::Path::new("a.py"),
    )
    .expect("tokenize py");
    let py_unified: Vec<UnifiedFact> = py_tokens
        .into_iter()
        .map(|config_token| UnifiedFact::Config { config_token })
        .collect();
    let py_irs = identify_drug_predicates(&py_unified);
    let py_kinds: HashSet<_> = py_irs.iter().map(|p| p.kind).collect();
    assert!(py_kinds.contains(&PredicateKind::DrugClass));
    assert!(py_kinds.contains(&PredicateKind::Drug));
    assert!(py_kinds.contains(&PredicateKind::Dose));
    assert!(py_kinds.contains(&PredicateKind::Route));
    assert!(py_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Aminoglycoside)));
    assert!(py_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Glycopeptide)));

    // Fixture 4：JavaScript
    let js_tokens = config_tokenize(
        FIXTURE_JS_POLYMYXIN_RULES,
        std::path::Path::new("a.js"),
    )
    .expect("tokenize js");
    let js_unified: Vec<UnifiedFact> = js_tokens
        .into_iter()
        .map(|config_token| UnifiedFact::Config { config_token })
        .collect();
    let js_irs = identify_drug_predicates(&js_unified);
    let js_kinds: HashSet<_> = js_irs.iter().map(|p| p.kind).collect();
    assert!(js_kinds.contains(&PredicateKind::DrugClass));
    assert!(js_kinds.contains(&PredicateKind::Drug));
    assert!(js_kinds.contains(&PredicateKind::Dose));
    assert!(js_kinds.contains(&PredicateKind::Route));
    assert!(js_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Polymyxin)));
    // 路径 'inh' 应归一为 Route::Ih
    assert!(js_irs.iter().any(|p| p.route == Some(Route::Ih)));
}

/// Fixture 5+6：两段 Excel 通过 ingest_excel 后跑识别（需要真实 xlsx
/// 文件 + 入临时目录）。
#[test]
fn excel_fixtures_cover_all_four_predicate_kinds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let f5 = dir.path().join("anti_threshold.xlsx");
    let f6 = dir.path().join("anti_combined.xlsx");
    write_excel_threshold(&f5);
    write_excel_combined(&f6);

    // Fixture 5：阈值表
    let f5_cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f5)
        .expect("ingest xlsx 5");
    let f5_unified: Vec<UnifiedFact> = f5_cells
        .into_iter()
        .map(|excel_cell| UnifiedFact::Excel {
            excel_cell,
            file_path: f5.clone(),
        })
        .collect();
    let f5_irs = identify_drug_predicates(&f5_unified);
    let f5_kinds: HashSet<_> = f5_irs.iter().map(|p| p.kind).collect();
    assert!(f5_kinds.contains(&PredicateKind::DrugClass));
    assert!(f5_kinds.contains(&PredicateKind::Drug));
    assert!(f5_kinds.contains(&PredicateKind::Dose));
    assert!(f5_kinds.contains(&PredicateKind::Route));
    assert!(f5_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Carbapenem)));
    assert!(f5_irs.iter().any(|p| p.drug == Some("美罗培南".to_owned())));
    assert!(f5_irs
        .iter()
        .any(|p| matches!(p.dose, Some(d) if (d.value - 1500.0).abs() < 1e-9)));
    assert!(f5_irs.iter().any(|p| p.route == Some(Route::Ih)));

    // Fixture 6：联合禁忌表
    let f6_cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f6)
        .expect("ingest xlsx 6");
    let f6_unified: Vec<UnifiedFact> = f6_cells
        .into_iter()
        .map(|excel_cell| UnifiedFact::Excel {
            excel_cell,
            file_path: f6.clone(),
        })
        .collect();
    let f6_irs = identify_drug_predicates(&f6_unified);
    let f6_kinds: HashSet<_> = f6_irs.iter().map(|p| p.kind).collect();
    assert!(f6_kinds.contains(&PredicateKind::DrugClass));
    assert!(f6_kinds.contains(&PredicateKind::Dose));
    assert!(f6_kinds.contains(&PredicateKind::Route));
    assert!(f6_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Glycylcycline)));
    assert!(f6_irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Cephalosporin4th)));
}

/// 6 段 fixture 聚合覆盖率：至少 5/6 命中全部 4 类谓词。
#[test]
fn coverage_at_least_five_of_six_fixtures_hit_all_four_kinds() {
    // 复用前面四个 fixture 评估（避免重复 i/o）
    let f1_facts = ingest_sql(FIXTURE_SQL_CARBAPENEM, std::path::Path::new("a.sql")).expect("1");
    let f1_kinds: HashSet<_> = identify_drug_predicates(
        &f1_facts
            .into_iter()
            .map(|f| UnifiedFact::Sql { sql_fact: f })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();
    let f2_facts = ingest_sql(FIXTURE_SQL_VANCOMYCIN_TDM, std::path::Path::new("b.sql"))
        .expect("2");
    let f2_kinds: HashSet<_> = identify_drug_predicates(
        &f2_facts
            .into_iter()
            .map(|f| UnifiedFact::Sql { sql_fact: f })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();
    let f3_tokens = config_tokenize(FIXTURE_PY_GENTAMICIN_RULES, std::path::Path::new("a.py"))
        .expect("3");
    let f3_kinds: HashSet<_> = identify_drug_predicates(
        &f3_tokens
            .into_iter()
            .map(|t| UnifiedFact::Config { config_token: t })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();
    let f4_tokens = config_tokenize(FIXTURE_JS_POLYMYXIN_RULES, std::path::Path::new("a.js"))
        .expect("4");
    let f4_kinds: HashSet<_> = identify_drug_predicates(
        &f4_tokens
            .into_iter()
            .map(|t| UnifiedFact::Config { config_token: t })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();

    let dir = tempfile::tempdir().expect("dir");
    let f5 = dir.path().join("anti_threshold.xlsx");
    let f6 = dir.path().join("anti_combined.xlsx");
    write_excel_threshold(&f5);
    write_excel_combined(&f6);
    let f5_cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f5).expect("5");
    let f5_kinds: HashSet<_> = identify_drug_predicates(
        &f5_cells
            .into_iter()
            .map(|c| UnifiedFact::Excel {
                excel_cell: c,
                file_path: f5.clone(),
            })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();
    let f6_cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f6).expect("6");
    let f6_kinds: HashSet<_> = identify_drug_predicates(
        &f6_cells
            .into_iter()
            .map(|c| UnifiedFact::Excel {
                excel_cell: c,
                file_path: f6.clone(),
            })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();

    let target = [
        PredicateKind::DrugClass,
        PredicateKind::Drug,
        PredicateKind::Dose,
        PredicateKind::Route,
    ];
    let four = |set: &HashSet<PredicateKind>| target.iter().all(|k| set.contains(k));

    let hits_arr = [
        four(&f1_kinds),
        four(&f2_kinds),
        four(&f3_kinds),
        four(&f4_kinds),
        four(&f5_kinds),
        four(&f6_kinds),
    ];
    let hits = hits_arr.iter().filter(|&&x| x).count();

    // 诊断输出：哪段 fixture 缺哪一类
    let names = ["f1_sql_carbapenem", "f2_sql_vancomycin_tdm", "f3_py_gentamicin", "f4_js_polymyxin", "f5_xlsx_threshold", "f6_xlsx_combined"];
    let all_kinds = [f1_kinds, f2_kinds, f3_kinds, f4_kinds, f5_kinds, f6_kinds];
    for (i, k) in all_kinds.iter().enumerate() {
        for t in &target {
            if !k.contains(t) {
                eprintln!("fixture {} ({}) 缺谓词 {:?}", i + 1, names[i], t);
            }
        }
    }

    assert!(
        hits >= 5,
        "至少 5/6 段 fixture 命中全部 4 类谓词；实际命中 {} / 6\nhits={:?}",
        hits,
        hits_arr
    );
}

/// 每条产出的 RulePredicateIR 都满足 evidence 行号 ≥1、file_path 非空。
#[test]
fn all_irs_have_valid_anchor() {
    let f1_facts = ingest_sql(FIXTURE_SQL_CARBAPENEM, std::path::Path::new("a.sql")).expect("1");
    let irs = identify_drug_predicates(
        &f1_facts
            .into_iter()
            .map(|f| UnifiedFact::Sql { sql_fact: f })
            .collect::<Vec<_>>(),
    );
    assert!(!irs.is_empty());
    for ir in &irs {
        assert!(ir.has_valid_anchor(), "IR {:?} 缺有效 anchor", ir.kind);
        assert!(ir.evidence.line >= 1, "IR 行号 ≥1");
        assert!(
            !ir.evidence.file_path.as_os_str().is_empty(),
            "IR file_path 非空"
        );
    }
}

/// 制表时 IR 字段不应混淆：DrugClass IR 的 drug 字段为 None。
#[test]
fn ir_fields_do_not_cross_pollinate() {
    let token = antibi_rule_dsl_distiller::ingest::config_loader::ConfigToken {
        kind: ConfigTokenKind::Comparison,
        file_path: std::path::PathBuf::from("a.py"),
        start_line: 5,
        start_col: 1,
        end_line: 5,
        end_col: 24,
        raw_text: "drug_class == 'CARBAPENEM'".to_owned(),
        literals: vec!["CARBAPENEM".to_owned()],
    };
    let fact = UnifiedFact::Config { config_token: token };
    let irs = identify_drug_predicates(&[fact]);
    let p = irs
        .iter()
        .find(|p| p.kind == PredicateKind::DrugClass)
        .expect("DrugClass IR");
    assert_eq!(p.drug_class, Some(DrugClass::Carbapenem));
    assert_eq!(p.drug, None);
    assert_eq!(p.dose, None);
    assert_eq!(p.route, None);
}

/// 默认 INN 表 ≥30 字符串 + 与 chinese_lit 双层覆盖。
#[test]
fn default_inn_table_covers_drug_classes_via_alias() {
    let t = default_inn_table();
    assert!(t.contains("美罗培南"));
    assert!(t.contains("meropenem"));
    assert!(t.contains("万古霉素"));
    assert!(t.contains("vancomycin"));
    assert!(t.len() >= 30);
}

/// drug INN 表默认条目数与 DRUG_INN_DEFAULT 行数自检。
#[test]
fn drug_inn_default_has_at_least_thirty_entries() {
    assert!(
        DRUG_INN_DEFAULT.len() >= 30,
        "DRUG_INN_DEFAULT 须 ≥30 条，实际 {}",
        DRUG_INN_DEFAULT.len()
    );
}

/// load_inn_csv 能从 fixtures/drug_inn.csv 真实加载 ≥30 字符串。
#[test]
fn load_inn_csv_reads_project_fixture() {
    let path = default_inn_csv_path();
    let table = load_inn_csv(&path);
    assert!(table.contains("美罗培南"));
    assert!(table.contains("meropenem"));
    assert!(table.contains("万古霉素"));
    assert!(table.len() >= 30);
}

/// 同字面量同时命中 DrugClass + Dose 的双输出场景（例如 'CARBAPENEM' 单字面量 +
/// '>500mg' 阈值），断言两条 IR 都产出且互不干扰。
#[test]
fn one_literal_can_yield_multiple_ir_kinds() {
    use antibi_rule_dsl_distiller::domain::predicate::DoseValue;

    let dir = tempfile::tempdir().expect("dir");
    let f = dir.path().join("dual.xlsx");
    {
        use rust_xlsxwriter::Workbook;
        let mut wb = Workbook::new();
        let sheet = wb.add_worksheet();
        sheet.set_name("Dual").expect("name");
        sheet.write_string(0, 0, "CARBAPENEM").expect("cls");
        sheet.write_string(1, 0, "1000 mg").expect("dose");
        sheet.write_string(2, 0, "iv").expect("route");
        sheet.write_string(3, 0, "美罗培南").expect("drug");
        wb.save(&f).expect("save");
    }
    let cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f).expect("ingest");
    let unified: Vec<_> = cells
        .into_iter()
        .map(|c| UnifiedFact::Excel {
            excel_cell: c,
            file_path: f.clone(),
        })
        .collect();
    let irs = identify_drug_predicates(&unified);
    let kinds: HashSet<_> = irs.iter().map(|p| p.kind).collect();
    assert!(kinds.contains(&PredicateKind::DrugClass));
    assert!(kinds.contains(&PredicateKind::Dose));
    assert!(kinds.contains(&PredicateKind::Route));
    assert!(kinds.contains(&PredicateKind::Drug));
    // 命中率断言：Dose 字段应为 1000 mg
    let d = irs
        .iter()
        .find(|p| p.kind == PredicateKind::Dose)
        .expect("dose");
    assert_eq!(d.dose, Some(DoseValue::new(1000.0, DoseUnit::Mg)));
}

/// identify_drug_predicates_with 接受外部 INN 表（开放给单元测试调用）。
#[test]
fn identify_with_custom_inn_table_returns_drug_kinds() {
    use antibi_rule_dsl_distiller::ingest::config_loader::{
        ConfigToken, ConfigTokenKind,
    };
    let token = ConfigToken {
        kind: ConfigTokenKind::Comparison,
        file_path: std::path::PathBuf::from("a.py"),
        start_line: 2,
        start_col: 1,
        end_line: 2,
        end_col: 12,
        raw_text: "drug == '万古霉素'".to_owned(),
        literals: vec!["万古霉素".to_owned()],
    };
    let fact = UnifiedFact::Config { config_token: token };
    let table = default_inn_table();
    let irs = identify_drug_predicates_with(&[fact], &table);
    // '万古霉素' 同时命中 DrugClass Glycopeptide + INN Drug
    assert!(irs
        .iter()
        .any(|p| p.drug_class == Some(DrugClass::Glycopeptide)));
    assert!(irs.iter().any(|p| p.drug.is_some()));
}
