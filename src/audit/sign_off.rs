//! 双签核草稿生成（T24）。
//!
//! 该模块把一条已蒸馏规则包装成供信息科工程师与临床药师复核的
//! **空白签核草稿**。它只记录规则语义、来源锚点和文件指纹，不执行电子签章，
//! 也不输出诊断或治疗建议。Markdown 是人工协作的主格式，PDF 是可选的离线
//! 打印副本；两者都保留 SM3，便于飞检材料复核时核对原始 DSL。

use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use printpdf::{BuiltinFont, Mm, Op, PdfDocument, PdfPage, PdfSaveOptions, Point, Pt, TextItem};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ingest::SourceAnchor;

/// 双签核角色。MVP 固定两席，避免把草稿误解为自动审批流程。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignerRole {
    InfoSecEngineer,
    ClinicalPharmacist,
}

impl SignerRole {
    /// 面向院内复核人员的中文角色名。
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::InfoSecEngineer => "信息科工程师",
            Self::ClinicalPharmacist => "临床药师",
        }
    }
}

/// 一位签核人的空白签核栏。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signer {
    pub role: SignerRole,
    pub name: Option<String>,
    pub signed_at: Option<NaiveDateTime>,
    pub comment: Option<String>,
}

impl Signer {
    fn blank(role: SignerRole) -> Self {
        Self {
            role,
            name: None,
            signed_at: None,
            comment: None,
        }
    }
}

/// 双签核草稿的结构化数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignOffDraft {
    pub rule_id: String,
    pub dsl_sm3: String,
    pub summary_zh: String,
    pub source_anchors: Vec<SourceAnchor>,
    /// 固定为信息科工程师 + 临床药师两席；不实现真正电子签章。
    pub signers: [Signer; 2],
}

impl SignOffDraft {
    /// 构造空白双签核草稿。
    pub fn new(
        rule_id: impl Into<String>,
        dsl_sm3: impl Into<String>,
        summary_zh: impl Into<String>,
        source_anchors: Vec<SourceAnchor>,
    ) -> Self {
        Self {
            rule_id: rule_id.into(),
            dsl_sm3: dsl_sm3.into(),
            summary_zh: summary_zh.into(),
            source_anchors,
            signers: [
                Signer::blank(SignerRole::InfoSecEngineer),
                Signer::blank(SignerRole::ClinicalPharmacist),
            ],
        }
    }

    /// 强制校验两席均为空白，防止调用方把草稿误当作已签文件。
    pub fn is_unsigned(&self) -> bool {
        self.signers.len() == 2
            && self.signers.iter().all(|signer| {
                signer.name.is_none() && signer.signed_at.is_none() && signer.comment.is_none()
            })
    }
}

