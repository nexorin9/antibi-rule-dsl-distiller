//! M-4 审计与人工闭环第二段（T23 任务）：确定性行级 diff 与 skeleton diff。
//!
//! ## 设计目标
//!
//! 在审计场景中，信息科 / 临床药师经常需要核对「原 SQL / Config / Excel
//! 段落 → DSL 译文」的差异。本模块提供两类确定性 diff：
//!
//! 1. [`line_diff`] —— 自实现 LCS（最长公共子序列）行级对齐算法，产出
//!    [`DiffLine`] 三态（`Same` / `Added` / `Removed`）。不依赖外部
//!    `similar` / `diff` crate，避免引入无关依赖、保证字节级确定性。
//!
//! 2. [`skeleton_diff`] —— 把 `RuleSkeleton` 的每条 `SourceAnchor.raw_text`
//!    与 DSL 译文按行对齐，渲染为标准 **unified diff** 文本格式
//!    （`--- / +++ / @@`），并在 hunk header 中附 source_anchor 备注
//!    （`# sql:r.py:7 规则 crb-1`），便于人工逐行核对。
//!
//! ## 确定性保证
//!
//! * `line_diff` 使用迭代式 LCS（O(n*m) 空间），同输入两次调用产出字节级
//!   一致 `Vec<DiffLine>`；
//! * `skeleton_diff` 按 `source_anchors` 的 `(source_kind, line, col)` 字典
//!   序排序，再迭代输出；
//! * unified diff header 字段顺序、hunk header 文本、anchor 备注的格式
//!   均固化在代码中，不引用 `HashMap` 随机迭代顺序。
//!
//! ## 长 diff 分页
//!
//! unified diff 文本若超过 [`DEFAULT_MAX_DIFF_LINES`]（200 行），则按
//! 该阈值切成多份：`<rule_id>.diff`（首段）+ `<rule_id>.diff.part1` /
//! `<rule_id>.diff.part2` …… 详见 [`write_diff`] / [`paginate_diff`]。
//!
//! ## 与现有模块的关系
//!
//! * 上游：`RuleSkeleton`（T09）+ `SourceAnchor`（T05），来自
//!   `crate::domain::rule_skeleton` 与 `crate::ingest::mod`；
//! * 下游：T25 ZIP 打包阶段把 `dist/<rule_id>.diff` 一并打入 ZIP；
//!   T26 CLI 主线 `diff` 子命令直接调用本模块。
//!
//! ## 与 ban list 自检
//!
//! 本模块**不**做：日志→LLM→分类、差异台账+申诉、CSV→静态 HTML、投诉
//! 文本分类等。仅做「原行 → DSL 行」的字面级 deterministic diff。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::rule_skeleton::RuleSkeleton;
use crate::ingest::SourceAnchor;

/// unified diff 默认最大行数阈值；超过则分页写入 `.partN` 文件。
///
/// 与 T23 step 6 约定一致：长 diff > 200 行时分页。
pub const DEFAULT_MAX_DIFF_LINES: usize = 200;

/// diff 输出统一错误。
#[derive(Debug, Error)]
pub enum DiffError {
    #[error("无法创建 diff 父目录: {path}: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法写入 diff 文件: {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法原子替换 diff: {from} -> {to}: {source}")]
    Rename {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

pub type DiffResult<T> = Result<T, DiffError>;

/// 单行 diff 标记。
///
/// `Removed` 表示该行只在原文（`a`）出现，`Added` 表示该行只在译文
/// （`b`）出现，`Same` 表示两边都有。三态足以覆盖人工核对场景。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DiffLine {
    /// 两边都有
    Same { line_a: u32, line_b: u32, text: String },
    /// 仅在 a（原代码）中
    Removed { line_a: u32, text: String },
    /// 仅在 b（DSL 译文）中
    Added { line_b: u32, text: String },
}

impl DiffLine {
    /// 用于 unified diff 输出的文本行（不含前缀标记符）。
    pub fn text(&self) -> &str {
        match self {
            DiffLine::Same { text, .. } => text,
            DiffLine::Removed { text, .. } => text,
            DiffLine::Added { text, .. } => text,
        }
    }

