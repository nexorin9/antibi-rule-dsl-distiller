-- fixtures/unified/sample_carbapenem.sql
-- 脱敏样例：碳青霉烯类抗菌药物规则 —— 不含真实患者 / 批号 / 住院号
-- 行号仅作锚点示例

CREATE FUNCTION antibiotic_carbapenem_gate()
RETURNS integer AS $$
IF EXISTS (
    SELECT 1
    FROM prescriptions
    WHERE drug_class IN ('CARBAPENEM')
      AND route IN ('iv')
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