use std::path::Path;

use antibi_rule_dsl_distiller::ingest::SourceKind;
use antibi_rule_dsl_distiller::vendor::{
    adapter_for, DamengAdapter, MockAdapter, MySqlAdapter, OracleAdapter, TsSqlAdapter,
    VendorAdapter, VendorError,
};

#[test]
fn mock_adapter_reads_the_offline_sample_contract() {
    let adapter = MockAdapter::new();
    let facts = adapter
        .read_facts(Path::new("fixtures/sample.sql"))
        .expect("脱敏 sample fixture 应可供 mock 适配器读取");

    assert_eq!(adapter.name(), "mock");
    assert_eq!(facts.len(), 5);
    assert_eq!(facts[0].source_anchor().source_kind, SourceKind::Sql);
    assert_eq!(facts[2].source_anchor().source_kind, SourceKind::Config);
    assert_eq!(facts[4].source_anchor().source_kind, SourceKind::Excel);
    assert!(facts.iter().all(|fact| fact.has_valid_anchor()));
}

#[test]
fn mock_adapter_accepts_all_local_fixture_kinds() {
    let adapter = MockAdapter::new();
    for path in ["fixtures/sample.sql", "fixtures/sample.py", "fixtures/sample.xlsx"] {
        assert_eq!(adapter.read_facts(Path::new(path)).unwrap().len(), 5);
    }
    assert_eq!(adapter.supported_kinds(), &[SourceKind::Sql, SourceKind::Config, SourceKind::Excel]);
}

#[test]
fn mock_adapter_rejects_missing_or_unknown_input() {
    let adapter = MockAdapter::new();
    assert!(matches!(
        adapter.read_facts(Path::new("fixtures/does-not-exist.sql")),
        Err(VendorError::InputNotFound { .. })
    ));
    assert!(matches!(
        adapter.read_facts(Path::new("Cargo.toml")),
        Err(VendorError::UnsupportedInput { .. })
    ));
}

#[test]
fn future_vendor_adapters_are_safe_no_connection_stubs() {
    let adapters: [Box<dyn VendorAdapter>; 4] = [
        Box::new(MySqlAdapter::new()),
        Box::new(TsSqlAdapter::new()),
        Box::new(DamengAdapter::new()),
        Box::new(OracleAdapter::new()),
    ];
    for adapter in adapters {
        let error = adapter
            .read_facts(Path::new("fixtures/sample.sql"))
            .expect_err("MVP 不应建立厂商数据库连接");
        assert!(matches!(error, VendorError::NotImplemented { .. }));
        assert!(error.to_string().contains("仅支持 mock"));
    }
}

#[test]
fn cli_adapter_selection_only_enables_mock() {
    assert_eq!(adapter_for("mock").unwrap().name(), "mock");
    for name in ["mysql", "tsql", "dameng", "oracle"] {
        let error = match adapter_for(name) {
            Ok(_) => panic!("未来适配器必须明确拒绝"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("尚未在 MVP 实现"));
    }
}