    /// unified diff 文本前缀：`" "` / `"-"` / `"+"`。
    fn unified_prefix(&self) -> &'static str {
        match self {
            DiffLine::Same { .. } => " ",
            DiffLine::Removed { .. } => "-",
            DiffLine::Added { .. } => "+",
        }
    }
}

/// 行级 LCS diff。
///
/// ## 算法
///
/// 使用经典迭代式 LCS（最长公共子序列）：
///
/// 1. 构造 `(m+1) x (n+1)` DP 表（`lcs_len[i][j]` = `a[..i]` 与
///    `b[..j]` 的 LCS 长度）；
/// 2. 从 `(m, n)` 沿 DP 表回溯，得到三种操作序列（Same / Removed / Added）；
/// 3. 收集行号（1-based）。
///
/// 复杂度 O(m*n) 时间 + O(m*n) 空间；当 `m` / `n` 较小时（典型段落
/// ≤ 200 行）足够快；超长段落建议上游先按骨架切分。
///
/// ## 确定性
///
/// 相同 `a` / `b` 两次调用产出**字节级一致**的 `Vec<DiffLine>`：迭代顺序
/// 由 LCS 回溯方向唯一确定，无随机性。
pub fn line_diff(a: &str, b: &str) -> Vec<DiffLine> {
    let a_lines: Vec<&str> = a.split('\n').collect();
    let b_lines: Vec<&str> = b.split('\n').collect();
    let m = a_lines.len();
    let n = b_lines.len();

    // 1. DP 表
    let mut lcs_len = vec![vec![0usize; n + 1]; m + 1];
    for i in 1..=m {
        for j in 1..=n {
            if a_lines[i - 1] == b_lines[j - 1] {
                lcs_len[i][j] = lcs_len[i - 1][j - 1] + 1;
            } else {
                lcs_len[i][j] = std::cmp::max(lcs_len[i - 1][j], lcs_len[i][j - 1]);
            }
        }
    }

    // 2. 回溯：收集操作（先收集后反转）
    let mut ops: Vec<DiffLine> = Vec::new();
    let mut i = m;
    let mut j = n;
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && a_lines[i - 1] == b_lines[j - 1] {
            ops.push(DiffLine::Same {
                line_a: i as u32,
                line_b: j as u32,
                text: a_lines[i - 1].to_owned(),
            });
            i -= 1;
            j -= 1;
        } else if j > 0 && (i == 0 || lcs_len[i][j - 1] >= lcs_len[i - 1][j]) {
            ops.push(DiffLine::Added {
                line_b: j as u32,
                text: b_lines[j - 1].to_owned(),
            });
            j -= 1;
        } else {
            ops.push(DiffLine::Removed {
                line_a: i as u32,
                text: a_lines[i - 1].to_owned(),
            });
            i -= 1;
        }
    }
    ops.reverse();
    ops
}

/// 把 `Vec<DiffLine>` 渲染为标准 unified diff 文本（含 `---` / `+++` /
/// `@@` hunk header）。
///
/// ## header
///
/// * `--- <a_label>` —— 原文标签（默认 `original`）
/// * `+++ <b_label>` —— 译文标签（默认 `dsl`）
///
/// ## hunk header
///
/// 每段格式 `@@ -<a_start>,<a_count> +<b_start>,<b_count> @@ <anchor_remark>`
/// 其中 `anchor_remark` 由 caller 通过 [`unified_diff_with_remarks`] 注入，
/// 本函数不自动推断。
///
/// ## 确定性
///
/// 不调任何外部 diff 库；hunk 切分与回溯方向由 `Vec<DiffLine>` 唯一确定。
pub fn unified_diff(lines: &[DiffLine], a_label: &str, b_label: &str) -> String {
    unified_diff_with_remarks(lines, a_label, b_label, &[])
}

