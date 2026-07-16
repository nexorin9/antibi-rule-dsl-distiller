-- fixtures/integration/mixed/sample.sql
-- 脱敏样例：碳青霉烯类规则 + 糖肽类规则混合
-- 行号仅作锚点示例，不含真实患者 / 批号

CREATE FUNCTION antibiotic_gate_mixed_carbapenem()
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

CREATE FUNCTION antibiotic_gate_mixed_glycopeptide()
RETURNS integer AS $$
SELECT rule_id,
       CASE
           WHEN drug_class IN ('GLYCOPEPTIDE') AND route IN ('iv') THEN 'special'
           WHEN drug_class IN ('LIPOPEPTIDE') OR route IN ('im') THEN 'review'
           ELSE 'normal'
       END AS approval_band
FROM antibiotic_rules
WHERE hospital_name = '某医院'
  AND enabled = TRUE;
$$ LANGUAGE SQL;