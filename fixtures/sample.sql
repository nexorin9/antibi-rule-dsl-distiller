-- 脱敏演示规则：仅用于离线抽取与回放
CREATE PROCEDURE demo_antibiotic_rule AS
BEGIN
    IF drug_class IN ('CARBAPENEM', 'GLYCOPEPTIDE')
       AND doctor_level >= 'AssociateChief'
       AND microbiology_submitted = 1
    BEGIN
        SELECT 'REQUIRE_APPROVAL' AS action;
    END

    IF dose_value_mg > 1000 AND route = 'iv'
    BEGIN
        SELECT 'CHECK_DOSE' AS action;
    END

    -- 动态 SQL 故意保留为 unmapped，展示人工复核入口
    EXEC(@sql);
END;
