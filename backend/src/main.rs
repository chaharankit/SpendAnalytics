use anyhow::Context;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use chrono::{Datelike, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{
    Row, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use std::str::FromStr;
use std::{env, net::SocketAddr, path::PathBuf};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use uuid::Uuid;

mod auth;
mod importer;
mod services;

use auth::{hash_password, new_session_token, verify_password};
use importer::{ParsedTransaction, PreviewTransaction};

#[derive(Clone)]
struct AppState {
    db: SqlitePool,
    tx_repo: Box<dyn services::transactions::TransactionRepo>,
}

#[derive(thiserror::Error, Debug)]
enum AppError {
    #[error("{0}")]
    BadRequest(String),
    #[error("authentication required")]
    Unauthorized,
    #[error("{0}")]
    NotFound(String),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error(transparent)]
    Anyhow(#[from] anyhow::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Sqlx(_) | Self::Anyhow(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let message = self.to_string();
        (status, Json(ApiError { message })).into_response()
    }
}

#[derive(Serialize)]
struct ApiError {
    message: String,
}

#[derive(Serialize)]
struct SetupStatus {
    needs_setup: bool,
}

#[derive(Deserialize)]
struct AuthRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct UserResponse {
    id: String,
    username: String,
}

#[derive(Serialize)]
struct AuthResponse {
    user: UserResponse,
}

#[derive(Serialize, Deserialize)]
struct Category {
    id: String,
    name: String,
    kind: String,
    color: String,
}

#[derive(Deserialize)]
struct SaveCategory {
    name: String,
    kind: String,
    color: String,
}

#[derive(Serialize, Deserialize)]
struct CategoryRule {
    id: String,
    category_id: String,
    pattern: String,
    transaction_type: Option<String>,
}

#[derive(Deserialize)]
struct SaveRule {
    category_id: String,
    pattern: String,
    transaction_type: Option<String>,
}

#[derive(Serialize)]
struct ApplyRulesResponse {
    updated: usize,
}

#[derive(Serialize)]
struct ImportPreview {
    import_id: String,
    account_id: String,
    file_name: String,
    rows: Vec<PreviewTransaction>,
}

#[derive(Deserialize)]
struct ConfirmImport {
    import_id: String,
    account_id: String,
    rows: Vec<PreviewTransaction>,
}

#[derive(Serialize)]
struct ConfirmImportResponse {
    inserted: usize,
    duplicates: usize,
}

#[derive(Deserialize)]
struct TransactionFilters {
    month: Option<String>,
    category_id: Option<String>,
    transaction_type: Option<String>,
    q: Option<String>,
}

#[derive(Serialize)]
struct Transaction {
    id: String,
    txn_date: String,
    description: String,
    debit_paise: i64,
    credit_paise: i64,
    balance_paise: Option<i64>,
    currency: String,
    category_id: Option<String>,
    category_name: Option<String>,
    transaction_type: String,
}

#[derive(Deserialize)]
struct UpdateTransaction {
    txn_date: String,
    description: String,
    debit_paise: i64,
    credit_paise: i64,
    balance_paise: Option<i64>,
    category_id: Option<String>,
    transaction_type: String,
}

#[derive(Serialize)]
struct MonthlyAnalytics {
    month: String,
    expense_paise: i64,
    income_paise: i64,
    refund_paise: i64,
    transfer_paise: i64,
    net_paise: i64,
    by_category: Vec<CategorySpend>,
    recent: Vec<Transaction>,
    uncategorized: Vec<Transaction>,
}

#[derive(Serialize)]
struct CategorySpend {
    category_id: Option<String>,
    category_name: String,
    amount_paise: i64,
    transaction_count: i64,
}

#[derive(Serialize)]
struct MonthlyPoint {
    month: String,
    expense_paise: i64,
    income_paise: i64,
    refund_paise: i64,
    transfer_paise: i64,
    net_paise: i64,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let database_url =
        env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite:spend_analyser.db".to_string());
    let connect_options = SqliteConnectOptions::from_str(&database_url)?
        .create_if_missing(true)
        .foreign_keys(true);
    let db = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(connect_options)
        .await
        .with_context(|| format!("failed to connect to {database_url}"))?;
    sqlx::migrate!("./migrations").run(&db).await?;

    let tx_impl = services::transactions::SqliteTransactionRepo::new(db.clone());
    let tx_repo: Box<dyn services::transactions::TransactionRepo> = Box::new(tx_impl);
    let state = AppState { db, tx_repo };
    let app = app(state);
    // Bind address can be overridden with `BIND_ADDR`, e.g. `0.0.0.0:3000` to
    // expose the server to the network (useful when using Tailscale). Default
    // is permissive on 0.0.0.0 for local development.
    let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:3000".to_string());
    let addr: SocketAddr = bind_addr
        .parse()
        .with_context(|| format!("invalid BIND_ADDR: {}", bind_addr))?;
    tracing::info!("listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

fn app(state: AppState) -> Router {
    // Configure allowed frontend origin for dev. Set `FRONTEND_ORIGIN` to an
    // exact origin like `http://100.64.0.1:5173`, or to `*` to allow any origin
    // (convenient for local/tailnet development). If the env var is omitted
    // we default to permissive CORS for developer convenience.
    let frontend_origin_env = env::var("FRONTEND_ORIGIN").ok();
    let cors = if let Some(ref val) = frontend_origin_env {
        if val == "*" {
            // Wildcard origin: credentials cannot be true with '*'. Disable
            // credentials to avoid an invalid CORS configuration.
            CorsLayer::new()
                .allow_origin(AllowOrigin::any())
                .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
                .allow_headers([header::CONTENT_TYPE])
                .allow_credentials(false)
        } else {
            let origin = val.parse::<HeaderValue>().expect("valid FRONTEND_ORIGIN");
            CorsLayer::new()
                .allow_origin(AllowOrigin::exact(origin))
                .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
                .allow_headers([header::CONTENT_TYPE])
                .allow_credentials(true)
        }
    } else {
        // No FRONTEND_ORIGIN set — allow any origin for dev convenience but
        // disable credentials to avoid invalid CORS headers. If you need
        // cookies (sessions) from remote hosts, set `FRONTEND_ORIGIN` to the
        // exact frontend origin (e.g. `http://<TAILSCALE_IP>:5173`).
        CorsLayer::new()
            .allow_origin(AllowOrigin::any())
            .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
            .allow_headers([header::CONTENT_TYPE])
            .allow_credentials(false)
    };

    let static_dir = PathBuf::from("../frontend/dist");
    let spa =
        ServeDir::new(&static_dir).not_found_service(ServeFile::new(static_dir.join("index.html")));

    Router::new()
        .route("/api/auth/setup-status", get(setup_status))
        .route("/api/auth/setup", post(setup))
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/me", get(me))
        .route("/api/imports/preview", post(preview_import))
        .route("/api/imports/confirm", post(confirm_import))
        .route("/api/transactions", get(list_transactions))
        .route(
            "/api/transactions/{id}",
            put(update_transaction).delete(delete_transaction),
        )
        .route(
            "/api/categories",
            get(list_categories).post(create_category),
        )
        .route(
            "/api/categories/{id}",
            put(update_category).delete(delete_category),
        )
        .route("/api/categories/rules", get(list_rules).post(create_rule))
        .route("/api/categories/rules/apply", post(apply_rules))
        .route("/api/categories/rules/{id}", delete(delete_rule))
        .route("/api/analytics/monthly", get(monthly_analytics))
        .route("/api/analytics/period", get(period_analytics))
        .route("/api/analytics/series", get(period_series))
        .fallback_service(spa)
        .layer(DefaultBodyLimit::max(20 * 1024 * 1024))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn setup_status(State(state): State<AppState>) -> Result<Json<SetupStatus>, AppError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&state.db)
        .await?;
    Ok(Json(SetupStatus {
        needs_setup: count == 0,
    }))
}

async fn setup(
    State(state): State<AppState>,
    Json(payload): Json<AuthRequest>,
) -> Result<impl IntoResponse, AppError> {
    if sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
        .fetch_one(&state.db)
        .await?
        > 0
    {
        return Err(AppError::BadRequest("setup is already complete".into()));
    }
    create_user_and_session(&state.db, payload).await
}

async fn register(
    State(state): State<AppState>,
    Json(payload): Json<AuthRequest>,
) -> Result<impl IntoResponse, AppError> {
    create_user_and_session(&state.db, payload).await
}

async fn login(
    State(state): State<AppState>,
    Json(payload): Json<AuthRequest>,
) -> Result<impl IntoResponse, AppError> {
    let row = sqlx::query("SELECT id, username, password_hash FROM users WHERE username = ?")
        .bind(payload.username.trim())
        .fetch_optional(&state.db)
        .await?
        .ok_or(AppError::Unauthorized)?;
    let hash: String = row.get("password_hash");
    if !verify_password(&payload.password, &hash)? {
        return Err(AppError::Unauthorized);
    }
    let user_id: String = row.get("id");
    let headers = create_session(&state.db, &user_id).await?;
    Ok((
        headers,
        Json(AuthResponse {
            user: UserResponse {
                id: user_id,
                username: row.get("username"),
            },
        }),
    ))
}

async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AppError> {
    if let Some(token) = session_token(&headers) {
        let token_hash = hash_token(&token);
        sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
            .bind(token_hash)
            .execute(&state.db)
            .await?;
    }
    let mut response_headers = HeaderMap::new();
    response_headers.insert(
        header::SET_COOKIE,
        HeaderValue::from_static("spend_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0"),
    );
    Ok((response_headers, StatusCode::NO_CONTENT))
}

async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthResponse>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    Ok(Json(AuthResponse { user }))
}

async fn preview_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Json<ImportPreview>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let mut file_name = "statement.pdf".to_string();
    let mut bytes = Vec::new();
    let mut password: Option<String> = None;
    let mut account_name = "Primary Account".to_string();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| AppError::BadRequest(err.to_string()))?
    {
        let name = field.name().unwrap_or_default().to_string();
        match name.as_str() {
            "file" => {
                file_name = field.file_name().unwrap_or("statement.pdf").to_string();
                bytes = field
                    .bytes()
                    .await
                    .map_err(|err| AppError::BadRequest(err.to_string()))?
                    .to_vec();
            }
            "password" => {
                let value = field
                    .text()
                    .await
                    .map_err(|err| AppError::BadRequest(err.to_string()))?;
                if !value.trim().is_empty() {
                    password = Some(value);
                }
            }
            "accountName" => {
                let value = field
                    .text()
                    .await
                    .map_err(|err| AppError::BadRequest(err.to_string()))?;
                if !value.trim().is_empty() {
                    account_name = value.trim().to_string();
                }
            }
            _ => {}
        }
    }

    if bytes.is_empty() {
        return Err(AppError::BadRequest(
            "upload a PDF or spreadsheet statement".into(),
        ));
    }

    let account_id = ensure_account(&state.db, &user.id, &account_name).await?;
    let parsed = importer::parse_statement_file(&bytes, &file_name, password.as_deref())
        .map_err(|err| AppError::BadRequest(err.to_string()))?;
    let rules = load_rule_patterns(&state.db, &user.id).await?;
    let rows = parsed
        .into_iter()
        .map(|mut row| {
            let decision = classify_with_rules(
                &row.description,
                row.debit_paise,
                row.credit_paise,
                row.category_id.clone(),
                Some(row.transaction_type.clone()),
                &rules,
            );
            row.category_id = decision.category_id;
            row.transaction_type = decision.transaction_type;
            row
        })
        .collect::<Vec<_>>();

    let import_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO statement_imports (id, user_id, account_id, file_name, status, row_count) VALUES (?, ?, ?, ?, 'previewed', ?)")
        .bind(&import_id)
        .bind(&user.id)
        .bind(&account_id)
        .bind(&file_name)
        .bind(rows.len() as i64)
        .execute(&state.db)
        .await?;

    Ok(Json(ImportPreview {
        import_id,
        account_id,
        file_name,
        rows,
    }))
}

