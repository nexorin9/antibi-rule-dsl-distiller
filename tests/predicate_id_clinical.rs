//! T08 集成测试：doctor_level / microbiology / time_window 三类临床谓词
//! 跨三路 loader 识别覆盖率。
//!
//! 设计目标：
//! - 6 段 fixture（SQL × 2 / Config × 2 / Excel × 2）覆盖 3 类临床谓词；
//! - 断言 doctor_level / microbiology / time_window 三类各至少 1 例命中；
//! - 每条产出的 RulePredicateIR 都满足 `has_valid_anchor()`（行号 ≥1,
//!   file_path 非空）；
//! - 验证 `identify_all_predicates` 串联 T07+T08 后 ≥5/7 类命中即视为
//!   识别成功。
//!
//! 测试在两个方向进行：
//! 1. **正向集成**：写 6 段 fixture 到临时目录，跑 `ingest_unified` +
//!    `identify_clinical_predicates`，断言 3 类全部覆盖；
//! 2. **正交单测**：直接构造 UnifiedFact，断言每条 IR 的语义。

use std::collections::HashSet;

use antibi_rule_dsl_distiller::domain::predicate::{PredicateKind, RulePredicateIR};
use antibi_rule_dsl_distiller::domain::{DoctorLevel, MicroStatus, TimeWindow};
use antibi_rule_dsl_distiller::ingest::predicate_id::{
    identify_all_predicates, identify_clinical_predicates,
};
use antibi_rule_dsl_distiller::ingest::{
    config_tokenize, ingest_sql, ConfigToken, ConfigTokenKind, UnifiedFact,
};

// =================================================================
// 6 段 fixture 内容（脱敏，无真实批号 / 患者姓名）
// =================================================================

/// Fixture 1：SQL 碳青霉烯 + 副主任医师 + 微生物送检 + 3 天时间窗
const FIXTURE_SQL_CARBAPENEM_LEVEL: &str = r#"-- 碳青霉烯类特殊使用级审批规则（脱敏示例）
-- 触发条件：药物分类 + 副主任医师审批 + 微生物送检 + 3 天内
SELECT rule_id FROM antibi_rules
WHERE drug_class IN ('CARBAPENEM', 'GLYCYLCYCLINE')
  AND doctor_level >= '副主任医师'
  AND micro_submitted = TRUE
  AND DATEDIFF(day, micro_collect_time, order_time) <= 3;
"#;

/// Fixture 2：SQL 万古霉素 + 主任医师 + 已送检 + 7 天 TDM 监测
const FIXTURE_SQL_VANCOMYCIN_TDM: &str = r#"-- 万古霉素 TDM 与主任医师审批规则（脱敏示例）
SELECT * FROM tdm_rules
WHERE drug IN ('万古霉素', '替考拉宁')
  AND doctor_level >= '主任医师'
  AND micro_result_within_7d = TRUE
  AND DATEDIFF('day', tdm_time, order_time) <= 7;
"#;

/// Fixture 3：Python 多段 if 链覆盖 doctor / micro / time 三类
const FIXTURE_PY_GENTAMICIN_CLINICAL: &str = r#"# 氨基糖苷类联合限制规则（脱敏示例，含临床谓词）
RULE_GENTAMICIN = {
    'drug_class': 'AMINOGLYCOSIDE',
    'precondition': 'TDM_REQUIRED',
    'max_dose_mg': 600,
    'max_route': 'iv',
    'doctor_level': '副主任医师',
    'micro_pre_submit': True,
    'within_days': 5,
}

def check_rule(prescription):
    if drug_class == 'AMINOGLYCOSIDE':
        if doctor_level == '副主任医师':
            if micro_submitted == True:
                if within_days(7):
                    return 'REQUIRE_TDM'
    return 'OK'
"#;

/// Fixture 4：JavaScript 多规则块（含临床谓词与中文别名）
const FIXTURE_JS_POLYMYXIN_CLINICAL: &str = r#"// 多粘菌素特殊使用级规则（脱敏示例）
const RULE_POLYMYXIN_B = {
    drug_class: 'POLYMYXIN',
    doctorLevel: '主任医师',
    microPreSubmit: '微生物送检前置',
    within_3_days: true,
};

function gate(prescription) {
    if (prescription.drugClass === 'POLYMYXIN') {
        if (prescription.doctorLevel === 'Attending') {
            if (prescription.microSub === '已送检') {
                if (within_days(3)) {
                    return 'BLOCK_REASON_HIGH_DOSE';
                }
            }
        }
    }
    return 'OK';
}
"#;

