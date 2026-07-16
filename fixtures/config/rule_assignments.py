# rule_assignments.py
# 另一组脱敏规则模板 —— 强调 RULE_xxx = {...} 与医保支付限制字段

RULE_VANCOMYCIN = {'class': 'GLYCOPEPTIDE', 'level': 'restricted', 'requires': '副主任医师', 'micro_required': True, 'evidence': 'payer_doc=医保-限-2024'}

RULE_TIGECYCLINE = {'class': 'GLYCYLCYCLINE', 'level': 'special', 'requires': '主任医师', 'evidence': 'payer_doc=医保-限-2024'}

RULE_LINEZOLID = {'class': 'OXAZOLIDINONE', 'level': 'special', 'requires': '副主任医师', 'evidence': 'guideline_id=GU-2024-03'}

RULE_PAYMENT_LIMIT = {'policy': '支付限制', 'applies_to': ['CARBAPENEM', 'GLYCYLCYCLINE']}