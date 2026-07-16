-- 脱敏 SQL：microbiology 主题，显式表示送检前置
SELECT rule_id
FROM antimicrobial_rules
WHERE drug_class = 'POLYMYXIN'
  AND drug = '多粘菌素B'
  AND dose_value_mg > 250
  AND route = 'ih'
  AND doctor_level = 'Attending'
  AND micro_pre_submit = TRUE
  AND DATEDIFF('day', micro_time, order_time) <= 14;