async fn confirm_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ConfirmImport>,
) -> Result<Json<ConfirmImportResponse>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let import_exists: Option<String> =
        sqlx::query_scalar("SELECT id FROM statement_imports WHERE id = ? AND user_id = ?")
            .bind(&payload.import_id)
            .bind(&user.id)
            .fetch_optional(&state.db)
            .await?;
    if import_exists.is_none() {
        return Err(AppError::NotFound("import not found".into()));
    }
    // Convert preview rows into parsed transactions
    let mut parsed_rows: Vec<ParsedTransaction> = Vec::new();
    for row in payload.rows {
        parsed_rows.push(ParsedTransaction::from_preview(row)?);
    }

    let (inserted, duplicates) = state
        .tx_repo
        .insert_parsed_transactions(&user.id, &payload.account_id, &payload.import_id, parsed_rows)
        .await?;

    sqlx::query("UPDATE statement_imports SET status = 'confirmed', row_count = ? WHERE id = ?")
        .bind(inserted as i64)
        .bind(&payload.import_id)
        .execute(&state.db)
        .await?;
    Ok(Json(ConfirmImportResponse { inserted, duplicates }))
}

async fn list_transactions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filters): Query<TransactionFilters>,
) -> Result<Json<Vec<Transaction>>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let transactions = state.tx_repo.fetch_transactions(&user.id, &filters, 500).await?;
    Ok(Json(transactions))
}