/// 签核草稿生成错误。
#[derive(Debug, Error)]
pub enum SignOffError {
    #[error("规则 ID 不能为空")]
    EmptyRuleId,
    #[error("DSL SM3 指纹必须是 64 位十六进制字符串")]
    InvalidSm3,
    #[error("无法创建签核输出目录 {path}: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法写入签核 Markdown {path}: {source}")]
    WriteMarkdown {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法创建签核 PDF {path}: {source}")]
    CreatePdf {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法生成签核 PDF: {0}")]
    Pdf(String),
}

/// 把草稿渲染为中文 Markdown 表格。
///
/// `name`、`signed_at` 和 `comment` 故意全部留空，人工填写后再归档；
/// 函数不会伪造签名或自动审批状态。
pub fn render_signoff_md(draft: &SignOffDraft) -> String {
    let anchors = if draft.source_anchors.is_empty() {
        "（无来源锚点；需人工补充）".to_owned()
    } else {
        draft
            .source_anchors
            .iter()
            .map(|anchor| {
                let sheet = anchor
                    .sheet
                    .as_deref()
                    .map(|s| format!(" / 工作表 {s}"))
                    .unwrap_or_default();
                format!(
                    "- `{}` 第 {} 行第 {} 列{}：`{}`",
                    anchor.file_path.display(),
                    anchor.line,
                    anchor.col,
                    sheet,
                    markdown_code(&anchor.raw_text)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let signer_rows = draft
        .signers
        .iter()
        .map(|signer| {
            format!(
                "| {} | | | |",
                signer.role.label_zh()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        concat!(
            "# 规则双签核草稿\\n\\n",
            "> 本文件是离线人工复核草稿，不是电子签章，也不会自动下发规则。\\n\\n",
            "| 字段 | 内容 |\\n",
            "| --- | --- |\\n",
            "| 规则 ID | `{}` |\\n",
            "| DSL SM3 | `{}` |\\n",
            "| 规则说明 | {} |\\n",
            "## 来源坐标\\n\\n",
            "{}\\n\\n",
            "## 双签核栏\\n\\n",
            "| 角色 | 姓名 | 签核时间 | 复核意见 |\\n",
            "| --- | --- | --- | --- |\\n",
            "{}\\n\\n",
            "签核说明：两位复核人须分别核对规则语义、来源坐标与 SM3 指纹；",
            "本草稿不代替院内审批制度。\\n"
        ),
        markdown_text(&draft.rule_id),
        markdown_code(&draft.dsl_sm3),
        markdown_text(&draft.summary_zh),
        anchors,
        signer_rows
    )
}

/// 将 Markdown 草稿写入 `path`，自动创建父目录。
pub fn write_signoff_md(draft: &SignOffDraft, path: &Path) -> Result<(), SignOffError> {
    validate_draft(draft)?;
    ensure_parent(path)?;
    fs::write(path, render_signoff_md(draft)).map_err(|source| SignOffError::WriteMarkdown {
        path: path.to_path_buf(),
        source,
    })
}

/// 生成离线 PDF 文字副本。
///
/// 使用 printpdf 的内置 Helvetica 字体，避免依赖外部字体文件。PDF 适合携带
/// 拉丁字符、坐标、规则 ID 和指纹；中文完整内容以同目录 Markdown 为准，避免
/// 因运行环境字体缺失造成乱码。PDF 仍包含两行中文角色名的 ASCII 对照，且
/// 不含 PHI。
pub fn write_signoff_pdf(draft: &SignOffDraft, path: &Path) -> Result<(), SignOffError> {
    validate_draft(draft)?;
    ensure_parent(path)?;

    let mut doc = PdfDocument::new("Rule sign-off draft");
    let mut ops = vec![
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(18.0), Mm(280.0)),
        },
        Op::SetFontSizeBuiltinFont {
            size: Pt(9.0),
            font: BuiltinFont::Helvetica,
        },
        Op::SetLineHeight { lh: Pt(7.0) },
    ];
    for (index, line) in pdf_lines(draft).into_iter().enumerate() {
        if index > 0 {
            ops.push(Op::AddLineBreak);
        }
        ops.push(Op::WriteTextBuiltinFont {
            items: vec![TextItem::Text(line)],
            font: BuiltinFont::Helvetica,
        });
    }
    ops.push(Op::EndTextSection);

    let page = PdfPage::new(Mm(210.0), Mm(297.0), ops);
    let bytes = doc
        .with_pages(vec![page])
        .save(&PdfSaveOptions::default(), &mut Vec::new());
    fs::write(path, bytes).map_err(|source| SignOffError::CreatePdf {
        path: path.to_path_buf(),
        source,
    })
}

/// 一次生成 Markdown + PDF，便于 CLI `sign-off` 子命令复用。
pub fn write_signoff_pair(
    draft: &SignOffDraft,
    markdown_path: &Path,
    pdf_path: &Path,
) -> Result<(), SignOffError> {
    write_signoff_md(draft, markdown_path)?;
    write_signoff_pdf(draft, pdf_path)
}

fn validate_draft(draft: &SignOffDraft) -> Result<(), SignOffError> {
    if draft.rule_id.trim().is_empty() {
        return Err(SignOffError::EmptyRuleId);
    }
    if draft.dsl_sm3.len() != 64 || !draft.dsl_sm3.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(SignOffError::InvalidSm3);
    }
    Ok(())
}

fn ensure_parent(path: &Path) -> Result<(), SignOffError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|source| SignOffError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }
    Ok(())
}

fn markdown_code(text: &str) -> String {
    text.replace('`', "'" )
}

fn markdown_text(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

fn pdf_lines(draft: &SignOffDraft) -> Vec<String> {
    let mut lines = vec![
        "RULE SIGN-OFF DRAFT (offline; unsigned)".to_owned(),
        format!("Rule ID: {}", ascii_safe(&draft.rule_id)),
        format!("DSL SM3: {}", draft.dsl_sm3),
        format!("Summary: {}", ascii_safe(&draft.summary_zh)),
        "Source anchors:".to_owned(),
    ];
    for anchor in &draft.source_anchors {
        lines.push(format!(
            "- {}:{}:{}",
            anchor.file_path.display(),
            anchor.line,
            anchor.col
        ));
    }
    lines.extend([
        "Two blank sign-off seats:".to_owned(),
        "- InfoSec Engineer: name __________ time __________".to_owned(),
        "- Clinical Pharmacist: name ________ time __________".to_owned(),
        "No electronic signature; verify the Markdown for full Chinese text.".to_owned(),
    ]);
    lines
}

fn ascii_safe(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii() { c } else { '?' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::{SourceAnchor, SourceKind};

    fn sample_anchor() -> SourceAnchor {
        SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("fixtures/sample.sql"),
            line: 7,
            col: 4,
            sheet: None,
            raw_text: "drug_class = CARBAPENEM".to_owned(),
        }
    }

    fn sample_draft() -> SignOffDraft {
        SignOffDraft::new(
            "rule-carbapenem",
            "a".repeat(64),
            "碳青霉烯类规则候选，供人工复核。",
            vec![sample_anchor()],
        )
    }

    #[test]
    fn draft_has_exactly_two_blank_signers() {
        let draft = sample_draft();
        assert!(draft.is_unsigned());
        assert_eq!(draft.signers.len(), 2);
        assert_eq!(draft.signers[0].role.label_zh(), "信息科工程师");
        assert_eq!(draft.signers[1].role.label_zh(), "临床药师");
    }

    #[test]
    fn markdown_contains_roles_fingerprint_and_anchor() {
        let md = render_signoff_md(&sample_draft());
        assert!(md.contains("信息科工程师"));
        assert!(md.contains("临床药师"));
        assert!(md.contains(&"a".repeat(64)));
        assert!(md.contains("fixtures/sample.sql"));
        assert!(md.contains("第 7 行第 4 列"));
        assert!(md.contains("签核时间 | 复核意见"));
    }

    #[test]
    fn invalid_fingerprint_is_rejected() {
        let mut draft = sample_draft();
        draft.dsl_sm3 = "not-a-sm3".to_owned();
        assert!(matches!(
            write_signoff_md(&draft, Path::new("/tmp/never-written.md")),
            Err(SignOffError::InvalidSm3)
        ));
    }

    #[test]
    fn markdown_and_pdf_are_written_without_phi() {
        let tmp = tempfile::tempdir().unwrap();
        let md = tmp.path().join("draft.md");
        let pdf = tmp.path().join("draft.pdf");
        let draft = sample_draft();
        write_signoff_pair(&draft, &md, &pdf).unwrap();
        let md_text = fs::read_to_string(&md).unwrap();
        assert!(md_text.contains("规则双签核草稿"));
        let pdf_bytes = fs::read(&pdf).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF"));
        assert!(!md_text.contains("患者姓名"));
        assert!(!md_text.contains("住院号"));
    }
}
