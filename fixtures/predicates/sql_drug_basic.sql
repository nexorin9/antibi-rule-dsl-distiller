-- 脱敏 SQL 谓词样本：药物类别、药品、剂量与给药路径
SELECT drug_class, drug_name, dose_value_mg, route
FROM antimicrobial_order
WHERE LOWER(drug_class) = 'carbapenem'
  AND drug_name = 'meropenem'
  AND dose_value_mg > 500
  AND route = 'iv';
