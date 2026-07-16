-- 脱敏 SQL：time_window 主题，使用 within N days 表达
SELECT rule_id
FROM antimicrobial_rules
WHERE drug_class = 'CEPHALOSPORIN_3RD'
  AND drug = '头孢曲松'
  AND dose_value_mg > 100
  AND route = 'im'
  AND doctor_level = '主治医师'
  AND micro_submitted = TRUE
  AND result_time BETWEEN order_time AND order_time + INTERVAL '30 days';
