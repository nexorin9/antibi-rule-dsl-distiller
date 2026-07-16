-- fixtures/integration/sql_only/sample.sql
-- 脱敏样例：多规则多条件 SQL 存储过程，用于 ingest 集成测试
-- 行号仅作锚点示例，不含真实患者 / 批号 / 住院号
-- 期望产出 ≥ 10 条 SqlFact，覆盖 IF / SELECT / JOIN / IN / AND / OR / CASE / FunctionCall 8 类

CREATE FUNCTION antibiotic_gate_carbapenem()
RETURNS integer AS $$
IF EXISTS (
    SELECT 1
    FROM prescriptions
    WHERE drug_class IN ('CARBAPENEM')
      AND route IN ('iv', 'im')
)
BEGIN
    SELECT COUNT(order_id)
    FROM prescriptions p
    JOIN doctors d ON p.doctor_id = d.id
    WHERE p.doctor_level >= '副主任医师'
      AND p.micro_submitted = TRUE
      OR p.emergency_flag = TRUE;
END
$$ LANGUAGE SQL;

CREATE FUNCTION antibiotic_gate_glycopeptide()
RETURNS integer AS $$
IF EXISTS (
    SELECT 1
    FROM prescriptions
    WHERE drug_class IN ('GLYCOPEPTIDE', 'OXAZOLIDINONE')
      AND route = 'iv'
)
BEGIN
    SELECT order_id
    FROM prescriptions p
    JOIN doctors d ON p.doctor_id = d.id
    WHERE p.doctor_level = '主任医师'
      AND p.micro_submitted_within_3d = TRUE;
END
$$ LANGUAGE SQL;

CREATE FUNCTION antibiotic_gate_polymyxin()
RETURNS integer AS $$
SELECT rule_id,
       CASE
           WHEN drug_class IN ('POLYMYXIN') AND route IN ('iv') THEN 'special'
           WHEN drug_class IN ('LIPOPEPTIDE') OR route IN ('im') THEN 'review'
           ELSE 'normal'
       END AS approval_band,
       COALESCE(guideline_id, '未配置指南') AS guideline_label
FROM antibiotic_rules
WHERE hospital_name = '某医院'
  AND enabled = TRUE
  OR payer_doc IN ('LOCAL_POLICY_2024');
$$ LANGUAGE SQL;