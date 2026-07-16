# fixtures/sample/sample_glycylcycline.py
# 脱敏 fixture：替加环素规则块（不连真实合理用药 / 处方库）
RULE_GLYCYLCYCLINE = {
    "drug_class": "GLYCYLCYCLINE",
    "doctor_level": "副主任医师",
    "micro_pre_submit": True,
    "within_days": 3,
}

if drug_class == "GLYCYLCYCLINE" and doctor_level == "Attending":
    require_approval("副主任医师")
elif drug_class == "POLYMYXIN":
    require_approval("主任医师")