/// 同 [`unified_diff`]，但允许为每个 hunk 附加 anchor 备注。
///
/// `remarks` 与 hunk 一一对应：长度不足时多余 hunk 用空串代替。
pub fn unified_diff_with_remarks(
    lines: &[DiffLine],
    a_label: &str,
    b_label: &str,
    remarks: &[String],
) -> String {
    let mut out = String::new();
    out.push_str(&format!("--- {a_label}\n"));
    out.push_str(&format!("+++ {b_label}\n"));

    if lines.is_empty() {
        // 没有任何操作 → 输出仅 header，便于 verify 子命令辨识
        return out;
    }

    // hunk 切分：把 lines 切成若干 hunks，每个 hunk 包含最多 CONTEXT 行的
    // Same 上下文 + 一段连续的非 Same 区域。CONTEXT=3 与 GNU diff -u 默认一致。
    //
    // 简化策略：
    //   1. 找所有非 Same 行的位置；
    //   2. 把相邻非 Same 区域 + 前后 CONTEXT 行 Same 合并为一个 hunk；
    //   3. 跨段距离 ≤ 2*CONTEXT 的相邻 hunk 合并（避免 hunk 过碎）。
    const CONTEXT: usize = 3;
    let mut hunks: Vec<Vec<&DiffLine>> = Vec::new();

    // Step 1: 收集变更区间 [start, end)（含 CONTEXT 行上下文）
    let n = lines.len();
    let mut in_change = false;
    let mut change_start = 0usize;
    let mut regions: Vec<(usize, usize)> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        match l {
            DiffLine::Same { .. } => {
                if in_change {
                    in_change = false;
                    let change_end = (i + CONTEXT).min(n);
                    regions.push((change_start, change_end));
                }
            }
            _ => {
                if !in_change {
                    in_change = true;
                    change_start = i.saturating_sub(CONTEXT);
                }
            }
        }
    }
    if in_change {
        regions.push((change_start, n));
    }

    // Step 2: 合并相邻区间（间距 ≤ 2*CONTEXT）
    let merged = merge_regions(&regions, 2 * CONTEXT);

    // Step 3: 把每个区间转为 hunk
    for (s, e) in merged {
        let hunk: Vec<&DiffLine> = lines[s..e].iter().collect();
        hunks.push(hunk);
    }

    for (idx, hunk) in hunks.iter().enumerate() {
        let (a_start, a_count, b_start, b_count) = hunk_range(hunk);
        let remark = remarks.get(idx).cloned().unwrap_or_default();
        if remark.is_empty() {
            out.push_str(&format!(
                "@@ -{},{} +{},{} @@\n",
                a_start, a_count, b_start, b_count
            ));
        } else {
            out.push_str(&format!(
                "@@ -{},{} +{},{} @@ {}\n",
                a_start, a_count, b_start, b_count, remark
            ));
        }
        for line in hunk.iter() {
            out.push_str(line.unified_prefix());
            out.push_str(line.text());
            out.push('\n');
        }
    }

    out
}

/// 合并距离 ≤ `gap` 的相邻区间。返回合并后的新区间列表。
fn merge_regions(regions: &[(usize, usize)], gap: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for &(s, e) in regions {
        if let Some(&(last_s, last_e)) = out.last() {
            if s.saturating_sub(last_e) <= gap {
                let last = out.last_mut().unwrap();
                *last = (last_s, e.max(last_e));
                continue;
            }
        }
        out.push((s, e));
    }
    out
}

/// 计算 hunk 在 a / b 两侧的起始行号与行数。
fn hunk_range(hunk: &[&DiffLine]) -> (u32, u32, u32, u32) {
    let mut a_start = 0u32;
    let mut a_count = 0u32;
    let mut b_start = 0u32;
    let mut b_count = 0u32;
    let mut first = true;
    for line in hunk {
        match line {
            DiffLine::Same { line_a, line_b, .. } => {
                if first {
                    a_start = *line_a;
                    b_start = *line_b;
                    first = false;
                }
                a_count += 1;
                b_count += 1;
            }
            DiffLine::Removed { line_a, .. } => {
                if first {
                    a_start = *line_a;
                    first = false;
                }
                a_count += 1;
            }
            DiffLine::Added { line_b, .. } => {
                if first {
                    b_start = *line_b;
                    first = false;
                }
                b_count += 1;
            }
        }
    }
    (a_start, a_count, b_start, b_count)
}

