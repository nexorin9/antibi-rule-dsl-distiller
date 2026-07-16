# 边界 fixture #2：同字符串命中多个 predicate_kind（触发 UnmappedReason::AMBIGUOUS_PREDICATE）
#
# '美罗培南' 既命中 DrugClass::Carbapenem（drug_class 别名归一）又命中 INN 表的
# Drug（通用名）；同 raw_text 同时触发两种 PredicateKind → AMBIGUOUS note。
# 故意保留正常规则片段以保证 skeleton 列表非空。
#
# 任何「真实批号 / 住院号 / 患者姓名」均使用占位符。

RULE_CARBAPENEM = {
    "name": "美罗培南特殊使用",
    "drug_class": "美罗培南",
    "drug": "美罗培南",
    "doctor_level": "副主任医师",
    "dose_mg": 1000,
    "route": "iv",
    "within_days": 3,
}

# 第二条规则：'万古霉素' 同样会同时命中 DrugClass (Glycopeptide) 与 Drug
RULE_VANCO = {
    "name": "万古霉素TDM",
    "drug_class": "万古霉素",
    "drug": "万古霉素",
    "doctor_level": "主任医师",
    "dose_mg": 500,
    "route": "iv",
}

if RULE_CARBAPENEM["doctor_level"] == "副主任医师":
    require_approval()

if RULE_VANCO["doctor_level"] == "主任医师":
    require_approval()