async fn update_transaction(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<UpdateTransaction>,
) -> Result<Json<Transaction>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let tx = state
        .tx_repo
        .update_transaction(&user.id, &id, &payload)
        .await?;
    Ok(Json(tx))
}

async fn delete_transaction(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, AppError> {
    let user = require_user(&state.db, &headers).await?;
    state.tx_repo.delete_transaction(&user.id, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_categories(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<Category>>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    Ok(Json(fetch_categories(&state.db, &user.id).await?))
}

async fn create_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SaveCategory>,
) -> Result<Json<Category>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    validate_category(&payload)?;
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO categories (id, user_id, name, kind, color) VALUES (?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&user.id)
        .bind(payload.name.trim())
        .bind(&payload.kind)
        .bind(&payload.color)
        .execute(&state.db)
        .await?;
    Ok(Json(Category {
        id,
        name: payload.name.trim().to_string(),
        kind: payload.kind,
        color: payload.color,
    }))
}

async fn update_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<SaveCategory>,
) -> Result<Json<Category>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    validate_category(&payload)?;
    sqlx::query("UPDATE categories SET name = ?, kind = ?, color = ? WHERE id = ? AND user_id = ?")
        .bind(payload.name.trim())
        .bind(&payload.kind)
        .bind(&payload.color)
        .bind(&id)
        .bind(&user.id)
        .execute(&state.db)
        .await?;
    Ok(Json(Category {
        id,
        name: payload.name.trim().to_string(),
        kind: payload.kind,
        color: payload.color,
    }))
}