/// Fixture 5：Excel 阈值表 — anti_clinical_threshold.xlsx
/// （含 doctor_level / micro / time_window 三列）
fn write_excel_clinical(path: &std::path::Path) {
    use rust_xlsxwriter::Workbook;
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();
    sheet.set_name("Clinical").expect("set_name");
    let headers = [
        "rule_id",
        "drug_class",
        "doctor_level",
        "precondition",
        "within_days",
    ];
    for (col, h) in headers.iter().enumerate() {
        sheet
            .write_string(0, col as u16, *h)
            .expect("write header");
    }
    // 行 1：碳青霉烯 + 副主任医师 + 微生物送检前置 + 3 天
    sheet.write_string(1, 0, "R001").expect("rule_id");
    sheet.write_string(1, 1, "CARBAPENEM").expect("drug_class");
    sheet.write_string(1, 2, "副主任医师").expect("doctor_level");
    sheet.write_string(1, 3, "微生物送检前置").expect("precondition");
    sheet.write_number(1, 4, 3.0).expect("within_days");
    // 行 2：糖肽 + 主任医师 + 已送检 + 7 天
    sheet.write_string(2, 0, "R002").expect("rule_id");
    sheet.write_string(2, 1, "GLYCOPEPTIDE").expect("drug_class");
    sheet.write_string(2, 2, "主任医师").expect("doctor_level");
    sheet.write_string(2, 3, "MICRO_PRE_SUBMIT").expect("precondition");
    sheet.write_number(2, 4, 7.0).expect("within_days");
    // 行 3：多粘菌素 + Attending + 未送检 + 14 天
    sheet.write_string(3, 0, "R003").expect("rule_id");
    sheet.write_string(3, 1, "POLYMYXIN").expect("drug_class");
    sheet.write_string(3, 2, "Attending").expect("doctor_level");
    sheet.write_string(3, 3, "no_pre_submit").expect("precondition");
    sheet.write_number(3, 4, 14.0).expect("within_days");
    wb.save(path).expect("save xlsx");
}

/// Fixture 6：Excel 联合临床表 — anti_clinical_combined.xlsx
fn write_excel_clinical_combined(path: &std::path::Path) {
    use rust_xlsxwriter::Workbook;
    let mut wb = Workbook::new();
    let sheet = wb.add_worksheet();
    sheet.set_name("Combined").expect("set_name");
    let headers = ["rule_id", "doctor_level", "precondition", "within_days"];
    for (col, h) in headers.iter().enumerate() {
        sheet
            .write_string(0, col as u16, *h)
            .expect("write header");
    }
    // 行 1：Chief + micro_submitted + 5 天
    sheet.write_string(1, 0, "C001").expect("rule_id");
    sheet.write_string(1, 1, "Chief").expect("doctor_level");
    sheet.write_string(1, 2, "micro_submitted").expect("precondition");
    sheet.write_number(1, 3, 5.0).expect("within_days");
    // 行 2：住院医师 + 已送检 + 1 天
    sheet.write_string(2, 0, "C002").expect("rule_id");
    sheet.write_string(2, 1, "住院医师").expect("doctor_level");
    sheet.write_string(2, 2, "已送检").expect("precondition");
    sheet.write_number(2, 3, 1.0).expect("within_days");
    wb.save(path).expect("save xlsx");
}

// =================================================================
// 集成测试入口
// =================================================================

