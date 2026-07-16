# fixtures/unified/sample_glycylcycline.py
# 替加环素使用规则 —— 脱敏示例，不含真实患者 / 批号 / 住院号

RULE_GLYCYLCYCLINE = {
    'class': 'GLYCYLCYCLINE',
    'level': 'special',
    'requires': '主任医师',
    'micro_required': True,
    'evidence': 'guideline_id=GU-2024-02',
}

if drug.class == 'GLYCYLCYCLINE':
    if drug.doctor_level >= '主任医师':
        approve(drug)
    elif drug.micro_submitted_within_3d:
        require_approval('副主任医师')
    else:
        reject('微生物送检前置')