async fn delete_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, AppError> {
    let user = require_user(&state.db, &headers).await?;
    sqlx::query("DELETE FROM categories WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<CategoryRule>>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let rows = sqlx::query(
        "SELECT id, category_id, pattern, transaction_type FROM category_rules WHERE user_id = ? ORDER BY LENGTH(pattern) DESC, pattern",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|row| CategoryRule {
                id: row.get("id"),
                category_id: row.get("category_id"),
                pattern: row.get("pattern"),
                transaction_type: row.get("transaction_type"),
            })
            .collect(),
    ))
}

async fn create_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SaveRule>,
) -> Result<Json<CategoryRule>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    if payload.pattern.trim().len() < 2 {
        return Err(AppError::BadRequest(
            "rule pattern must be at least 2 characters".into(),
        ));
    }
    if let Some(transaction_type) = &payload.transaction_type {
        validate_transaction_type(transaction_type)?;
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO category_rules (id, user_id, category_id, pattern, transaction_type) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&user.id)
    .bind(&payload.category_id)
    .bind(payload.pattern.trim().to_lowercase())
    .bind(payload.transaction_type.as_deref())
    .execute(&state.db)
    .await?;
    Ok(Json(CategoryRule {
        id,
        category_id: payload.category_id,
        pattern: payload.pattern.trim().to_lowercase(),
        transaction_type: payload.transaction_type,
    }))
}

async fn apply_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ApplyRulesResponse>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let rules = load_rule_patterns(&state.db, &user.id).await?;
    let rows = sqlx::query(
        "SELECT id, description, debit_paise, credit_paise, category_id, transaction_type FROM transactions WHERE user_id = ?",
    )
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;

    let mut updated = 0;
    for row in rows {
        let id: String = row.get("id");
        let description: String = row.get("description");
        let debit_paise: i64 = row.get("debit_paise");
        let credit_paise: i64 = row.get("credit_paise");
        let current_category_id: Option<String> = row.get("category_id");
        let current_transaction_type: String = row.get("transaction_type");
        let decision = classify_with_rules(
            &description,
            debit_paise,
            credit_paise,
            current_category_id.clone(),
            Some(current_transaction_type.clone()),
            &rules,
        );

        if decision.category_id != current_category_id
            || decision.transaction_type != current_transaction_type
        {
            sqlx::query(
                "UPDATE transactions SET category_id = ?, transaction_type = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ? AND user_id = ?",
            )
            .bind(decision.category_id)
            .bind(decision.transaction_type)
            .bind(id)
            .bind(&user.id)
            .execute(&state.db)
            .await?;
            updated += 1;
        }
    }

    Ok(Json(ApplyRulesResponse { updated }))
}

