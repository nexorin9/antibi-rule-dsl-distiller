-- fixtures/sample/sample_carbapenem.sql
-- 脱敏 fixture：碳青霉烯类抗菌药物规则片段（不连真实 HIS / 处方库）
SELECT rule_id, drug_class, doctor_level, dose_value_mg, route
FROM antibi_rules
WHERE drug_class IN ('CARBAPENEM', 'GLYCYLCYCLINE')
  AND doctor_level >= '副主任医师'
  AND dose_value_mg > 1000
  AND route = 'iv';

-- 触发微生物送检时间窗与级别校验
IF EXISTS (
    SELECT 1 FROM micro_submission
    WHERE micro_submitted = TRUE
      AND DATEDIFF(day, micro_date, GETDATE()) <= 3
) THEN
    INSERT INTO audit_log(rule_id, msg) VALUES ('CARB-3D', '送检 3 天内通过');
END IF;