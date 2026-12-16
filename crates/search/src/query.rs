//! 질의 문법(계획서 8.3).
//!
//! - 띄어 쓴 단어는 AND, 각 단어는 모든 필드 OR. `"정확한 구문"`.
//! - 필드 지정: `제목:` `본문:` `보낸 사람:`(`보낸이:` `보낸사람:` `발신자:`) `받는 사람:`(`받는이:` `받는사람:` `수신자:`)
//!   `참조:` `숨은 참조:`(`숨은참조:` `비밀 참조:` `비밀참조:`) `첨부:`(`첨부 파일:` `첨부파일:`)
//!   (영문 `subject: body: from: to: cc: bcc: attach:`). `제목:"월간 보고"`처럼 구문도 된다.
//! - 기간: `기간:2026-01-01..2026-03-31`, 한쪽 생략(`..2026-03-31`), 하루(`기간:2026-01-01`),
//!   `yyyymmdd`도 받는다. 날짜는 한국 시간 기준 하루 단위.
//! - 상태 필터: `안읽음:예` `읽음:예` `첨부있음:예` `플래그:예` `고정:예` `중요도:높음|보통|낮음`
//!   (`is:unread|read|flagged|pinned`, `has:attachment`).

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldName {
    Subject,
    Body,
    From,
    To,
    Cc,
    Bcc,
    Attach,
}

impl FieldName {
    pub const ALL: [FieldName; 7] = [
        Self::Subject,
        Self::Body,
        Self::From,
        Self::To,
        Self::Cc,
        Self::Bcc,
        Self::Attach,
    ];