async fn delete_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, AppError> {
    let user = require_user(&state.db, &headers).await?;
    sqlx::query("DELETE FROM category_rules WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user.id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn monthly_analytics(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(filters): Query<TransactionFilters>,
) -> Result<Json<MonthlyAnalytics>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let month = filters.month.clone().unwrap_or_else(|| {
        let now = Utc::now().date_naive();
        format!("{:04}-{:02}", now.year(), now.month())
    });
    let (start, end) = month_bounds(&month)?;
    let summary = sqlx::query(
        "SELECT
            COALESCE(SUM(CASE WHEN transaction_type = 'expense' THEN debit_paise ELSE 0 END), 0) expense,
            COALESCE(SUM(CASE WHEN transaction_type = 'income' THEN credit_paise ELSE 0 END), 0) income,
            COALESCE(SUM(CASE WHEN transaction_type = 'refund' THEN credit_paise ELSE 0 END), 0) refund,
            COALESCE(SUM(CASE WHEN transaction_type = 'transfer' THEN debit_paise + credit_paise ELSE 0 END), 0) transfer_amount
         FROM transactions WHERE user_id = ? AND txn_date >= ? AND txn_date < ?"
    )
        .bind(&user.id)
        .bind(start.to_string())
        .bind(end.to_string())
        .fetch_one(&state.db)
        .await?;

    let category_rows = sqlx::query(
        "SELECT t.category_id, COALESCE(c.name, 'Uncategorized') category_name, SUM(t.debit_paise) amount, COUNT(*) count
         FROM transactions t
         LEFT JOIN categories c ON c.id = t.category_id
         WHERE t.user_id = ? AND t.txn_date >= ? AND t.txn_date < ? AND t.transaction_type = 'expense'
         GROUP BY t.category_id, c.name
         ORDER BY amount DESC"
    )
        .bind(&user.id)
        .bind(start.to_string())
        .bind(end.to_string())
        .fetch_all(&state.db)
        .await?;

    let recent_filters = TransactionFilters {
        month: Some(month.clone()),
        category_id: None,
        transaction_type: None,
        q: None,
    };
    let recent = fetch_transactions(&state.db, &user.id, &recent_filters, 8).await?;
    let uncategorized = fetch_uncategorized_expenses(&state.db, &user.id, &start, &end, 12).await?;
    let expense_paise: i64 = summary.get("expense");
    let income_paise: i64 = summary.get("income");
    let refund_paise: i64 = summary.get("refund");
    let transfer_paise: i64 = summary.get("transfer_amount");
    Ok(Json(MonthlyAnalytics {
        month,
        expense_paise,
        income_paise,
        refund_paise,
        transfer_paise,
        net_paise: income_paise + refund_paise - expense_paise,
        by_category: category_rows
            .into_iter()
            .map(|row| CategorySpend {
                category_id: row.get("category_id"),
                category_name: row.get("category_name"),
                amount_paise: row.get("amount"),
                transaction_count: row.get("count"),
            })
            .collect(),
        recent,
        uncategorized,
    }))
}

async fn period_analytics(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<MonthlyAnalytics>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let start_month = params.get("start").ok_or_else(|| AppError::BadRequest("start month required (YYYY-MM)".into()))?;
    let end_month = params.get("end").ok_or_else(|| AppError::BadRequest("end month required (YYYY-MM)".into()))?;
    let (start, _) = month_bounds(start_month)?;
    let (_, end_exclusive) = month_bounds(end_month)?;

    let summary = sqlx::query(
        "SELECT
            COALESCE(SUM(CASE WHEN transaction_type = 'expense' THEN debit_paise ELSE 0 END), 0) expense,
            COALESCE(SUM(CASE WHEN transaction_type = 'income' THEN credit_paise ELSE 0 END), 0) income,
            COALESCE(SUM(CASE WHEN transaction_type = 'refund' THEN credit_paise ELSE 0 END), 0) refund,
            COALESCE(SUM(CASE WHEN transaction_type = 'transfer' THEN debit_paise + credit_paise ELSE 0 END), 0) transfer_amount
         FROM transactions WHERE user_id = ? AND txn_date >= ? AND txn_date < ?"
    )
        .bind(&user.id)
        .bind(start.to_string())
        .bind(end_exclusive.to_string())
        .fetch_one(&state.db)
        .await?;

    let category_rows = sqlx::query(
        "SELECT t.category_id, COALESCE(c.name, 'Uncategorized') category_name, SUM(t.debit_paise) amount, COUNT(*) count
         FROM transactions t
         LEFT JOIN categories c ON c.id = t.category_id
         WHERE t.user_id = ? AND t.txn_date >= ? AND t.txn_date < ? AND t.transaction_type = 'expense'
         GROUP BY t.category_id, c.name
         ORDER BY amount DESC"
    )
        .bind(&user.id)
        .bind(start.to_string())
        .bind(end_exclusive.to_string())
        .fetch_all(&state.db)
        .await?;

    let recent = {
        let rows = sqlx::query(
            "SELECT t.id, t.txn_date, t.description, t.debit_paise, t.credit_paise, t.balance_paise, t.currency, t.category_id, c.name category_name, t.transaction_type
             FROM transactions t
             LEFT JOIN categories c ON c.id = t.category_id
             WHERE t.user_id = ? AND t.txn_date >= ? AND t.txn_date < ?
             ORDER BY t.txn_date DESC, t.created_at DESC
             LIMIT 8"
        )
            .bind(&user.id)
            .bind(start.to_string())
            .bind(end_exclusive.to_string())
            .fetch_all(&state.db)
            .await?;
        rows.into_iter().map(row_to_transaction).collect::<Vec<_>>()
    };

    let uncategorized = fetch_uncategorized_expenses(&state.db, &user.id, &start, &end_exclusive, 12).await?;
    let expense_paise: i64 = summary.get("expense");
    let income_paise: i64 = summary.get("income");
    let refund_paise: i64 = summary.get("refund");
    let transfer_paise: i64 = summary.get("transfer_amount");

    Ok(Json(MonthlyAnalytics {
        month: format!("{}..{}", start_month, end_month),
        expense_paise,
        income_paise,
        refund_paise,
        transfer_paise,
        net_paise: income_paise + refund_paise - expense_paise,
        by_category: category_rows
            .into_iter()
            .map(|row| CategorySpend {
                category_id: row.get("category_id"),
                category_name: row.get("category_name"),
                amount_paise: row.get("amount"),
                transaction_count: row.get("count"),
            })
            .collect(),
        recent,
        uncategorized,
    }))
}

