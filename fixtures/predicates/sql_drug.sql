-- 脱敏 SQL：drug 主题（四类药物谓词 + 三类临床谓词）
SELECT rule_id
FROM antimicrobial_rules
WHERE drug_class IN ('CARBAPENEM')
  AND drug IN ('美罗培南')
  AND dose_value_mg > 500
  AND route = 'iv'
  AND doctor_level >= '副主任医师'
  AND micro_submitted = TRUE
  AND DATEDIFF(day, sample_time, order_time) <= 3;
