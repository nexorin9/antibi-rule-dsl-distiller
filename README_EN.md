# antibi-rule-dsl-distiller

> Reverse-distill hard-coded antimicrobial rules scattered across production HIS / rational-drug-use systems into constrained, auditable, versioned DSL assets.

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.96%2B-orange.svg)](https://www.rust-lang.org)

## Project Goal

Hospital HIS / rational-drug-use systems contain large volumes of **hard-coded** antimicrobial rules: SQL stored procedures, Python/JS if-else configurations, Excel 5-column threshold tables, and so on. These rules are **scattered, hard to audit, and hard to version**, and in the context of accreditation reviews, medical-insurance unannounced inspections, and clinical-pharmacist reviews they are virtually a "blind spot."

This tool aims to extract these **hidden rules** explicitly into:

1. **A constrained DSL** — strictly ≤20 keywords, readable by clinical pharmacists;
2. **Natural-language descriptions** — one sentence explaining "under condition X, require Y";
3. **Deterministic diffs against the original implementation** — every change has line-level evidence;
4. **SM3 / SHA-256 dual fingerprints + dual sign-off drafts** — usable as the trust source for auditing and versioning.

The whole mechanism maps to the four core propositions from `NEWS_SEED.md` ("DSLs Enable Reliable Use of LLMs"): **constrained syntax / deterministic validator / domain-language errors / system trust source**.

## Trigger Scenarios

| Role | Moment | Pain Point |
|------|--------|------------|
| Information-department engineer | Preparing for an unannounced inspection / internal audit | Production rules are scattered across SQL/Python/Excel; impossible to enumerate all hard-coded rules within 30 minutes |
| Clinical pharmacist | Review before a new rule takes effect | New rules are stitched together from scattered scripts, lacking an evidence chain and versioned identity |
| Medical-insurance office | Drafting appeal materials | Missing a diff between "what the rule actually says" and "what it said at the last review" |
| Medical affairs office | Self-check for accreditation review | Cannot quickly produce "the full set of rational-drug-use rules currently running + source + owner" |

## MVP Acceptance Story

> An information-department engineer selects a de-identified SQL stored procedure, a Python if-else configuration, or an Excel 5-column threshold table, runs the `distill` subcommand, and receives versioned DSL (≤20 keywords) + a natural-language description + a diff against the original code + an SM3 fingerprint + a dual sign-off draft. The `clinical_pharmacist` reviews semantics; `info_sec` reviews rule provenance. Pass criteria: the three-bucket report (`agree / differ / unmapped`) is readable, `unmapped` is never silently discarded, all errors are presented in the form "line + cell + field + one Chinese sentence," and the offline run completes within 1 minute at an information-department workstation.

**Safety boundary**: Do not output diagnostic or therapeutic recommendations; do not auto-push or write to production.

## Command List

| Subcommand | Function | MVP Phase |
|------------|----------|-----------|
| `distill` | Reverse-distill hard-coded rules, output DSL + evidence | Phase 3c |
| `validate` | Run syntax / type / time-window / evidence checks on a DSL | Phase 3c |
| `replay` | Run synthetic event streams through the original implementation vs DSL, produce a three-bucket classification | Phase 3c |
| `diff` | Line-level diff between the original SQL/Config/Excel anchor lines and the new DSL translation | Phase 3c |
| `sign-off` | Generate a dual sign-off draft (information department + clinical pharmacist) | Phase 3c |
| `verify` | Recompute SM3 over a packaged ZIP and compare integrity | Phase 3c |

The current skeleton (task id=1) only implements `--version`; the remaining subcommands are wired in by later tasks.

## Directory Structure

```
antibi-rule-dsl-distiller/
├── Cargo.toml                  # Dependency lock (minimum versions)
├── .gitignore                  # Excludes runtime data / build artifacts
├── README.md                   # This file
├── qrcode.jpg                  # WeChat official-account QR code
├── src/
│   ├── main.rs                 # clap skeleton entrypoint
│   ├── ingest/                 # SQL / Config / Excel loader (T02-T05)
│   ├── domain/                 # Clinical-domain enums and predicates (T06-T10)
│   ├── dsl/                    # Constrained DSL grammar + validation (T14-T16)
│   ├── replay/                 # Event generation + runner + benchmark (T17-T21)
│   ├── audit/                  # SM3 manifest + diff + sign-off + zip (T22-T25)
│   ├── cli/                    # Unified exit codes for the six subcommands (T26)
│   ├── output/                 # Natural-language + JSON / Markdown formatters (T27-T28)
│   └── vendor/                 # Vendor-adapter abstraction layer mock (T36)
├── tests/                      # Unit + integration + end-to-end
├── fixtures/                   # De-identified SQL / Config / Excel / event samples
├── docs/
│   ├── demo.md                 # Demo replay entrypoint
│   ├── INSTALL.md              # Chinese installation guide
│   ├── CONTRACT.md             # CLI / JSON Schema / error codes
│   └── ERROR_CODES.md          # DslErrorKind → stable error codes
└── scripts/
    └── run_sample.sh           # One-line command to run the demo
```

## Input / Output Contract

**Inputs**:

- `.sql` — production stored-procedure snippets (de-identified)
- `.py` / `.js` — if-else decisions inside configuration code
- `.xlsx` — 5-column threshold tables (recognizes merged cells / formulas)
- `.dsl` — constrained rule drafts (manual or from a previous version)
- `events_*.json` — synthetic replay event streams

**Outputs**:

- `dist/rules/*.dsl` — constrained DSL assets (≤20 keywords)
- `dist/rules/*.natural.md` — Chinese one-sentence rule explanations
- `dist/skeletons.json` — rule skeletons obtained by reverse migration
- `dist/unmapped.json` — unmapped nodes and reasons (not silently discarded)
- `dist/diffs/*.diff` — line-level diffs of original implementation vs DSL
- `dist/report.json` / `report.md` — three-bucket benchmark counts
- `dist/antibi-rule-<date>.zip` — unannounced-inspection audit package (with manifest and SM3)

## Mapping to NEWS_SEED Mechanisms

> Maps to the NEWS_SEED anchor: **DSLs Enable Reliable Use of LLMs**.
> 4 mechanisms: **constrained syntax** / **deterministic validator** / **domain-language errors** / **system trust source**.
> See `docs/NEWS_SEED_TRACEABILITY.md` for the full matrix and task anchors.

| NEWS_SEED Proposition | ID | Implementation in this tool |
|----------------------|----|------------------------------|
| Constrained syntax | M-S1 | DSL grammar strictly ≤20 keywords, `pub const KEYWORDS: [&str; 20]` compile-time assertion; peg grammar disallows other tokens |
| Deterministic validator | M-S2 | `check_type` (enum whitelist) + `check_time` (1..=365) + `check_evidence` (required) + `rand 0.8 + fixed seed` synthetic events |
| Domain-language errors | M-S3 | `DslError { kind, line, col, field, msg_zh }`, 6 error codes `DSL-E001..E006`, one-sentence Chinese error messages |
| System trust source | M-S4 | `manifest.json` + SM3 / SHA-256 dual fingerprints + dual sign-off draft + `antibi-rule-<date>.zip` inspection package + `verify` subcommand |

## Offline Demo

> Goal: at an information-department workstation, **without connecting to any production HIS / LIS / EMR / medical-insurance interface**, complete a reverse-distillation run for one hard-coded antimicrobial rule within 30 seconds; all artifacts land on the local disk and can be packaged directly for the review / unannounced-inspection team.

### One-Line Command

```sh
./scripts/run_sample.sh
```

You can also redirect runtime outputs to a temporary directory (to avoid polluting the workspace):

```sh
ANTIBI_RULE_DEMO_DIR=/tmp/antibi-rule-demo ./scripts/run_sample.sh
```

### Pipeline (7 Steps)

| Step | Subcommand | Input | Output |
|------|------------|-------|--------|
| 1 | `distill` | `fixtures/sample.sql` + `sample.py` + `sample.xlsx` | `distill/skeletons.json` + `distill/unmapped.json` |
| 2 | Prepare DSL rule copy | `fixtures/demo_rules/demo-antibiotic-review.dsl` | `rules/demo-antibiotic-review.dsl` |
| 3 | `validate` | DSL file | `validate/` four-check report (parse / type / time / evidence) |
| 4 | `replay --bench` | `fixtures/replay/events_200.json` + skeleton + DSL | `replay/report.json` + `replay/report.md` (three-bucket classification over 200 events) |
| 5 | `diff` | skeleton + DSL | `diffs/demo-antibiotic-review.diff` (line-level deterministic diff) |
| 6 | `sign-off` | DSL + manifest | `sign-off/draft.md` + `draft.pdf` (information-dept + clinical-pharmacist dual sign-off draft) |
| 7 | `verify` | `antibi-rule-demo.zip` | Byte-level SM3 / SHA-256 comparison result |

### Expected Artifacts

By default the script writes runtime data to `tmp/demo-run/`, which is excluded by `.gitignore`, and prints:

- `distill/skeletons.json`: rule skeletons from the three input sources (including `source_anchor` line numbers);
- `distill/unmapped.json`: unmapped nodes and reasons (4 categories: dynamic SQL / black box / formula / ambiguity — **never silently discarded**);
- `replay/report.json` + `replay/report.md`: three-bucket (`agree / differ / unmapped`) replay report over 200 synthetic events;
- `diffs/demo-antibiotic-review.diff`: deterministic line-level differences;
- `sign-off/draft.md` + `sign-off/draft.pdf`: blank dual sign-off draft for the information-department engineer and the clinical pharmacist;
- `antibi-rule-demo.zip`: offline inspection package containing `manifest.json`, DSL, diff, sign-off draft, and `bundle.sha256`.

At the end the script prints "30-second end-to-end run" and executes `verify`; on success it prints "verify passed".

### Screenshot Placeholders

> The following are placeholder texts; operations will replace them before release (recommended: demo terminal screenshot + DSL and natural-language side-by-side screenshot).

```
[Placeholder 1] scripts/run_sample.sh terminal output (30-second run + artifact list)
[Placeholder 2] demo-antibiotic-review.dsl alongside .natural.md
[Placeholder 3] antibi-rule-demo.zip expanded in a file manager
```

### Boundaries and Non-Goals

- The demo does not depend on any external network or real production interface;
- Events and inputs are synthetic de-identified data, containing no patient identifiers;
- It does **not** output any diagnostic or therapeutic recommendations;
- It does **not** auto-push or write to production HIS / LIS / EMR;
- It does **not** replace the manual sign-off by the clinical pharmacist or the information-department engineer;
- Dynamic SQL / black box / formula nodes in the rules are routed to `unmapped.json` and **never silently discarded**.

## Non-Goals (Explicit Boundaries)

- Does **not** output any diagnostic or therapeutic recommendations;
- Does **not** auto-push or write to production HIS / LIS / EMR;
- Does **not** replace the manual sign-off by the clinical pharmacist or the information-department engineer;
- Does **not** connect to real medical-insurance / health-commission interfaces;
- Does **not** introduce an LLM on the main path (a stub is reserved only for the natural-language template branch);
- Does **not** touch real patient data (starts from de-identified fixtures).

## Installation and Run

```sh
# Install the Rust toolchain (rustup recommended)
rustup default stable

# Build the release version
cargo build --release

# Current task only provides --version
./target/release/antibi-rule-dsl-distiller --version
# Expected output:
# antibi-rule-dsl-distiller 0.1.0
# Reverse-distill hard-coded antimicrobial rules scattered across production HIS / rational-drug-use systems into constrained, auditable, versioned DSL assets
```

See `docs/INSTALL.md` and `docs/CONTRACT.md` (frozen at task id=30) for the full demo path and subcommand contract.

## License

MIT License, see the `LICENSE` file for details.

---

## Follow Us

Scan the QR code to follow our official account for updates and community access:

![Follow Us](qrcode.jpg)