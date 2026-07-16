-- T09 测试 fixture：1 段含动态 SQL
-- 期望 unmapped_notes 非空，包含 UnmappedReason::DynamicSql。
-- 故意使用 sp_executesql 触发 DYNAMIC_SQL 检测。

SELECT * FROM antibi_rules WHERE rule_id = (
    SELECT MIN(rule_id) FROM antibi_rules
    WHERE drug_class IN ('CARBAPENEM')
      AND doctor_level >= '副主任医师'
      AND dose_value_mg > 1000
);
EXEC sp_executesql N'SELECT @cnt = COUNT(*) FROM antibi_rules';
