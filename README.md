# Rust Monthly Spend Analyser

A local-first Rust API + React app for importing Indian bank statement PDFs, reviewing extracted transactions, storing them in SQLite, and analysing monthly spends.

## Prerequisites

- Rust 1.92+
- Node.js 25+
- npm 11+
- SQLite is embedded through `sqlx`

## Development

```powershell
# Backend
cd backend
$env:DATABASE_URL="sqlite:spend_analyser.db"
cargo run

# Frontend, in another terminal
cd frontend
npm install
npm run dev
```

The backend listens on `http://127.0.0.1:3000` and the frontend dev server proxies `/api` requests to it.

## Accessing the dev servers over Tailscale / local network

If you have Tailscale running, you can access the frontend and backend from other devices on your tailnet. The changes in this repo make the dev servers bind to all interfaces and allow a configurable CORS origin and proxy target.

- Start the backend bound to all interfaces (default) and optionally restrict CORS with `FRONTEND_ORIGIN`:

```powershell
# on the machine running the app (PowerShell)
$env:BIND_ADDR = "0.0.0.0:3000"            # optional, default is 0.0.0.0:3000
$env:FRONTEND_ORIGIN = "*"                 # or set to "http://<TAILSCALE_IP>:5173" for stricter CORS
cd backend
cargo run
```

- Start the frontend dev server (binds to all interfaces by default):

```powershell
# on the same machine
cd frontend
npm install
npm run dev
```

Now on another device in your tailnet, open `http://<TAILSCALE_IP>:5173` (replace `<TAILSCALE_IP>` with the IP shown by `tailscale ip -4` on the host). The frontend will proxy `/api` requests back to the backend on the host. If you prefer more restrictive CORS, set `FRONTEND_ORIGIN` to the frontend origin `http://<TAILSCALE_IP>:5173` before starting the backend.

## First Login

Open the frontend and create the first local user. After one user exists, setup is closed and you can sign in normally.

## Statement Import

V1 supports selectable-text PDFs plus `.xls` and `.xlsx` account statement exports. PDF passwords can be provided during upload but are never stored. Spreadsheet imports do not need passwords. Scanned/image-only PDFs are rejected with a clear error.

## Features (current)

- Default debit classification: debit transactions are treated as `expense` by default unless a user rule overrides this behavior. This makes initial imports more useful without extra editing.
- Create rule from transaction: transaction rows expose a "create rule" action that opens an inline rule composer pre-filled with a suggested keyword, type, and category.
- Uncategorized review queue: dashboard analytics include an uncategorized review queue (up to 12 recent uncategorized expenses for the selected month) so you can quickly assign categories or create rules.
 - Multi-month view and trend: the dashboard supports aggregating across multi-month windows (Last 3 months or a custom start/end month range) and shows a compact month-by-month expense trend chart for the selected window.

## Future / Planned Improvements

- Bulk rule suggestions based on merchant clusters and fuzzy matching.
- Smarter importer heuristics for split rows and multi-line descriptions.
- Import dry-run with suggested category assignments and confidence scores.
- Mobile-friendly responsive layout and accessibility improvements.
- CSV export of monthly analytics and category reports.

If you'd like me to implement any of the future items next, tell me which to prioritise and I can scaffold the work.