    pub fn schema_name(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Body => "body",
            Self::From => "from",
            Self::To => "to",
            Self::Cc => "cc",
            Self::Bcc => "bcc",
            Self::Attach => "attach",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrefixKind {
    Field(FieldName),
    Period,
    Unread,
    Read,
    HasAttachment,
    Flagged,
    Pinned,
    Importance,
    IsState,
    HasAttr,
}

/// 공백을 포함한 한글·영문 접두어 목록(긴 것부터 매칭).
const PREFIXES: &[(&str, PrefixKind)] = &[
    ("보낸 사람", PrefixKind::Field(FieldName::From)),
    ("받는 사람", PrefixKind::Field(FieldName::To)),
    ("숨은 참조", PrefixKind::Field(FieldName::Bcc)),
    ("비밀 참조", PrefixKind::Field(FieldName::Bcc)),
    ("첨부 파일", PrefixKind::Field(FieldName::Attach)),
    ("첨부 있음", PrefixKind::HasAttachment),
    ("읽지 않음", PrefixKind::Unread),
    ("안 읽음", PrefixKind::Unread),
    ("attachment", PrefixKind::Field(FieldName::Attach)),
    ("importance", PrefixKind::Importance),
    ("보낸사람", PrefixKind::Field(FieldName::From)),
    ("받는사람", PrefixKind::Field(FieldName::To)),
    ("숨은참조", PrefixKind::Field(FieldName::Bcc)),
    ("비밀참조", PrefixKind::Field(FieldName::Bcc)),
    ("첨부파일", PrefixKind::Field(FieldName::Attach)),
    ("첨부있음", PrefixKind::HasAttachment),
    ("읽지않음", PrefixKind::Unread),
    ("subject", PrefixKind::Field(FieldName::Subject)),
    ("flagged", PrefixKind::Flagged),
    ("보낸이", PrefixKind::Field(FieldName::From)),
    ("받는이", PrefixKind::Field(FieldName::To)),
    ("발신자", PrefixKind::Field(FieldName::From)),
    ("수신자", PrefixKind::Field(FieldName::To)),
    ("안읽음", PrefixKind::Unread),
    ("플래그", PrefixKind::Flagged),
    ("중요도", PrefixKind::Importance),
    ("attach", PrefixKind::Field(FieldName::Attach)),
    ("period", PrefixKind::Period),
    ("unread", PrefixKind::Unread),
    ("pinned", PrefixKind::Pinned),
    ("제목", PrefixKind::Field(FieldName::Subject)),
    ("본문", PrefixKind::Field(FieldName::Body)),
    ("발신", PrefixKind::Field(FieldName::From)),
    ("수신", PrefixKind::Field(FieldName::To)),
    ("참조", PrefixKind::Field(FieldName::Cc)),
    ("첨부", PrefixKind::Field(FieldName::Attach)),
    ("기간", PrefixKind::Period),
    ("날짜", PrefixKind::Period),
    ("읽음", PrefixKind::Read),
    ("별표", PrefixKind::Flagged),
    ("고정", PrefixKind::Pinned),
    ("from", PrefixKind::Field(FieldName::From)),
    ("body", PrefixKind::Field(FieldName::Body)),
    ("date", PrefixKind::Period),
    ("read", PrefixKind::Read),
    ("flag", PrefixKind::Flagged),
    ("bcc", PrefixKind::Field(FieldName::Bcc)),
    ("pin", PrefixKind::Pinned),
    ("has", PrefixKind::HasAttr),
    ("to", PrefixKind::Field(FieldName::To)),
    ("cc", PrefixKind::Field(FieldName::Cc)),
    ("is", PrefixKind::IsState),
];

/// SQLite 행 속성 기반 상태 필터(색인 스키마를 바꾸지 않는다).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusFilter {
    pub is_read: Option<bool>,
    pub has_attachments: Option<bool>,
    pub flagged: Option<bool>,
    pub pinned: Option<bool>,
    /// 0 낮음, 1 보통, 2 높음.
    pub importance: Option<i64>,
}

impl StatusFilter {
    pub fn is_empty(&self) -> bool {
        self.is_read.is_none()
            && self.has_attachments.is_none()
            && self.flagged.is_none()
            && self.pinned.is_none()
            && self.importance.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clause {
    /// 없으면 모든 필드.
    pub field: Option<FieldName>,
    pub text: String,
    /// 따옴표로 묶은 구문.
    pub phrase: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    pub clauses: Vec<Clause>,
    /// 받은 시각 하한(포함, unix ms).
    pub date_from: Option<i64>,
    /// 받은 시각 상한(미포함, unix ms).
    pub date_to: Option<i64>,
    pub filters: StatusFilter,
}

const KST_OFFSET_MS: i64 = 9 * 3600 * 1000;
const DAY_MS: i64 = 86_400_000;

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2026-01-31` 또는 `20260131` → 그날 0시(한국 시간)의 unix ms.
fn parse_day(s: &str) -> Option<i64> {
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if digits.len() != 8
        || s.chars()
            .any(|c| !c.is_ascii_digit() && c != '-' && c != '.' && c != '/')
    {
        return None;
    }
    let (y, m, d) = (
        digits[..4].parse::<i64>().ok()?,
        digits[4..6].parse::<i64>().ok()?,
        digits[6..].parse::<i64>().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d) * DAY_MS - KST_OFFSET_MS)
}

fn parse_period(s: &str) -> Result<(Option<i64>, Option<i64>)> {
    let bad = || {
        Error::Query(format!(
            "기간 형식이 잘못됐습니다: {s} (예: 기간:2026-01-01..2026-03-31)"
        ))
    };
    match s.split_once("..") {
        Some((a, b)) => {
            let from = if a.is_empty() {
                None
            } else {
                Some(parse_day(a).ok_or_else(bad)?)
            };
            let to = if b.is_empty() {
                None
            } else {
                Some(parse_day(b).ok_or_else(bad)? + DAY_MS)
            };
            Ok((from, to))
        }
        None => {
            let day = parse_day(s).ok_or_else(bad)?;
            Ok((Some(day), Some(day + DAY_MS)))
        }
    }
}

fn parse_bool(s: &str) -> Option<bool> {
    match s.trim().to_lowercase().as_str() {
        "예" | "네" | "있음" | "참" | "y" | "yes" | "true" | "1" | "on" => Some(true),
        "아니오" | "아니요" | "없음" | "거짓" | "n" | "no" | "false" | "0" | "off" => {
            Some(false)
        }
        _ => None,
    }
}

/// `chars[i..]`가 알려진 `접두어:`로 시작하면 `(PrefixKind, 콜론 다음 인덱스)`를 돌려준다.
fn match_prefix(chars: &[char], i: usize) -> Option<(PrefixKind, usize)> {
    for &(name, kind) in PREFIXES {
        let nlen = name.chars().count();
        if i + nlen >= chars.len() {
            continue;
        }
        if chars[i + nlen] != ':' {
            continue;
        }
        let matched = chars[i..i + nlen]
            .iter()
            .zip(name.chars())
            .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()));
        if matched {
            return Some((kind, i + nlen + 1));
        }
    }
    None
}

/// 질의 문자열을 조항들과 상태 필터로 나눈다.
pub fn parse_query(q: &str) -> Result<ParsedQuery> {
    let mut out = ParsedQuery::default();
    let chars: Vec<char> = q.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let prefix = match_prefix(&chars, i);
        if let Some((_, next)) = prefix {
            i = next;
            // `보낸 사람: 홍길동`처럼 콜론 바로 뒤 공백 1개 이상이 있을 때, 다음이 또 다른 접두어가 아니면 값으로 읽는다.
            let mut ws = i;
            while ws < chars.len() && chars[ws].is_whitespace() {
                ws += 1;
            }
            if ws > i && ws < chars.len() && match_prefix(&chars, ws).is_none() {
                i = ws;
            }
        }
        // 값: 따옴표 구문 또는 공백까지.
        let (text, phrase) = if i < chars.len() && chars[i] == '"' {
            let mut k = i + 1;
            while k < chars.len() && chars[k] != '"' {
                k += 1;
            }
            let text: String = chars[i + 1..k].iter().collect();
            i = (k + 1).min(chars.len());
            (text, true)
        } else {
            let mut k = i;
            while k < chars.len() && !chars[k].is_whitespace() {
                k += 1;
            }
            let text: String = chars[i..k].iter().collect();
            i = k;
            (text, false)
        };
        let trimmed = text.trim();
        match prefix.map(|(k, _)| k) {
            Some(PrefixKind::Period) => {
                if !trimmed.is_empty() {
                    let (from, to) = parse_period(trimmed)?;
                    out.date_from = from;
                    out.date_to = to;
                }
            }
            Some(PrefixKind::Unread) => {
                let v = parse_bool(trimmed).ok_or_else(|| {
                    Error::Query(format!("안읽음 값이 잘못됐습니다: {trimmed} (예/아니오)"))
                })?;
                out.filters.is_read = Some(!v);
            }
            Some(PrefixKind::Read) => {
                let v = parse_bool(trimmed).ok_or_else(|| {
                    Error::Query(format!("읽음 값이 잘못됐습니다: {trimmed} (예/아니오)"))
                })?;
                out.filters.is_read = Some(v);
            }
            Some(PrefixKind::HasAttachment) => {
                let v = parse_bool(trimmed).ok_or_else(|| {
                    Error::Query(format!("첨부있음 값이 잘못됐습니다: {trimmed} (예/아니오)"))
                })?;
                out.filters.has_attachments = Some(v);
            }
            Some(PrefixKind::Flagged) => {
                let v = parse_bool(trimmed).ok_or_else(|| {
                    Error::Query(format!("플래그 값이 잘못됐습니다: {trimmed} (예/아니오)"))
                })?;
                out.filters.flagged = Some(v);
            }
            Some(PrefixKind::Pinned) => {
                let v = parse_bool(trimmed).ok_or_else(|| {
                    Error::Query(format!("고정 값이 잘못됐습니다: {trimmed} (예/아니오)"))
                })?;
                out.filters.pinned = Some(v);
            }
            Some(PrefixKind::Importance) => {
                let imp = match trimmed.to_lowercase().as_str() {
                    "높음" | "상" | "high" | "2" => 2,
                    "보통" | "중" | "normal" | "1" => 1,
                    "낮음" | "하" | "low" | "0" => 0,
                    _ => {
                        return Err(Error::Query(format!(
                            "중요도 값이 잘못됐습니다: {trimmed} (높음/보통/낮음)"
                        )));
                    }
                };
                out.filters.importance = Some(imp);
            }
            Some(PrefixKind::IsState) => match trimmed.to_lowercase().as_str() {
                "unread" | "안읽음" => out.filters.is_read = Some(false),
                "read" | "읽음" => out.filters.is_read = Some(true),
                "flagged" | "starred" | "플래그" => out.filters.flagged = Some(true),
                "pinned" | "고정" => out.filters.pinned = Some(true),
                _ => {
                    return Err(Error::Query(format!(
                        "상태 조건이 잘못됐습니다: is:{trimmed}"
                    )));
                }
            },
            Some(PrefixKind::HasAttr) => match trimmed.to_lowercase().as_str() {
                "attachment" | "attachments" | "첨부" | "예" | "true" => {
                    out.filters.has_attachments = Some(true);
                }
                _ => {
                    return Err(Error::Query(format!(
                        "속성 조건이 잘못됐습니다: has:{trimmed}"
                    )));
                }
            },
            Some(PrefixKind::Field(f)) => {
                if !trimmed.is_empty() {
                    out.clauses.push(Clause {
                        field: Some(f),
                        text,
                        phrase,
                    });
                }
            }
            None => {
                if !trimmed.is_empty() {
                    out.clauses.push(Clause {
                        field: None,
                        text,
                        phrase,
                    });
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clause(field: Option<FieldName>, text: &str, phrase: bool) -> Clause {
        Clause {
            field,
            text: text.into(),
            phrase,
        }
    }

    #[test]
    fn words_fields_and_phrases() {
        let q = parse_query(r#"보고서  제목:"월간 회의" 숨은참조:audit from:kim 10:30"#).unwrap();
        assert_eq!(
            q.clauses,
            [
                clause(None, "보고서", false),
                clause(Some(FieldName::Subject), "월간 회의", true),
                clause(Some(FieldName::Bcc), "audit", false),
                clause(Some(FieldName::From), "kim", false),
                clause(None, "10:30", false),
            ]
        );
        let q = parse_query(r#""정확한 구문" 첨부:견적서"#).unwrap();
        assert_eq!(
            q.clauses,
            [
                clause(None, "정확한 구문", true),
                clause(Some(FieldName::Attach), "견적서", false)
            ]
        );
    }

    #[test]
    fn spaced_korean_prefixes_and_status_filters() {
        let q = parse_query(
            r#"보낸 사람:홍길동 받는 사람: 김철수 비밀 참조:"감사 팀" 첨부 파일:견적 안읽음:예 첨부있음:예 플래그:예 고정:예 중요도:높음"#,
        )
        .unwrap();
        assert_eq!(
            q.clauses,
            [
                clause(Some(FieldName::From), "홍길동", false),
                clause(Some(FieldName::To), "김철수", false),
                clause(Some(FieldName::Bcc), "감사 팀", true),
                clause(Some(FieldName::Attach), "견적", false),
            ]
        );
        assert_eq!(
            q.filters,
            StatusFilter {
                is_read: Some(false),
                has_attachments: Some(true),
                flagged: Some(true),
                pinned: Some(true),
                importance: Some(2),
            }
        );

        let q2 = parse_query("is:read has:attachment").unwrap();
        assert_eq!(q2.filters.is_read, Some(true));
        assert_eq!(q2.filters.has_attachments, Some(true));
    }

    #[test]
    fn periods() {
        // 2026-01-01 0시 KST = 2025-12-31 15:00 UTC
        let jan1 = 1_767_225_600_000 - KST_OFFSET_MS;
        let q = parse_query("기간:2026-01-01..2026-01-31 회의").unwrap();
        assert_eq!(
            (q.date_from, q.date_to),
            (Some(jan1), Some(jan1 + 31 * DAY_MS))
        );
        assert_eq!(q.clauses.len(), 1);
        let q = parse_query("기간:20260101").unwrap();
        assert_eq!((q.date_from, q.date_to), (Some(jan1), Some(jan1 + DAY_MS)));
        let q = parse_query("기간:..2026-01-01").unwrap();
        assert_eq!((q.date_from, q.date_to), (None, Some(jan1 + DAY_MS)));
        assert!(parse_query("기간:어제").is_err());
    }
}
