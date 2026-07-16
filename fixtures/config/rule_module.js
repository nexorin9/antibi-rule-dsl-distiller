// rule_module.js
// 另一组脱敏 JS 规则 —— 强调 const 赋值与 RULE_xxx 模板

const RULE_GLYCYLCYCLINE = {
  rule_id: 'RULE_GLYCYLCYCLINE',
  drug_class: 'GLYCYLCYCLINE',
  level: 'special',
  requires: '主任医师',
};

const RULE_POLYMYXIN = {
  rule_id: 'RULE_POLYMYXIN',
  drug_class: 'POLYMYXIN',
  level: 'special',
  requires: '主任医师',
};

const RULE_LIPOPEPTIDE = {
  rule_id: 'RULE_LIPOPEPTIDE',
  drug_class: 'LIPOPEPTIDE',
  level: 'restricted',
  requires: '副主任医师',
};

if (drug.drug_class === 'GLYCYLCYCLINE') {
  approve(drug, '主任医师');
}

if (drug.drug_class === 'POLYMYXIN') {
  reject('主任医师方可开');
}

if (drug.drug_class === 'LIPOPEPTIDE') {
  require_approval('副主任医师');
}