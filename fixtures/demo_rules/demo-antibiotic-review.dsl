rule "demo-antibiotic-review" {
    when in_class CARBAPENEM and level >= associate_chief and microbiology pre_submit and within_days 3
    then require_approval associate_chief
    evidence: guideline_id="DEMO-GUIDE-ANTIBIOTIC", payer_doc="DEMO-PAYER-RULE"
}