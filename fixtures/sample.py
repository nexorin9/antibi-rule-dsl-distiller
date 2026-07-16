"""脱敏的 Python if-else 规则样例，供 distill 离线抽取。"""

RULES = {
    "special_antibiotics": {
        "drug_class": "CARBAPENEM",
        "doctor_level": "ASSOCIATE_CHIEF",
        "precondition": "MICRO_PRE_SUBMIT",
        "route": "iv",
        "dose_mg": 1000,
    },
    "reserve_antibiotics": {
        "drug_class": "GLYCOPEPTIDE",
        "drug_name": "万古霉素",
        "doctor_level": "CHIEF",
    },
}


def requires_review(drug_class, doctor_level, microbiology_submitted):
    if drug_class in ("CARBAPENEM", "GLYCOPEPTIDE") and doctor_level in (
        "ASSOCIATE_CHIEF",
        "CHIEF",
    ):
        return microbiology_submitted == "MICRO_PRE_SUBMIT"
    return False


def route_is_supported(route):
    if route == "iv":
        return True
    elif route == "po":
        return True
    else:
        return False