async fn period_series(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Vec<MonthlyPoint>>, AppError> {
    let user = require_user(&state.db, &headers).await?;
    let start_month = params.get("start").ok_or_else(|| AppError::BadRequest("start month required (YYYY-MM)".into()))?;
    let end_month = params.get("end").ok_or_else(|| AppError::BadRequest("end month required (YYYY-MM)".into()))?;
    let (mut current, _) = month_bounds(start_month)?;
    let (_, end_exclusive) = month_bounds(end_month)?;

    let mut points: Vec<MonthlyPoint> = Vec::new();
    while current < end_exclusive {
        let next_month = if current.month() == 12 {
            NaiveDate::from_ymd_opt(current.year() + 1, 1, 1).unwrap()
        } else {
            NaiveDate::from_ymd_opt(current.year(), current.month() + 1, 1).unwrap()
        };

        let summary = sqlx::query(
            "SELECT
                COALESCE(SUM(CASE WHEN transaction_type = 'expense' THEN debit_paise ELSE 0 END), 0) expense,
                COALESCE(SUM(CASE WHEN transaction_type = 'income' THEN credit_paise ELSE 0 END), 0) income,
                COALESCE(SUM(CASE WHEN transaction_type = 'refund' THEN credit_paise ELSE 0 END), 0) refund,
                COALESCE(SUM(CASE WHEN transaction_type = 'transfer' THEN debit_paise + credit_paise ELSE 0 END), 0) transfer_amount
             FROM transactions WHERE user_id = ? AND txn_date >= ? AND txn_date < ?"
        )
            .bind(&user.id)
            .bind(current.to_string())
            .bind(next_month.to_string())
            .fetch_one(&state.db)
            .await?;

        let expense_paise: i64 = summary.get("expense");
        let income_paise: i64 = summary.get("income");
        let refund_paise: i64 = summary.get("refund");
        let transfer_paise: i64 = summary.get("transfer_amount");
        points.push(MonthlyPoint {
            month: format!("{:04}-{:02}", current.year(), current.month()),
            expense_paise,
            income_paise,
            refund_paise,
            transfer_paise,
            net_paise: income_paise + refund_paise - expense_paise,
        });

        current = next_month;
    }
    Ok(Json(points))
}

fn validate_credentials(payload: &AuthRequest) -> Result<(), AppError> {
    if payload.username.trim().len() < 3 {
        return Err(AppError::BadRequest(
            "username must be at least 3 characters".into(),
        ));
    }
    if payload.password.len() < 8 {
        return Err(AppError::BadRequest(
            "password must be at least 8 characters".into(),
        ));
    }
    Ok(())
}

async fn create_user_and_session(
    db: &SqlitePool,
    payload: AuthRequest,
) -> Result<(HeaderMap, Json<AuthResponse>), AppError> {
    validate_credentials(&payload)?;
    let username = payload.username.trim().to_string();
    let existing_user: Option<String> =
        sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
            .bind(&username)
            .fetch_optional(db)
            .await?;
    if existing_user.is_some() {
        return Err(AppError::BadRequest("username is already taken".into()));
    }

    let user_id = Uuid::new_v4().to_string();
    let password_hash = hash_password(&payload.password)?;
    sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, ?)")
        .bind(&user_id)
        .bind(&username)
        .bind(password_hash)
        .execute(db)
        .await?;
    seed_defaults(db, &user_id).await?;
    let headers = create_session(db, &user_id).await?;
    Ok((
        headers,
        Json(AuthResponse {
            user: UserResponse {
                id: user_id,
                username,
            },
        }),
    ))
}

async fn create_session(db: &SqlitePool, user_id: &str) -> Result<HeaderMap, AppError> {
    let token = new_session_token();
    let token_hash = hash_token(&token);
    let expires_at = Utc::now() + Duration::days(30);
    sqlx::query("INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, ?)")
        .bind(token_hash)
        .bind(user_id)
        .bind(expires_at.to_rfc3339())
        .execute(db)
        .await?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&format!(
            "spend_session={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000"
        ))
        .map_err(|err| AppError::BadRequest(err.to_string()))?,
    );
    Ok(headers)
}