/// Fixture 1+2：两段 SQL 直接构造 UnifiedFact 后跑识别。
#[test]
fn sql_fixtures_cover_all_three_clinical_predicates() {
    // Fixture 1：碳青霉烯 + 副主任 + 微生物送检 + 3 天
    let f1_facts = ingest_sql(FIXTURE_SQL_CARBAPENEM_LEVEL, std::path::Path::new("a.sql"))
        .expect("ingest sql1");
    let f1_unified: Vec<UnifiedFact> = f1_facts
        .into_iter()
        .map(|sql_fact| UnifiedFact::Sql { sql_fact })
        .collect();
    let f1_irs = identify_clinical_predicates(&f1_unified);
    let f1_kinds: HashSet<_> = f1_irs.iter().map(|p| p.kind).collect();
    assert!(f1_kinds.contains(&PredicateKind::DoctorLevel));
    assert!(f1_kinds.contains(&PredicateKind::Microbiology));
    assert!(f1_kinds.contains(&PredicateKind::TimeWindow));
    assert!(f1_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::AssociateChief)));
    assert!(f1_irs
        .iter()
        .any(|p| p.microbiology == Some(MicroStatus::PreSubmit)));
    assert!(f1_irs
        .iter()
        .any(|p| p.time_window == Some(TimeWindow::new(3))));

    // Fixture 2：万古霉素 TDM + 主任 + 已送检 + 7 天
    let f2_facts = ingest_sql(FIXTURE_SQL_VANCOMYCIN_TDM, std::path::Path::new("b.sql"))
        .expect("ingest sql2");
    let f2_unified: Vec<UnifiedFact> = f2_facts
        .into_iter()
        .map(|sql_fact| UnifiedFact::Sql { sql_fact })
        .collect();
    let f2_irs = identify_clinical_predicates(&f2_unified);
    let f2_kinds: HashSet<_> = f2_irs.iter().map(|p| p.kind).collect();
    assert!(f2_kinds.contains(&PredicateKind::DoctorLevel));
    assert!(f2_kinds.contains(&PredicateKind::Microbiology));
    assert!(f2_kinds.contains(&PredicateKind::TimeWindow));
    assert!(f2_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::Chief)));
    assert!(f2_irs
        .iter()
        .any(|p| p.microbiology == Some(MicroStatus::PreSubmit)));
    assert!(f2_irs
        .iter()
        .any(|p| p.time_window == Some(TimeWindow::new(7))));
}

/// Fixture 3+4：两段 Config（Python + JavaScript）通过
/// config_tokenize 后跑识别。
#[test]
fn config_fixtures_cover_all_three_clinical_predicates() {
    // Fixture 3：Python
    let py_tokens = config_tokenize(
        FIXTURE_PY_GENTAMICIN_CLINICAL,
        std::path::Path::new("a.py"),
    )
    .expect("tokenize py");
    let py_unified: Vec<UnifiedFact> = py_tokens
        .into_iter()
        .map(|config_token| UnifiedFact::Config { config_token })
        .collect();
    let py_irs = identify_clinical_predicates(&py_unified);
    let py_kinds: HashSet<_> = py_irs.iter().map(|p| p.kind).collect();
    assert!(py_kinds.contains(&PredicateKind::DoctorLevel));
    assert!(py_kinds.contains(&PredicateKind::Microbiology));
    assert!(py_kinds.contains(&PredicateKind::TimeWindow));
    assert!(py_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::AssociateChief)));
    assert!(py_irs
        .iter()
        .any(|p| p.microbiology == Some(MicroStatus::PreSubmit)));

    // Fixture 4：JavaScript
    let js_tokens = config_tokenize(
        FIXTURE_JS_POLYMYXIN_CLINICAL,
        std::path::Path::new("a.js"),
    )
    .expect("tokenize js");
    let js_unified: Vec<UnifiedFact> = js_tokens
        .into_iter()
        .map(|config_token| UnifiedFact::Config { config_token })
        .collect();
    let js_irs = identify_clinical_predicates(&js_unified);
    let js_kinds: HashSet<_> = js_irs.iter().map(|p| p.kind).collect();
    assert!(js_kinds.contains(&PredicateKind::DoctorLevel));
    assert!(js_kinds.contains(&PredicateKind::Microbiology));
    assert!(js_kinds.contains(&PredicateKind::TimeWindow));
    // 'Attending' 与 '主任医师' 都应被识别
    assert!(js_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::Attending)));
    assert!(js_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::Chief)));
    // 已送检 / 微生物送检前置
    assert!(js_irs
        .iter()
        .any(|p| p.microbiology == Some(MicroStatus::PreSubmit)));
}

