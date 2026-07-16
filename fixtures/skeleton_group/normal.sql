-- T09 测试 fixture：1 段规则片段正常
-- 期望聚合为 1 个 RuleSkeleton（谓词行号差 ≤ 5）。

SELECT rule_id
FROM antibi_rules
WHERE drug_class IN ('CARBAPENEM')
  AND doctor_level >= '副主任医师'
  AND dose_value_mg > 1000
  AND route = 'iv';