/// 把 anchor 列表渲染为 unified diff hunk header 备注。
///
/// 形态：`<source_kind>:<file_path>:<line>`，多条用 ` | ` 分隔。
///
/// **确定性**：先按 `(source_kind 字典序, file_path, line, col)` 排序，
/// 再渲染为单一字符串。避免 `HashSet` 随机迭代。
pub fn render_anchor_remark(anchors: &[SourceAnchor]) -> String {
    let mut sorted = anchors.to_vec();
    sorted.sort_by(|a, b| {
        (a.source_kind as u8)
            .cmp(&(b.source_kind as u8))
            .then(a.file_path.cmp(&b.file_path))
            .then(a.line.cmp(&b.line))
            .then(a.col.cmp(&b.col))
    });
    sorted
        .iter()
        .map(|a| {
            let kind = match a.source_kind {
                crate::ingest::SourceKind::Sql => "sql",
                crate::ingest::SourceKind::Config => "config",
                crate::ingest::SourceKind::Excel => "excel",
            };
            let file = a.file_path.display().to_string();
            let sheet = a
                .sheet
                .as_ref()
                .map(|s| format!("[{}]", s))
                .unwrap_or_default();
            format!("{kind}:{file}{sheet}:{}", a.line)
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// `RuleSkeleton` → unified diff 字符串。
///
/// 把 `source_anchors` 的 `raw_text` 聚合为「原文」，DSL 译文 `dsl_text`
/// 作为「译文」，二者做行级 LCS 后渲染为标准 unified diff，并在每个
/// hunk header 附 source_anchor 备注。
///
/// ## 与 T23 step 6 的关系
///
/// 本函数**只**返回字符串；落盘 + 分页由 [`write_diff`] 负责。
pub fn skeleton_diff(skeleton: &RuleSkeleton, dsl_text: &str) -> String {
    // 1. 聚合 anchor 原文（按 line 升序）
    let mut anchors = skeleton.source_anchors.clone();
    anchors.sort_by(|a, b| {
        (a.source_kind as u8)
            .cmp(&(b.source_kind as u8))
            .then(a.line.cmp(&b.line))
            .then(a.col.cmp(&b.col))
    });

    let mut original = String::new();
    let mut remarks: Vec<String> = Vec::new();
    let mut current_hunk_anchors: Vec<SourceAnchor> = Vec::new();

    // 用 line_diff 在累积时按 hunk 切分，但 anchor 备注需按 hunk 一一对应；
    // 这里采取简化策略：每 6 行 anchor 为一组聚合为一个 remark（与
    // unified_diff 内部 hunk 切分保持一致）。
    let chunk_size = 6usize;
    for (idx, anchor) in anchors.iter().enumerate() {
        original.push_str(&anchor.raw_text);
        original.push('\n');
        current_hunk_anchors.push(anchor.clone());
        if current_hunk_anchors.len() >= chunk_size || idx + 1 == anchors.len() {
            remarks.push(render_anchor_remark(&current_hunk_anchors));
            current_hunk_anchors.clear();
        }
    }

    let diff_lines = line_diff(&original, dsl_text);
    let a_label = format!("original({})", skeleton.skeleton_id);
    let b_label = format!("dsl({})", skeleton.skeleton_id);
    unified_diff_with_remarks(&diff_lines, &a_label, &b_label, &remarks)
}

/// 把 diff 文本落盘到 `<dist_dir>/<rule_id>.diff`；超过 [`DEFAULT_MAX_DIFF_LINES`]
/// 时按该阈值分页写入 `.part1` / `.part2` ……
///
/// ## 落盘契约
///
/// * 原子性：先写 `<final>.tmp` 再 rename；
/// * 父目录自动 `create_dir_all`；
/// * 返回值 `Vec<PathBuf>`：首项为 `<rule_id>.diff` 主体，后续为分页
///   文件；调用方（CLI / ZIP 打包）可直接消费。
///
/// ## 分页策略
///
/// 总行数（按 `\n` 切分） ≤ `max_lines` → 单一文件输出；
/// 否则每 `max_lines` 行切一段，首段写 `<rule_id>.diff`，其余依次写
/// `<rule_id>.diff.part1`、`<rule_id>.diff.part2` ……（1-based 编号）。
///
/// 注意 `unified diff` 文本的 `--- / +++` header 仅出现在首段，
/// 分页文件仅含 hunk 内容（保留最后一行的 `\n`），便于拼接回放。
pub fn write_diff(
    diff_text: &str,
    rule_id: &str,
    dist_dir: &Path,
    max_lines: usize,
) -> DiffResult<Vec<PathBuf>> {
    if max_lines == 0 {
        return Err(DiffError::Write {
            path: dist_dir.join(format!("{rule_id}.diff")),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "max_lines 必须 ≥ 1",
            ),
        });
    }

    if !dist_dir.as_os_str().is_empty() && !dist_dir.exists() {
        fs::create_dir_all(dist_dir).map_err(|source| DiffError::CreateDir {
            path: dist_dir.to_path_buf(),
            source,
        })?;
    }

    let lines: Vec<&str> = diff_text.split('\n').collect();
    // split('\n') 末尾空字符串若 diff_text 本身以 \n 结尾会被保留；
    // 为统一处理，末尾空字符串忽略。「文本行数」= 末尾空字符串之前的元素数。
    let text_line_count = if lines.last() == Some(&"") {
        lines.len().saturating_sub(1)
    } else {
        lines.len()
    };
    if text_line_count == 0 {
        let out = dist_dir.join(format!("{rule_id}.diff"));
        write_atomic(&out, "")?;
        return Ok(vec![out]);
    }

    // 分页：按文本行数硬切，每段末尾保留换行
    let pages = paginate_by_text_lines(&lines, text_line_count, max_lines);
    let mut written = Vec::with_capacity(pages.len());
    for (idx, page_lines) in pages.iter().enumerate() {
        let path = if idx == 0 {
            dist_dir.join(format!("{rule_id}.diff"))
        } else {
            dist_dir.join(format!("{rule_id}.diff.part{idx}"))
        };
        let content = page_lines.join("\n");
        // 每页末尾保留换行（除非已是空内容）
        let content = if content.is_empty() {
            content
        } else if content.ends_with('\n') {
            content
        } else {
            format!("{content}\n")
        };
        write_atomic(&path, &content)?;
        written.push(path);
    }
    Ok(written)
}

/// 按文本行数（不含 trailing empty）把 split('\n') 结果切成多段。
///
/// 第一段保留 `--- / +++` header 与首段 hunk header；
/// 后续段仅含 hunk 内容（header 已在前段），便于拼接回放。
fn paginate_by_text_lines<'a>(
    lines: &'a [&'a str],
    text_line_count: usize,
    max_lines: usize,
) -> Vec<Vec<&'a str>> {
    if text_line_count == 0 || max_lines == 0 {
        return vec![Vec::new()];
    }
    let mut pages: Vec<Vec<&'a str>> = Vec::new();
    let mut idx = 0usize;
    while idx < text_line_count {
        let end = (idx + max_lines).min(text_line_count);
        pages.push(lines[idx..end].to_vec());
        idx = end;
    }
    if pages.is_empty() {
        pages.push(Vec::new());
    }
    pages
}