/// Fixture 5+6：两段 Excel 通过 ingest_excel 后跑识别。
#[test]
fn excel_fixtures_cover_all_three_clinical_predicates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let f5 = dir.path().join("anti_clinical_threshold.xlsx");
    let f6 = dir.path().join("anti_clinical_combined.xlsx");
    write_excel_clinical(&f5);
    write_excel_clinical_combined(&f6);

    // Fixture 5：临床阈值表
    let f5_cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f5)
        .expect("ingest xlsx 5");
    let f5_unified: Vec<UnifiedFact> = f5_cells
        .into_iter()
        .map(|excel_cell| UnifiedFact::Excel {
            excel_cell,
            file_path: f5.clone(),
        })
        .collect();
    let f5_irs = identify_clinical_predicates(&f5_unified);
    let f5_kinds: HashSet<_> = f5_irs.iter().map(|p| p.kind).collect();
    assert!(f5_kinds.contains(&PredicateKind::DoctorLevel));
    assert!(f5_kinds.contains(&PredicateKind::Microbiology));
    assert!(f5_kinds.contains(&PredicateKind::TimeWindow));
    assert!(f5_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::AssociateChief)));
    assert!(f5_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::Chief)));
    assert!(f5_irs
        .iter()
        .any(|p| p.microbiology == Some(MicroStatus::PreSubmit)));
    assert!(f5_irs
        .iter()
        .any(|p| p.microbiology == Some(MicroStatus::NoPreSubmit)));

    // Fixture 6：联合临床表
    let f6_cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f6)
        .expect("ingest xlsx 6");
    let f6_unified: Vec<UnifiedFact> = f6_cells
        .into_iter()
        .map(|excel_cell| UnifiedFact::Excel {
            excel_cell,
            file_path: f6.clone(),
        })
        .collect();
    let f6_irs = identify_clinical_predicates(&f6_unified);
    let f6_kinds: HashSet<_> = f6_irs.iter().map(|p| p.kind).collect();
    assert!(f6_kinds.contains(&PredicateKind::DoctorLevel));
    assert!(f6_kinds.contains(&PredicateKind::Microbiology));
    assert!(f6_kinds.contains(&PredicateKind::TimeWindow));
    assert!(f6_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::Chief)));
    assert!(f6_irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::Resident)));
}