async fn require_user(db: &SqlitePool, headers: &HeaderMap) -> Result<UserResponse, AppError> {
    let token = session_token(headers).ok_or(AppError::Unauthorized)?;
    let token_hash = hash_token(&token);
    let now = Utc::now().to_rfc3339();
    let row = sqlx::query(
        "SELECT u.id, u.username FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ? AND s.expires_at > ?"
    )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(db)
        .await?
        .ok_or(AppError::Unauthorized)?;
    Ok(UserResponse {
        id: row.get("id"),
        username: row.get("username"),
    })
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    cookie.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == "spend_session").then(|| value.to_string())
    })
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

async fn seed_defaults(db: &SqlitePool, user_id: &str) -> Result<(), AppError> {
    let defaults = [
        (
            "Food",
            "expense",
            "#E76F51",
            ["swiggy", "zomato", "restaurant", "cafe"].as_slice(),
        ),
        (
            "Groceries",
            "expense",
            "#2A9D8F",
            ["grocery", "supermarket", "dmart", "bigbasket"].as_slice(),
        ),
        (
            "Transport",
            "expense",
            "#457B9D",
            ["uber", "ola", "metro", "fuel", "petrol"].as_slice(),
        ),
        (
            "Shopping",
            "expense",
            "#B56576",
            ["amazon", "flipkart", "myntra"].as_slice(),
        ),
        (
            "Bills",
            "expense",
            "#6D597A",
            ["electricity", "airtel", "jio", "recharge", "bill"].as_slice(),
        ),
        (
            "Salary",
            "income",
            "#588157",
            ["salary", "payroll"].as_slice(),
        ),
        (
            "Transfer",
            "transfer",
            "#6C757D",
            ["self transfer", "account transfer"].as_slice(),
        ),
    ];
    for (name, kind, color, patterns) in defaults {
        let category_id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO categories (id, user_id, name, kind, color) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&category_id)
        .bind(user_id)
        .bind(name)
        .bind(kind)
        .bind(color)
        .execute(db)
        .await?;
        for pattern in patterns {
            sqlx::query("INSERT INTO category_rules (id, user_id, category_id, pattern, transaction_type) VALUES (?, ?, ?, ?, ?)")
                .bind(Uuid::new_v4().to_string())
                .bind(user_id)
                .bind(&category_id)
                .bind(pattern)
                .bind(kind)
                .execute(db)
                .await?;
        }
    }
    Ok(())
}

async fn ensure_account(db: &SqlitePool, user_id: &str, name: &str) -> Result<String, AppError> {
    if let Some(id) =
        sqlx::query_scalar::<_, String>("SELECT id FROM accounts WHERE user_id = ? AND name = ?")
            .bind(user_id)
            .bind(name)
            .fetch_optional(db)
            .await?
    {
        return Ok(id);
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO accounts (id, user_id, name) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(user_id)
        .bind(name)
        .execute(db)
        .await?;
    Ok(id)
}

#[derive(Debug, Clone)]
struct RulePattern {
    pattern: String,
    category_id: String,
    transaction_type: Option<String>,
}

#[derive(Debug, Clone)]
struct RuleDecision {
    category_id: Option<String>,
    transaction_type: String,
}

async fn load_rule_patterns(db: &SqlitePool, user_id: &str) -> Result<Vec<RulePattern>, AppError> {
    let rows = sqlx::query(
        "SELECT category_id, pattern, transaction_type FROM category_rules WHERE user_id = ? ORDER BY LENGTH(pattern) DESC, pattern",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| RulePattern {
            pattern: row.get("pattern"),
            category_id: row.get("category_id"),
            transaction_type: row.get("transaction_type"),
        })
        .collect())
}

fn classify_with_rules(
    description: &str,
    debit_paise: i64,
    credit_paise: i64,
    current_category_id: Option<String>,
    current_transaction_type: Option<String>,
    rules: &[RulePattern],
) -> RuleDecision {
    let lower = description.to_lowercase();
    let fallback_type = current_transaction_type
        .unwrap_or_else(|| importer::classify_type(debit_paise, credit_paise, description));
    if let Some(rule) = rules.iter().find(|rule| lower.contains(&rule.pattern)) {
        return RuleDecision {
            category_id: Some(rule.category_id.clone()),
            transaction_type: rule
                .transaction_type
                .clone()
                .unwrap_or_else(|| fallback_type.clone()),
        };
    }

    RuleDecision {
        category_id: current_category_id,
        transaction_type: importer::classify_type(debit_paise, credit_paise, description),
    }
}

fn duplicate_hash(user_id: &str, account_id: &str, txn: &ParsedTransaction) -> String {
    let input = format!(
        "{}|{}|{}|{}|{}|{}",
        user_id,
        account_id,
        txn.txn_date,
        txn.description.to_lowercase(),
        txn.debit_paise,
        txn.credit_paise
    );
    hex::encode(Sha256::digest(input.as_bytes()))
}