/// 原子写入（先 tmp 再 rename）。
fn write_atomic(path: &Path, content: &str) -> DiffResult<()> {
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("diff")
    ));
    {
        let mut f = fs::File::create(&tmp).map_err(|source| DiffError::Write {
            path: tmp.clone(),
            source,
        })?;
        f.write_all(content.as_bytes())
            .map_err(|source| DiffError::Write {
                path: tmp.clone(),
                source,
            })?;
        f.sync_all().map_err(|source| DiffError::Write {
            path: tmp.clone(),
            source,
        })?;
    }
    fs::rename(&tmp, path).map_err(|source| DiffError::Rename {
        from: tmp,
        to: path.to_path_buf(),
        source,
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DrugClass;
    use crate::domain::predicate::RulePredicateIR;
    use crate::ingest::{SourceKind, SourceAnchor};
    use std::path::PathBuf;

    fn anchor(kind: SourceKind, line: u32, col: u32, raw: &str) -> SourceAnchor {
        SourceAnchor {
            source_kind: kind,
            file_path: PathBuf::from("test.sql"),
            line,
            col,
            sheet: None,
            raw_text: raw.to_owned(),
        }
    }

    #[test]
    fn line_diff_identical_returns_only_same() {
        let lines = line_diff("a\nb\nc", "a\nb\nc");
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|l| matches!(l, DiffLine::Same { .. })));
    }

    #[test]
    fn line_diff_pure_insertion() {
        let lines = line_diff("a\nb", "a\nb\nc");
        assert_eq!(lines.len(), 3);
        assert!(matches!(lines[0], DiffLine::Same { .. }));
        assert!(matches!(lines[1], DiffLine::Same { .. }));
        assert!(matches!(lines[2], DiffLine::Added { .. }));
    }

    #[test]
    fn line_diff_pure_deletion() {
        let lines = line_diff("a\nb\nc", "a\nc");
        // 期望：Same(a) → Removed(b) → Same(c)
        assert_eq!(lines.len(), 3);
        assert!(matches!(lines[0], DiffLine::Same { .. }));
        assert!(matches!(lines[1], DiffLine::Removed { .. }));
        assert!(matches!(lines[2], DiffLine::Same { .. }));
    }

    #[test]
    fn line_diff_is_byte_deterministic() {
        let a = "rule crb-1 when drug_class in CARBAPENEM then recommend special";
        let b = "rule crb-1 when drug_class in_class CARBAPENEM then recommend special";
        let l1 = line_diff(a, b);
        let l2 = line_diff(a, b);
        assert_eq!(l1.len(), l2.len());
        for (x, y) in l1.iter().zip(l2.iter()) {
            assert_eq!(x, y);
        }
    }

    #[test]
    fn unified_diff_header_format() {
        let lines = vec![
            DiffLine::Same {
                line_a: 1,
                line_b: 1,
                text: "rule crb-1".to_owned(),
            },
            DiffLine::Removed {
                line_a: 2,
                text: "old_when".to_owned(),
            },
            DiffLine::Added {
                line_b: 2,
                text: "new_when".to_owned(),
            },
        ];
        let out = unified_diff(&lines, "a.sql", "crb-1.dsl");
        assert!(out.starts_with("--- a.sql\n+++ crb-1.dsl\n"));
        assert!(out.contains("@@ -"));
        assert!(out.contains("-old_when"));
        assert!(out.contains("+new_when"));
    }

    #[test]
    fn skeleton_diff_contains_anchor_remark() {
        let pred = RulePredicateIR::drug_class(
            DrugClass::Carbapenem,
            anchor(SourceKind::Sql, 3, 1, "drug_class = 'CARBAPENEM'"),
        );
        let skeleton = RuleSkeleton::with_predicates(
            "skel-sql-0003-01",
            vec![pred],
            vec![],
        );
        let dsl = "rule crb-1 when drug_class in_class CARBAPENEM then recommend special\n";
        let out = skeleton_diff(&skeleton, dsl);
        assert!(out.contains("--- original(skel-sql-0003-01)"));
        assert!(out.contains("+++ dsl(skel-sql-0003-01)"));
        // anchor 备注应含 source_kind + file_path + line
        assert!(out.contains("sql:test.sql:3"));
    }

    #[test]
    fn write_diff_short_writes_single_file() {
        let tmp = tempfile::tempdir().unwrap();
        let body = "--- a\n+++ b\n@@ -1,1 +1,1 @@\n-x\n+y\n";
        let written =
            write_diff(body, "crb-1", tmp.path(), DEFAULT_MAX_DIFF_LINES).unwrap();
        assert_eq!(written.len(), 1);
        assert!(written[0].ends_with("crb-1.diff"));
        let content = std::fs::read_to_string(&written[0]).unwrap();
        assert!(content.contains("-x"));
        assert!(content.contains("+y"));
    }

    #[test]
    fn write_diff_long_paginates() {
        let tmp = tempfile::tempdir().unwrap();
        // 构造 250 行 diff，超过 DEFAULT_MAX_DIFF_LINES=200
        let mut body = String::new();
        for i in 0..250 {
            body.push_str(&format!("-line_{i}\n"));
        }
        let written = write_diff(&body, "crb-long", tmp.path(), 100).unwrap();
        assert_eq!(written.len(), 3); // 100 + 100 + 50
        assert!(written[0].ends_with("crb-long.diff"));
        assert!(written[1].ends_with("crb-long.diff.part1"));
        assert!(written[2].ends_with("crb-long.diff.part2"));
    }

    #[test]
    fn write_diff_creates_parent_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("a/b/c/dist");
        let written = write_diff("-x\n+y\n", "crb-1", &deep, DEFAULT_MAX_DIFF_LINES).unwrap();
        assert!(written[0].exists());
    }

    #[test]
    fn write_diff_rejects_zero_max_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let r = write_diff("x", "crb-1", tmp.path(), 0);
        assert!(r.is_err());
    }
}