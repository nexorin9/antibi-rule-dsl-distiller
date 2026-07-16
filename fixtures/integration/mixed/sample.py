# fixtures/integration/mixed/sample.py
# 抗菌药物分级使用规则 —— 脱敏示例

RULE_CARBAPENEM = {
    'class': 'CARBAPENEM',
    'level': 'special',
    'requires': '副主任医师',
    'micro_required': True,
    'evidence': 'guideline_id=GU-2024-01',
}

RULE_GLYCYLCYCLINE = {
    'class': 'GLYCYLCYCLINE',
    'level': 'special',
    'requires': '主任医师',
    'micro_required': True,
    'evidence': 'payer_doc=P-DOC-2024-08',
}

RULE_OXAZOLIDINONE = {
    'class': 'OXAZOLIDINONE',
    'level': 'restricted',
    'requires': '副主任医师',
    'micro_required': False,
}

if drug.class == 'CARBAPENEM':
    if drug.micro_submitted_within_3d:
        approve(drug, level='副主任医师')
    else:
        require_approval('主任医师')

if drug.class == 'GLYCYLCYCLINE':
    if drug.doctor_level >= '副主任医师':
        approve(drug, level='副主任医师')
    else:
        reject('级别不足')

if drug.class == 'OXAZOLIDINONE':
    if drug.micro_submitted_within_3d:
        approve(drug)
    else:
        reject('微生物送检前置')