/// 6 段 fixture 聚合覆盖率：每段命中 doctor / micro / time 三类。
#[test]
fn coverage_each_fixture_hits_all_three_clinical_kinds() {
    let f1_facts = ingest_sql(FIXTURE_SQL_CARBAPENEM_LEVEL, std::path::Path::new("a.sql"))
        .expect("1");
    let f1_kinds: HashSet<_> = identify_clinical_predicates(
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
    let f2_kinds: HashSet<_> = identify_clinical_predicates(
        &f2_facts
            .into_iter()
            .map(|f| UnifiedFact::Sql { sql_fact: f })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();
    let f3_tokens = config_tokenize(
        FIXTURE_PY_GENTAMICIN_CLINICAL,
        std::path::Path::new("a.py"),
    )
    .expect("3");
    let f3_kinds: HashSet<_> = identify_clinical_predicates(
        &f3_tokens
            .into_iter()
            .map(|t| UnifiedFact::Config { config_token: t })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();
    let f4_tokens = config_tokenize(
        FIXTURE_JS_POLYMYXIN_CLINICAL,
        std::path::Path::new("a.js"),
    )
    .expect("4");
    let f4_kinds: HashSet<_> = identify_clinical_predicates(
        &f4_tokens
            .into_iter()
            .map(|t| UnifiedFact::Config { config_token: t })
            .collect::<Vec<_>>(),
    )
    .iter()
    .map(|p| p.kind)
    .collect();

    let dir = tempfile::tempdir().expect("dir");
    let f5 = dir.path().join("anti_clinical_threshold.xlsx");
    let f6 = dir.path().join("anti_clinical_combined.xlsx");
    write_excel_clinical(&f5);
    write_excel_clinical_combined(&f6);
    let f5_cells = antibi_rule_dsl_distiller::ingest::ingest_excel(&f5).expect("5");
    let f5_kinds: HashSet<_> = identify_clinical_predicates(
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
    let f6_kinds: HashSet<_> = identify_clinical_predicates(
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
        PredicateKind::DoctorLevel,
        PredicateKind::Microbiology,
        PredicateKind::TimeWindow,
    ];
    let three = |set: &HashSet<PredicateKind>| target.iter().all(|k| set.contains(k));

    let hits_arr = [
        three(&f1_kinds),
        three(&f2_kinds),
        three(&f3_kinds),
        three(&f4_kinds),
        three(&f5_kinds),
        three(&f6_kinds),
    ];
    let hits = hits_arr.iter().filter(|&&x| x).count();

    // 诊断输出：哪段 fixture 缺哪一类
    let names = [
        "f1_sql_carbapenem_level",
        "f2_sql_vancomycin_tdm",
        "f3_py_gentamicin_clinical",
        "f4_js_polymyxin_clinical",
        "f5_xlsx_clinical_threshold",
        "f6_xlsx_clinical_combined",
    ];
    let all_kinds = [f1_kinds, f2_kinds, f3_kinds, f4_kinds, f5_kinds, f6_kinds];
    for (i, k) in all_kinds.iter().enumerate() {
        for t in &target {
            if !k.contains(t) {
                eprintln!("fixture {} ({}) 缺临床谓词 {:?}", i + 1, names[i], t);
            }
        }
    }

    assert!(
        hits >= 5,
        "至少 5/6 段 fixture 命中全部 3 类临床谓词；实际命中 {} / 6\nhits={:?}",
        hits,
        hits_arr
    );
}

/// 每条产出的 RulePredicateIR 都满足 evidence 行号 ≥1、file_path 非空。
#[test]
fn all_clinical_irs_have_valid_anchor() {
    let f1_facts = ingest_sql(FIXTURE_SQL_CARBAPENEM_LEVEL, std::path::Path::new("a.sql"))
        .expect("1");
    let irs = identify_clinical_predicates(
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

/// 7 类谓词族命中率自检：identify_all_predicates 同时跑 T07+T08，
/// 整段 SQL fixture 应命中 ≥5/7 类。
#[test]
fn identify_all_predicates_combines_drug_and_clinical() {
    let f1_facts = ingest_sql(FIXTURE_SQL_CARBAPENEM_LEVEL, std::path::Path::new("a.sql"))
        .expect("1");
    let irs = identify_all_predicates(
        &f1_facts
            .into_iter()
            .map(|f| UnifiedFact::Sql { sql_fact: f })
            .collect::<Vec<_>>(),
    );
    let kinds: HashSet<_> = irs.iter().map(|p| p.kind).collect();
    let target = [
        PredicateKind::DrugClass,
        PredicateKind::Drug,
        PredicateKind::Dose,
        PredicateKind::Route,
        PredicateKind::DoctorLevel,
        PredicateKind::Microbiology,
        PredicateKind::TimeWindow,
    ];
    let hits = target.iter().filter(|k| kinds.contains(*k)).count();
    assert!(
        hits >= 5,
        "至少 5/7 类谓词命中；实际命中 {} / 7\n命中列表={:?}\n全部 kinds={:?}",
        hits,
        target.iter().filter(|k| kinds.contains(*k)).collect::<Vec<_>>(),
        kinds
    );
}

/// 制表时 IR 字段不应混淆：DoctorLevel IR 的 microbiology 与 time_window 字段为 None。
#[test]
fn clinical_ir_fields_do_not_cross_pollinate() {
    let token = ConfigToken {
        kind: ConfigTokenKind::Assignment,
        file_path: std::path::PathBuf::from("a.py"),
        start_line: 5,
        start_col: 1,
        end_line: 5,
        end_col: 30,
        raw_text: "doctor_level: '副主任医师'".to_owned(),
        literals: vec!["副主任医师".to_owned()],
    };
    let fact = UnifiedFact::Config { config_token: token };
    let irs = identify_clinical_predicates(&[fact]);
    let p: &RulePredicateIR = irs
        .iter()
        .find(|p| p.kind == PredicateKind::DoctorLevel)
        .expect("DoctorLevel IR");
    assert_eq!(p.doctor_level, Some(DoctorLevel::AssociateChief));
    assert_eq!(p.microbiology, None);
    assert_eq!(p.time_window, None);
    assert_eq!(p.drug_class, None);
    assert_eq!(p.drug, None);
    assert_eq!(p.dose, None);
    assert_eq!(p.route, None);
}

/// 单条字面量同时命中 doctor + microbiology + time_window 三类的复合 IR
/// 至少各产出 1 条（字段互不覆盖）。
#[test]
fn one_literal_can_yield_multiple_clinical_ir_kinds() {
    let raw = "doctor_level >= '副主任医师' AND micro_submitted = TRUE AND within_days: 3";
    let fact = UnifiedFact::Sql {
        sql_fact: antibi_rule_dsl_distiller::ingest::SqlFact {
            kind: antibi_rule_dsl_distiller::ingest::SqlFactKind::FunctionCall,
            file_path: std::path::PathBuf::from("a.sql"),
            start_line: 4,
            start_col: 1,
            end_line: 4,
            end_col: raw.len() as u32,
            raw_text: raw.to_owned(),
        },
    };
    let irs = identify_clinical_predicates(&[fact]);
    assert!(irs
        .iter()
        .any(|p| p.doctor_level == Some(DoctorLevel::AssociateChief)));
    assert!(irs
        .iter()
        .any(|p| p.microbiology == Some(MicroStatus::PreSubmit)));
    assert!(irs
        .iter()
        .any(|p| p.time_window == Some(TimeWindow::new(3))));
}