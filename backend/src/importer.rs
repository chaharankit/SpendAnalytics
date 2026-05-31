use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{io::Cursor, path::Path};

use calamine::{Data, Range, Reader, open_workbook_auto_from_rs};

#[derive(thiserror::Error, Debug)]
pub enum ImportError {
    #[error(
        "this PDF could not be read as selectable text; scanned statements need OCR and are not supported in v1"
    )]
    NoText,
    #[error(
        "password-protected PDFs are accepted by the upload form, but this PDF extractor could not decrypt the file; export an unlocked text PDF for v1"
    )]
    PasswordUnsupported,
    #[error("this spreadsheet could not be read; upload a legacy .xls or .xlsx statement")]
    SpreadsheetUnreadable,
    #[error("no transaction rows were found in the statement")]
    NoRows,
    #[error("invalid transaction date")]
    InvalidDate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewTransaction {
    pub txn_date: String,
    pub description: String,
    pub debit_paise: i64,
    pub credit_paise: i64,
    pub balance_paise: Option<i64>,
    pub category_id: Option<String>,
    pub transaction_type: String,
    pub source_line: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedTransaction {
    pub txn_date: NaiveDate,
    pub description: String,
    pub debit_paise: i64,
    pub credit_paise: i64,
    pub balance_paise: Option<i64>,
    pub category_id: Option<String>,
    pub transaction_type: String,
    pub source_line: Option<String>,
}

impl ParsedTransaction {
    pub fn from_preview(row: PreviewTransaction) -> anyhow::Result<Self> {
        let txn_date = parse_date(&row.txn_date)
            .map_err(|_| anyhow::anyhow!("date must be YYYY-MM-DD, DD-MM-YYYY, or DD/MM/YYYY"))?;
        Ok(Self {
            txn_date,
            description: row.description.trim().to_string(),
            debit_paise: row.debit_paise.max(0),
            credit_paise: row.credit_paise.max(0),
            balance_paise: row.balance_paise,
            category_id: row.category_id,
            transaction_type: classify_type(row.debit_paise, row.credit_paise, &row.description),
            source_line: row.source_line,
        })
    }
}

pub fn parse_pdf_statement(
    bytes: &[u8],
    password: Option<&str>,
) -> Result<Vec<PreviewTransaction>, ImportError> {
    if password.is_some() {
        return Err(ImportError::PasswordUnsupported);
    }
    let text = pdf_extract::extract_text_from_mem(bytes).map_err(|_| ImportError::NoText)?;
    parse_statement_text(&text)
}

pub fn parse_statement_file(
    bytes: &[u8],
    file_name: &str,
    password: Option<&str>,
) -> Result<Vec<PreviewTransaction>, ImportError> {
    let extension = Path::new(file_name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_lowercase();
    match extension.as_str() {
        "xls" | "xlsx" => parse_spreadsheet_statement(bytes),
        _ => parse_pdf_statement(bytes, password),
    }
}

pub fn parse_spreadsheet_statement(bytes: &[u8]) -> Result<Vec<PreviewTransaction>, ImportError> {
    let cursor = Cursor::new(bytes.to_vec());
    let mut workbook =
        open_workbook_auto_from_rs(cursor).map_err(|_| ImportError::SpreadsheetUnreadable)?;
    let mut structured_rows = Vec::new();
    let mut text = String::new();

    for sheet_name in workbook.sheet_names().to_owned() {
        let Ok(range) = workbook.worksheet_range(&sheet_name) else {
            continue;
        };
        structured_rows.extend(parse_spreadsheet_table(&range));
        for row in range.rows() {
            let line = row
                .iter()
                .map(cell_to_text)
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !line.is_empty() {
                text.push_str(&line);
                text.push('\n');
            }
        }
    }

    if !structured_rows.is_empty() {
        return Ok(structured_rows);
    }

    if text.trim().is_empty() {
        return Err(ImportError::SpreadsheetUnreadable);
    }
    parse_statement_text(&text)
}

pub fn parse_statement_text(text: &str) -> Result<Vec<PreviewTransaction>, ImportError> {
    let lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if lines.is_empty() {
        return Err(ImportError::NoText);
    }

    let date_re =
        Regex::new(r"(?P<date>\d{2}[-/]\d{2}[-/](?:\d{4}|\d{2})|\d{4}-\d{2}-\d{2})").unwrap();
    let amount_re =
        Regex::new(r"(?i)(?:INR|Rs\.?)?\s*[-+]?(?:\d{1,3}(?:,\d{2,3})+|\d+)(?:\.\d{2})?").unwrap();
    let mut rows = Vec::new();
    let mut pending: Option<PreviewTransaction> = None;

    for line in lines {
        if is_header_or_footer(line) {
            continue;
        }
        let Some(date_match) = date_re.find(line) else {
            if let Some(row) = pending.as_mut() {
                row.description = format!("{} {}", row.description, line).trim().to_string();
            }
            continue;
        };

        if let Some(row) = pending.take() {
            rows.push(row);
        }

        let date = parse_date(date_match.as_str()).map_err(|_| ImportError::InvalidDate)?;
        let after_date = line[date_match.end()..].trim();
        let amounts = amount_re
            .find_iter(after_date)
            .filter_map(|amount| parse_amount_paise(amount.as_str()))
            .collect::<Vec<_>>();
        if amounts.is_empty() {
            continue;
        }

        let description = strip_amounts(after_date, &amount_re);
        let (debit_paise, credit_paise, balance_paise) = infer_amounts(line, &amounts);
        if debit_paise == 0 && credit_paise == 0 {
            continue;
        }
        let transaction_type = classify_type(debit_paise, credit_paise, &description);
        pending = Some(PreviewTransaction {
            txn_date: date.to_string(),
            description,
            debit_paise,
            credit_paise,
            balance_paise,
            category_id: None,
            transaction_type,
            source_line: Some(line.to_string()),
        });
    }

    if let Some(row) = pending {
        rows.push(row);
    }

    if rows.is_empty() {
        return Err(ImportError::NoRows);
    }
    Ok(rows)
}

pub fn parse_date(value: &str) -> Result<NaiveDate, ImportError> {
    for format in ["%Y-%m-%d", "%d-%m-%Y", "%d/%m/%Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(value, format) {
            return Ok(expand_short_year(date));
        }
    }
    if let Some(date) = parse_two_digit_year_date(value) {
        return Ok(date);
    }
    Err(ImportError::InvalidDate)
}

fn expand_short_year(date: NaiveDate) -> NaiveDate {
    if date.year() < 100 {
        NaiveDate::from_ymd_opt(2000 + date.year(), date.month(), date.day()).unwrap_or(date)
    } else {
        date
    }
}

pub fn parse_amount_paise(value: &str) -> Option<i64> {
    let cleaned = value
        .replace("INR", "")
        .replace("Rs.", "")
        .replace("Rs", "")
        .replace(',', "")
        .trim()
        .to_string();
    let parsed = cleaned.parse::<f64>().ok()?;
    Some((parsed.abs() * 100.0).round() as i64)
}

#[derive(Debug, Clone, Copy)]
struct SpreadsheetColumns {
    date: usize,
    narration: usize,
    withdrawal: usize,
    deposit: usize,
    balance: Option<usize>,
}

fn parse_spreadsheet_table(range: &Range<Data>) -> Vec<PreviewTransaction> {
    let rows = range.rows().collect::<Vec<_>>();
    let Some((header_index, columns)) = rows
        .iter()
        .enumerate()
        .find_map(|(index, row)| find_spreadsheet_columns(row).map(|columns| (index, columns)))
    else {
        return Vec::new();
    };

    let mut parsed_rows: Vec<PreviewTransaction> = Vec::new();
    for row in rows.iter().skip(header_index + 1) {
        if row
            .iter()
            .all(|cell| cell_to_text(cell).trim_matches('*').trim().is_empty())
        {
            continue;
        }

        let Some(date) = row.get(columns.date).and_then(cell_to_date) else {
            if let (Some(previous), Some(extra)) = (
                parsed_rows.last_mut(),
                row.get(columns.narration)
                    .map(cell_to_text)
                    .filter(|value| !value.is_empty()),
            ) {
                previous.description = format!("{} {}", previous.description, extra)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            continue;
        };

        let description = row
            .get(columns.narration)
            .map(cell_to_text)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let debit_paise = row
            .get(columns.withdrawal)
            .and_then(cell_to_amount_paise)
            .unwrap_or_default();
        let credit_paise = row
            .get(columns.deposit)
            .and_then(cell_to_amount_paise)
            .unwrap_or_default();
        let balance_paise = columns
            .balance
            .and_then(|index| row.get(index))
            .and_then(cell_to_amount_paise);

        if description.is_empty() || (debit_paise == 0 && credit_paise == 0) {
            continue;
        }

        let source_line = row.iter().map(cell_to_text).collect::<Vec<_>>().join(" | ");
        let transaction_type = classify_type(debit_paise, credit_paise, &description);
        parsed_rows.push(PreviewTransaction {
            txn_date: date.to_string(),
            description,
            debit_paise,
            credit_paise,
            balance_paise,
            category_id: None,
            transaction_type,
            source_line: Some(source_line),
        });
    }
    parsed_rows
}

fn find_spreadsheet_columns(row: &[Data]) -> Option<SpreadsheetColumns> {
    let labels = row
        .iter()
        .map(|cell| cell_to_text(cell).to_lowercase())
        .collect::<Vec<_>>();
    let date = labels
        .iter()
        .position(|label| label == "date" || label == "txn date" || label == "transaction date")?;
    let narration = labels.iter().position(|label| {
        label.contains("narration")
            || label.contains("description")
            || label.contains("particular")
            || label.contains("remarks")
    })?;
    let withdrawal = labels.iter().position(|label| {
        label.contains("withdrawal") || label.contains("debit") || label.contains("paid out")
    })?;
    let deposit = labels.iter().position(|label| {
        label.contains("deposit") || label.contains("credit") || label.contains("paid in")
    })?;
    let balance = labels.iter().position(|label| label.contains("balance"));

    Some(SpreadsheetColumns {
        date,
        narration,
        withdrawal,
        deposit,
        balance,
    })
}

fn cell_to_date(cell: &Data) -> Option<NaiveDate> {
    match cell {
        Data::Int(value) => excel_serial_to_date(*value as f64),
        Data::Float(value) => excel_serial_to_date(*value),
        _ => parse_date(&cell_to_text(cell)).ok(),
    }
}

fn parse_two_digit_year_date(value: &str) -> Option<NaiveDate> {
    let separator = if value.contains('/') { '/' } else { '-' };
    let parts = value.split(separator).collect::<Vec<_>>();
    if parts.len() != 3 || parts[2].len() != 2 {
        return None;
    }
    let day = parts[0].parse::<u32>().ok()?;
    let month = parts[1].parse::<u32>().ok()?;
    let year = parts[2].parse::<i32>().ok()?;
    let full_year = if year >= 70 { 1900 + year } else { 2000 + year };
    NaiveDate::from_ymd_opt(full_year, month, day)
}

fn cell_to_amount_paise(cell: &Data) -> Option<i64> {
    match cell {
        Data::Empty | Data::Error(_) => None,
        Data::Int(value) => Some(value.abs() * 100),
        Data::Float(value) => Some((value.abs() * 100.0).round() as i64),
        Data::String(value) => parse_amount_paise(value),
        Data::DateTime(_) | Data::DateTimeIso(_) | Data::DurationIso(_) | Data::Bool(_) => None,
    }
}

fn cell_to_text(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(value) => value.trim().to_string(),
        Data::Float(value) => {
            if let Some(date) = excel_serial_to_date(*value) {
                return date.to_string();
            }
            format_number(*value)
        }
        Data::Int(value) => {
            if let Some(date) = excel_serial_to_date(*value as f64) {
                return date.to_string();
            }
            value.to_string()
        }
        Data::Bool(value) => value.to_string(),
        Data::DateTime(_) => cell.to_string(),
        Data::DateTimeIso(value) | Data::DurationIso(value) => value.trim().to_string(),
        Data::Error(_) => String::new(),
    }
}

fn excel_serial_to_date(value: f64) -> Option<NaiveDate> {
    if !(20_000.0..=80_000.0).contains(&value) {
        return None;
    }
    let base = NaiveDate::from_ymd_opt(1899, 12, 30)?;
    base.checked_add_signed(chrono::Duration::days(value.trunc() as i64))
}

fn format_number(value: f64) -> String {
    if value.fract().abs() < f64::EPSILON {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

fn strip_amounts(value: &str, amount_re: &Regex) -> String {
    let stripped = amount_re.replace_all(value, " ");
    stripped
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(['-', '|'])
        .trim()
        .to_string()
}

fn infer_amounts(line: &str, amounts: &[i64]) -> (i64, i64, Option<i64>) {
    let lower = line.to_lowercase();
    if amounts.len() >= 3 {
        return (
            amounts[amounts.len() - 3],
            amounts[amounts.len() - 2],
            Some(amounts[amounts.len() - 1]),
        );
    }
    if amounts.len() == 2 {
        let amount = amounts[0];
        let balance = Some(amounts[1]);
        if lower.contains(" cr") || lower.contains("credit") || lower.contains("deposit") {
            return (0, amount, balance);
        }
        return (amount, 0, balance);
    }
    let amount = amounts[0];
    if lower.contains(" cr")
        || lower.contains("credit")
        || lower.contains("deposit")
        || lower.contains("salary")
    {
        (0, amount, None)
    } else {
        (amount, 0, None)
    }
}

pub fn classify_type(debit_paise: i64, credit_paise: i64, description: &str) -> String {
    let lower = description.to_lowercase();
    if credit_paise > 0
        && (lower.contains("refund") || lower.contains("reversal") || lower.contains("cashback"))
    {
        return "refund".to_string();
    }
    if credit_paise > 0 {
        return "income".to_string();
    }
    if debit_paise > 0 {
        return "expense".to_string();
    }
    "income".to_string()
}

fn is_header_or_footer(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("statement")
        || lower.contains("opening balance")
        || lower.contains("closing balance")
        || lower.contains("date narration")
        || lower.contains("page ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inr_amounts_to_paise() {
        assert_eq!(parse_amount_paise("1,234.56"), Some(123456));
        assert_eq!(parse_amount_paise("INR 50.00"), Some(5000));
    }

    #[test]
    fn parses_statement_rows_and_multiline_description() {
        let text = r#"
Date Narration Debit Credit Balance
01/05/2026 UPI-SWIGGY 523.50  12000.00
Order 123
02/05/2026 SALARY CREDIT  75000.00 87000.00
"#;
        let rows = parse_statement_text(text).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].txn_date, "2026-05-01");
        assert!(rows[0].description.contains("Order 123"));
        assert_eq!(rows[0].debit_paise, 52350);
        assert_eq!(rows[1].credit_paise, 7500000);
    }

    #[test]
    fn converts_spreadsheet_cells_to_statement_text() {
        assert_eq!(
            excel_serial_to_date(46143.0).unwrap().to_string(),
            "2026-05-01"
        );
        assert_eq!(format_number(75000.0), "75000");
        assert_eq!(format_number(523.5), "523.50");
    }

    #[test]
    fn parses_local_xls_sample_when_present() {
        let sample_path = std::path::Path::new("../Acct Statement_6728_30052026_19.53.54.xls");
        if !sample_path.exists() {
            return;
        }
        let bytes = std::fs::read(sample_path).unwrap();
        let rows = parse_spreadsheet_statement(&bytes).unwrap();
        assert!(rows.len() > 100);
        assert_eq!(rows[0].txn_date, "2026-04-01");
        assert_eq!(
            rows[0].description,
            "UPI-JAR-JARRETAIL@YBL-YESB0YBLUPI-609183587617-GOLD WILL BE PURCH"
        );
        assert_eq!(rows[0].debit_paise, 20_000);
        assert_eq!(rows[0].credit_paise, 0);
        assert_eq!(rows[0].balance_paise, Some(5_068_224));
    }

    #[test]
    fn classifies_refunds_and_transfers() {
        assert_eq!(classify_type(0, 1000, "Refund from merchant"), "refund");
        assert_eq!(classify_type(0, 1000, "NEFT CR salary"), "income");
        assert_eq!(classify_type(1000, 0, "UPI transfer"), "expense");
        assert_eq!(classify_type(1000, 0, "Cafe"), "expense");
    }
}
