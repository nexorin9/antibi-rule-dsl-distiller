-- 脱敏 SQL：doctor_level 主题，使用英文职级别名
SELECT rule_id
FROM antimicrobial_rules
WHERE drug_class = 'GLYCOPEPTIDE'
  AND drug = 'vancomycin'
  AND dose_value_mg >= 1000
  AND route IN ('iv', 'po')
  AND doctor_level >= 'CHIEF'
  AND micro_result_within_7d = TRUE
  AND within_days(7) = TRUE;
