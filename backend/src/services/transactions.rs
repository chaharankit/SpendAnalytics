use async_trait::async_trait;
use crate::{AppError, Transaction, TransactionFilters, UpdateTransaction, ParsedTransaction};
use sqlx::SqlitePool;
use chrono::NaiveDate;
use uuid::Uuid;

#[async_trait]
pub trait TransactionRepo: Send + Sync {
    async fn fetch_transactions(&self, user_id: &str, filters: &TransactionFilters, limit: i64) -> Result<Vec<Transaction>, AppError>;
    async fn update_transaction(&self, user_id: &str, id: &str, payload: &UpdateTransaction) -> Result<Transaction, AppError>;
    async fn delete_transaction(&self, user_id: &str, id: &str) -> Result<(), AppError>;
    async fn insert_parsed_transactions(&self, user_id: &str, account_id: &str, import_id: &str, rows: Vec<ParsedTransaction>) -> Result<(usize, usize), AppError>;
}

#[derive(Clone)]
pub struct SqliteTransactionRepo {
    pub db: SqlitePool,
}

impl SqliteTransactionRepo {
    pub fn new(db: SqlitePool) -> Self {
        Self { db }
    }
}

#[async_trait]
impl TransactionRepo for SqliteTransactionRepo {
    async fn fetch_transactions(&self, user_id: &str, filters: &TransactionFilters, limit: i64) -> Result<Vec<Transaction>, AppError> {
        let mut where_parts = vec!["t.user_id = ?".to_string()];
        let mut args: Vec<String> = vec![user_id.to_string()];
        if let Some(month) = &filters.month {
            let (start, end) = crate::month_bounds(month)?;
            where_parts.push("t.txn_date >= ?".to_string());
            args.push(start.to_string());
            where_parts.push("t.txn_date < ?".to_string());
            args.push(end.to_string());
        }
        if let Some(category_id) = &filters.category_id {
            where_parts.push("t.category_id = ?".to_string());
            args.push(category_id.clone());
        }
        if let Some(transaction_type) = &filters.transaction_type {
            where_parts.push("t.transaction_type = ?".to_string());
            args.push(transaction_type.clone());
        }
        if let Some(q) = &filters.q {
            where_parts.push("LOWER(t.description) LIKE ?".to_string());
            args.push(format!("%{}%", q.to_lowercase()));
        }

        let sql = format!(
            "SELECT t.id, t.txn_date, t.description, t.debit_paise, t.credit_paise, t.balance_paise, t.currency, t.category_id, c.name category_name, t.transaction_type
             FROM transactions t
             LEFT JOIN categories c ON c.id = t.category_id
             WHERE {}
             ORDER BY t.txn_date DESC, t.created_at DESC
             LIMIT {}",
            where_parts.join(" AND "),
            limit
        );
        let mut query = sqlx::query(&sql);
        for arg in args {
            query = query.bind(arg);
        }
        let rows = query.fetch_all(&self.db).await?;
        Ok(rows.into_iter().map(crate::row_to_transaction).collect())
    }

}

    async fn update_transaction(&self, user_id: &str, id: &str, payload: &UpdateTransaction) -> Result<Transaction, AppError> {
        NaiveDate::parse_from_str(&payload.txn_date, "%Y-%m-%d").map_err(|_| AppError::BadRequest("date must be YYYY-MM-DD".into()))?;
        sqlx::query(
            "UPDATE transactions SET txn_date = ?, description = ?, debit_paise = ?, credit_paise = ?, balance_paise = ?, category_id = ?, transaction_type = ?, updated_at = CURRENT_TIMESTAMP
             WHERE id = ? AND user_id = ?"
        )
            .bind(&payload.txn_date)
            .bind(&payload.description)
            .bind(payload.debit_paise)
            .bind(payload.credit_paise)
            .bind(payload.balance_paise)
            .bind(&payload.category_id)
            .bind(&payload.transaction_type)
            .bind(id)
            .bind(user_id)
            .execute(&self.db)
            .await?;
        let row = sqlx::query(
            "SELECT t.id, t.txn_date, t.description, t.debit_paise, t.credit_paise, t.balance_paise, t.currency, t.category_id, c.name category_name, t.transaction_type FROM transactions t LEFT JOIN categories c ON c.id = t.category_id WHERE t.user_id = ? AND t.id = ?"
        ).bind(user_id).bind(id).fetch_one(&self.db).await?;
        Ok(crate::row_to_transaction(row))
    }

    async fn delete_transaction(&self, user_id: &str, id: &str) -> Result<(), AppError> {
        sqlx::query("DELETE FROM transactions WHERE id = ? AND user_id = ?")
            .bind(id)
            .bind(user_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    async fn insert_parsed_transactions(&self, user_id: &str, account_id: &str, import_id: &str, rows: Vec<ParsedTransaction>) -> Result<(usize, usize), AppError> {
        let mut inserted = 0usize;
        let mut duplicates = 0usize;
        for parsed in rows {
            let duplicate_hash = crate::duplicate_hash(user_id, account_id, &parsed);
            let result = sqlx::query(
                "INSERT OR IGNORE INTO transactions
                (id, user_id, account_id, import_id, txn_date, description, debit_paise, credit_paise, balance_paise, currency, category_id, transaction_type, duplicate_hash, source_line)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'INR', ?, ?, ?, ?)"
            )
                .bind(Uuid::new_v4().to_string())
                .bind(user_id)
                .bind(account_id)
                .bind(import_id)
                .bind(parsed.txn_date.to_string())
                .bind(parsed.description)
                .bind(parsed.debit_paise)
                .bind(parsed.credit_paise)
                .bind(parsed.balance_paise)
                .bind(parsed.category_id)
                .bind(parsed.transaction_type)
                .bind(duplicate_hash)
                .bind(parsed.source_line)
                .execute(&self.db)
                .await?;
            if result.rows_affected() == 0 {
                duplicates += 1;
            } else {
                inserted += 1;
            }
        }
        Ok((inserted, duplicates))
    }
 