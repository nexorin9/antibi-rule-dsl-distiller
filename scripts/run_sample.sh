#!/usr/bin/env bash
# 一键运行脱敏 fixture：抽取 → 校验 → 回放 → diff → 双签核 → ZIP 完整性核验。
set -euo pipefail

ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
BIN="${ANTIBI_RULE_BIN:-$ROOT/target/release/antibi-rule-dsl-distiller}"
if [ ! -x "$BIN" ]; then
  BIN="$ROOT/target/debug/antibi-rule-dsl-distiller"
fi
if [ ! -x "$BIN" ]; then
  if ! command -v cargo >/dev/null 2>&1; then
    printf '未找到已构建的 Rust binary，且 cargo 不在 PATH 中\n' >&2
    exit 4
  fi
  (cd "$ROOT" && cargo build --release)
  BIN="$ROOT/target/release/antibi-rule-dsl-distiller"
fi

RUN_DIR="${ANTIBI_RULE_DEMO_DIR:-$ROOT/tmp/demo-run}"
rm -rf "$RUN_DIR"
mkdir -p "$RUN_DIR" "$RUN_DIR/rules" "$RUN_DIR/diffs" "$RUN_DIR/sign-off" "$RUN_DIR/bundle-dsl" "$RUN_DIR/bundle-diff"

printf '[1/7] distill：三路脱敏 fixture → 规则骨架\n'
"$BIN" distill \
  --input-dir "$ROOT/fixtures" \
  --out-dir "$RUN_DIR/distill" \
  --operator demo_operator \
  --explain

printf '[2/7] 准备 DSL 规则副本\n'
cp "$ROOT/fixtures/demo_rules/demo-antibiotic-review.dsl" "$RUN_DIR/rules/demo-antibiotic-review.dsl"

printf '[3/7] validate：语法 / 类型 / 时间窗 / evidence\n'
"$BIN" validate \
  --dsl "$RUN_DIR/rules/demo-antibiotic-review.dsl" \
  --out-dir "$RUN_DIR/validate"

printf '[4/7] replay --bench：200 条合成事件三方对照\n'
"$BIN" replay \
  --events "$ROOT/fixtures/replay/events_200.json" \
  --skeletons "$RUN_DIR/distill/skeletons.json" \
  --rules "$RUN_DIR/rules" \
  --out-dir "$RUN_DIR/replay"

printf '[5/7] diff：原始骨架与 DSL 译文行级差异\n'
"$BIN" diff \
  --skeletons "$RUN_DIR/distill/skeletons.json" \
  --dsl "$RUN_DIR/rules/demo-antibiotic-review.dsl" \
  --out-dir "$RUN_DIR/diffs"

printf '[6/7] sign-off：信息科 + 临床药师空白双签核草稿\n'
DSL_SM3="$(openssl dgst -sm3 -r "$RUN_DIR/rules/demo-antibiotic-review.dsl" | awk '{print $1}')"
case "$DSL_SM3" in
  ''|*[!0-9a-fA-F]*) printf 'openssl 未返回合法 SM3 指纹\n' >&2; exit 2 ;;
  *) [ "${#DSL_SM3}" -eq 64 ] || { printf 'SM3 指纹长度异常\n' >&2; exit 2; } ;;
esac
"$BIN" sign-off \
  --rule-id demo-antibiotic-review \
  --dsl-sm3 "$DSL_SM3" \
  --summary '碳青霉烯类规则候选，供信息科工程师与临床药师人工复核。' \
  --source-file fixtures/sample.py \
  --source-line 20 \
  --source-col 5 \
  --out-dir "$RUN_DIR/sign-off"

printf '[7/7] 组装离线飞检 ZIP 并 verify\n'
cp "$RUN_DIR/rules/demo-antibiotic-review.dsl" "$RUN_DIR/bundle-dsl/demo-antibiotic-review.dsl"
cp "$RUN_DIR/diffs/demo-antibiotic-review.diff" "$RUN_DIR/bundle-diff/demo-antibiotic-review.diff"
python3 - "$RUN_DIR" "$DSL_SM3" <<'PY'
import hashlib
import json
import pathlib
import sys
import zipfile

run_dir = pathlib.Path(sys.argv[1])
dsl_sm3 = sys.argv[2].lower()
dsl_path = run_dir / "bundle-dsl" / "demo-antibiotic-review.dsl"
dsl_bytes = dsl_path.read_bytes()
sha256 = hashlib.sha256(dsl_bytes).hexdigest()
manifest = {
    "entries": [{
        "rule_id": "demo-antibiotic-review",
        "source_anchors": [{
            "source_kind": "config",
            "file_path": "fixtures/sample.py",
            "line": 20,
            "col": 5,
            "raw_text": "if drug_class in (CARBAPENEM, GLYCOPEPTIDE)",
        }],
        "dsl_path": "dsl/demo-antibiotic-review.dsl",
        "dsl_sm3": dsl_sm3,
        "dsl_sha256": sha256,
        "unmapped_count": 1,
        "created_at": "2026-07-16T00:00:00Z",
        "operator": "demo_operator",
        "version": "0.1.0",
    }],
    "summary": {
        "entry_count": 1,
        "unmapped_total": 1,
        "anchor_total": 1,
        "anchor_by_source_kind": {"config": 1},
    },
    "generated_at": "2026-07-16T00:00:00Z",
    "engine_version": "0.1.0",
}
manifest_bytes = json.dumps(manifest, ensure_ascii=False, indent=2).encode() + b"\n"
(run_dir / "manifest.json").write_bytes(manifest_bytes)
entries = [
    ("manifest.json", manifest_bytes),
    ("dsl/demo-antibiotic-review.dsl", dsl_bytes),
    ("diff/demo-antibiotic-review.diff", (run_dir / "bundle-diff/demo-antibiotic-review.diff").read_bytes()),
    ("sign_off/draft.md", (run_dir / "sign-off/draft.md").read_bytes()),
]
entries.sort(key=lambda item: item[0])
hasher = hashlib.sha256()
for name, content in entries:
    hasher.update(name.encode())
    hasher.update(b"\0")
    hasher.update(content)
bundle_sha = hasher.hexdigest().encode() + b"\n"
zip_path = run_dir / "antibi-rule-demo.zip"
with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_STORED) as archive:
    for name, content in entries:
        archive.writestr(name, content)
    archive.writestr("bundle.sha256", bundle_sha)
print(zip_path)
PY
"$BIN" verify --zip "$RUN_DIR/antibi-rule-demo.zip"

printf '\n30 秒内跑通；产物清单：\n'
printf '%s\n' \
  "$RUN_DIR/distill/skeletons.json" \
  "$RUN_DIR/distill/unmapped.json" \
  "$RUN_DIR/replay/report.json" \
  "$RUN_DIR/replay/report.md" \
  "$RUN_DIR/diffs/demo-antibiotic-review.diff" \
  "$RUN_DIR/sign-off/draft.md" \
  "$RUN_DIR/antibi-rule-demo.zip"