async fn fetch_categories(db: &SqlitePool, user_id: &str) -> Result<Vec<Category>, AppError> {
    let rows = sqlx::query(
        "SELECT id, name, kind, color FROM categories WHERE user_id = ? ORDER BY kind, name",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Category {
            id: row.get("id"),
            name: row.get("name"),
            kind: row.get("kind"),
            color: row.get("color"),
        })
        .collect())
}

fn validate_category(payload: &SaveCategory) -> Result<(), AppError> {
    if payload.name.trim().len() < 2 {
        return Err(AppError::BadRequest(
            "category name must be at least 2 characters".into(),
        ));
    }
    if !["expense", "income", "transfer"].contains(&payload.kind.as_str()) {
        return Err(AppError::BadRequest(
            "category kind must be expense, income, or transfer".into(),
        ));
    }
    Ok(())
}

fn validate_transaction_type(transaction_type: &str) -> Result<(), AppError> {
    if !["expense", "income", "refund", "transfer"].contains(&transaction_type) {
        return Err(AppError::BadRequest(
            "transaction type must be expense, income, refund, or transfer".into(),
        ));
    }
    Ok(())
}

async fn fetch_transactions(
    db: &SqlitePool,
    user_id: &str,
    filters: &TransactionFilters,
    limit: i64,
) -> Result<Vec<Transaction>, AppError> {
    let mut where_parts = vec!["t.user_id = ?".to_string()];
    let mut args: Vec<String> = vec![user_id.to_string()];
    if let Some(month) = &filters.month {
        let (start, end) = month_bounds(month)?;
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
    let rows = query.fetch_all(db).await?;
    Ok(rows.into_iter().map(row_to_transaction).collect())
}

async fn fetch_transaction(
    db: &SqlitePool,
    user_id: &str,
    id: &str,
) -> Result<Json<Transaction>, AppError> {
    let row = sqlx::query(
        "SELECT t.id, t.txn_date, t.description, t.debit_paise, t.credit_paise, t.balance_paise, t.currency, t.category_id, c.name category_name, t.transaction_type
         FROM transactions t
         LEFT JOIN categories c ON c.id = t.category_id
         WHERE t.user_id = ? AND t.id = ?"
    )
        .bind(user_id)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or(AppError::NotFound("transaction not found".into()))?;
    Ok(Json(row_to_transaction(row)))
}

async fn fetch_uncategorized_expenses(
    db: &SqlitePool,
    user_id: &str,
    start: &NaiveDate,
    end: &NaiveDate,
    limit: i64,
) -> Result<Vec<Transaction>, AppError> {
    let rows = sqlx::query(
        "SELECT t.id, t.txn_date, t.description, t.debit_paise, t.credit_paise, t.balance_paise, t.currency, t.category_id, c.name category_name, t.transaction_type
         FROM transactions t
         LEFT JOIN categories c ON c.id = t.category_id
         WHERE t.user_id = ? AND t.txn_date >= ? AND t.txn_date < ? AND t.transaction_type = 'expense' AND t.category_id IS NULL
         ORDER BY t.txn_date DESC, t.created_at DESC
         LIMIT ?",
    )
    .bind(user_id)
    .bind(start.to_string())
    .bind(end.to_string())
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(row_to_transaction).collect())
}

fn row_to_transaction(row: sqlx::sqlite::SqliteRow) -> Transaction {
    Transaction {
        id: row.get("id"),
        txn_date: row.get("txn_date"),
        description: row.get("description"),
        debit_paise: row.get("debit_paise"),
        credit_paise: row.get("credit_paise"),
        balance_paise: row.get("balance_paise"),
        currency: row.get("currency"),
        category_id: row.get("category_id"),
        category_name: row.get("category_name"),
        transaction_type: row.get("transaction_type"),
    }
}

fn month_bounds(month: &str) -> Result<(NaiveDate, NaiveDate), AppError> {
    let start = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d")
        .map_err(|_| AppError::BadRequest("month must be YYYY-MM".into()))?;
    let end = if start.month() == 12 {
        NaiveDate::from_ymd_opt(start.year() + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(start.year(), start.month() + 1, 1).unwrap()
    };
    Ok((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_for_same_transaction() {
        let txn = ParsedTransaction {
            txn_date: NaiveDate::from_ymd_opt(2026, 5, 10).unwrap(),
            description: "UPI Grocery".into(),
            debit_paise: 12345,
            credit_paise: 0,
            balance_paise: Some(500000),
            category_id: None,
            transaction_type: "expense".into(),
            source_line: Some("line".into()),
        };
        assert_eq!(
            duplicate_hash("u1", "a1", &txn),
            duplicate_hash("u1", "a1", &txn)
        );
    }

    #[test]
    fn month_bounds_advances_december() {
        let (start, end) = month_bounds("2026-12").unwrap();
        assert_eq!(start.to_string(), "2026-12-01");
        assert_eq!(end.to_string(), "2027-01-01");
    }
}
