// antibi_rules.js
// 抗菌药物规则集 —— 脱敏示例
// 行号仅作锚点示例

const RULE_CARBAPENEM = {
  rule_id: 'RULE_CARBAPENEM',
  drug_class: 'CARBAPENEM',
  level: 'special',
  requires: '副主任医师',
  micro_required: true,
  evidence: `guideline_id=GU-2024-01 payer_doc=${policyDoc}`,
};

const RULE_OXAZOLIDINONE = {
  rule_id: 'RULE_OXAZOLIDINONE',
  drug_class: 'OXAZOLIDINONE',
  level: 'restricted',
  requires: '副主任医师',
};

const RULE_POLYMYXIN = {
  rule_id: 'RULE_POLYMYXIN',
  drug_class: 'POLYMYXIN',
  level: 'special',
  requires: '主任医师',
};

if (drug.drug_class === 'CARBAPENEM') {
  if (drug.micro_submitted_within_3d) {
    approve(drug, '副主任医师');
  } else {
    reject('微生物送检前置');
  }
}

if (drug.drug_class === 'OXAZOLIDINONE') {
  if (drug.doctor_level >= '副主任医师') {
    approve(drug);
  }
}

if (drug.drug_class === 'POLYMYXIN') {
  reject('多粘菌素仅主任医师可开');
}