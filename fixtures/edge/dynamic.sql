-- 边界 fixture #1：动态 SQL 拼接（T10 应触发 UnmappedReason::DYNAMIC_SQL）
--
-- 用 EXEC sp_executesql + 模板字符串触发动态 SQL 检测。
-- 文件名故意用 dynamic.sql 便于 edge_fixtures.rs 锚定。
-- 任何「真实批号 / 住院号 / 患者姓名」均使用占位符。

DECLARE @sql NVARCHAR(MAX);
DECLARE @cnt INT;

-- 模板字符串触发动态 SQL（节点级）
SET @sql = N'SELECT @cnt = COUNT(*) FROM antibi_rules WHERE drug_class IN (''CARBAPENEM'')';

-- sp_executesql 调用触发 DYNAMIC_SQL unmapped note
EXEC sp_executesql @sql, N'@cnt INT OUTPUT', @cnt OUTPUT;

-- 同时存在常规规则片段（保留为正常 predicate）
IF EXISTS (
    SELECT 1
    FROM rule_table
    WHERE drug_class = 'CARBAPENEM'
      AND doctor_level >= '副主任医师'
      AND dose_value_mg > 1000
      AND route = 'iv'
)
BEGIN
    SET @cnt = @cnt + 1;
END