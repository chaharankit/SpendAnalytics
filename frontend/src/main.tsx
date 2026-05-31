import React, { useEffect, useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  BarChart3,
  Check,
  Edit3,
  Eye,
  FileUp,
  LogOut,
  Plus,
  RefreshCcw,
  Save,
  Search,
  Trash2,
  Upload
} from "lucide-react";
import "./styles.css";
import { currentMonth, formatMoney } from "./utils";

type User = {
  id: string;
  username: string;
};

type TransactionType = "expense" | "income" | "refund" | "transfer";

type Category = {
  id: string;
  name: string;
  kind: "expense" | "income" | "transfer";
  color: string;
};

type CategoryRule = {
  id: string;
  category_id: string;
  pattern: string;
  transaction_type: TransactionType | null;
};

type Transaction = {
  id: string;
  txn_date: string;
  description: string;
  debit_paise: number;
  credit_paise: number;
  balance_paise: number | null;
  currency: string;
  category_id: string | null;
  category_name: string | null;
  transaction_type: TransactionType;
};

type PreviewTransaction = Omit<Transaction, "id" | "currency" | "category_name"> & {
  source_line?: string | null;
};

type MonthlyAnalytics = {
  month: string;
  expense_paise: number;
  income_paise: number;
  refund_paise: number;
  transfer_paise: number;
  net_paise: number;
  by_category: Array<{
    category_id: string | null;
    category_name: string;
    amount_paise: number;
    transaction_count: number;
  }>;
  recent: Transaction[];
  uncategorized: Transaction[];
};

type ImportPreview = {
  import_id: string;
  account_id: string;
  file_name: string;
  rows: PreviewTransaction[];
};

type RuleDraft = {
  pattern: string;
  transaction_type: TransactionType;
  category_id: string;
};

type View = "dashboard" | "upload" | "transactions" | "categories";

const transactionTypes = ["expense", "income", "refund", "transfer"] as const;

function App() {
  const [user, setUser] = useState<User | null>(null);
  const [needsSetup, setNeedsSetup] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [view, setView] = useState<View>("dashboard");
  const [categories, setCategories] = useState<Category[]>([]);
  const [rules, setRules] = useState<CategoryRule[]>([]);
  const [transactions, setTransactions] = useState<Transaction[]>([]);
  const [analytics, setAnalytics] = useState<MonthlyAnalytics | null>(null);
  const [month, setMonth] = useState(currentMonth());
  const [analyticsRange, setAnalyticsRange] = useState<"month" | "last3" | "range">("month");
  const [rangeStart, setRangeStart] = useState(currentMonth());
  const [rangeEnd, setRangeEnd] = useState(currentMonth());
  const [series, setSeries] = useState<Array<{ month: string; expense_paise: number; income_paise: number; refund_paise: number; transfer_paise: number; net_paise: number; }> | null>(null);
  const [query, setQuery] = useState("");

  useEffect(() => {
    bootstrap();
  }, []);

  useEffect(() => {
    if (user) {
      refreshData();
    }
  }, [user, month, analyticsRange, rangeStart, rangeEnd]);

  async function bootstrap() {
    setLoading(true);
    try {
      const setupStatus = await api<{ needs_setup: boolean }>("/api/auth/setup-status");
      setNeedsSetup(setupStatus.needs_setup);
      if (!setupStatus.needs_setup) {
        const me = await api<{ user: User }>("/api/auth/me");
        setUser(me.user);
      }
    } catch {
      setUser(null);
    } finally {
      setLoading(false);
    }
  }

  async function refreshData() {
    // compute start/end depending on selected range
    let startParam = month;
    let endParam = month;
    if (analyticsRange === "last3") {
      const [year, mon] = month.split("-").map(Number);
      endParam = month;
      let startYear = year;
      let startMonth = mon - 2;
      while (startMonth <= 0) {
        startMonth += 12;
        startYear -= 1;
      }
      startParam = `${startYear.toString().padStart(4, "0")}-${startMonth.toString().padStart(2, "0")}`;
    } else if (analyticsRange === "range") {
      startParam = rangeStart;
      endParam = rangeEnd;
    }

    const analyticsPromise = api<MonthlyAnalytics>(`/api/analytics/period?start=${startParam}&end=${endParam}`);
    const seriesPromise = api<Array<{ month: string; expense_paise: number; income_paise: number; refund_paise: number; transfer_paise: number; net_paise: number; }>>(`/api/analytics/series?start=${startParam}&end=${endParam}`);

    const [categoryList, ruleList, analyticsData, txs, seriesData] = await Promise.all([
      api<Category[]>("/api/categories"),
      api<CategoryRule[]>("/api/categories/rules"),
      analyticsPromise,
      api<Transaction[]>(`/api/transactions?month=${month}`),
      seriesPromise
    ]);
    setCategories(categoryList);
    setRules(ruleList);
    setAnalytics(analyticsData);
    setTransactions(txs);
    setSeries(seriesData || null);
  }

  async function logout() {
    await api("/api/auth/logout", { method: "POST" });
    setUser(null);
  }

  const filteredTransactions = useMemo(() => {
    const lower = query.toLowerCase();
    return transactions.filter((tx) => tx.description.toLowerCase().includes(lower));
  }, [transactions, query]);

  if (loading) {
    return <main className="screen center">Loading spend analyser...</main>;
  }

  if (!user) {
    return (
      <AuthScreen
        needsSetup={needsSetup}
        onAuthed={(nextUser) => {
          setUser(nextUser);
          setNeedsSetup(false);
        }}
        onError={setError}
        error={error}
      />
    );
  }

  return (
    <main className="app-shell">
      <aside className="sidebar" aria-label="Main navigation">
        <div>
          <div className="brand">
            <BarChart3 size={24} />
            <span>Spend Analyser</span>
          </div>
          <nav>
            <NavButton active={view === "dashboard"} onClick={() => setView("dashboard")} icon={<BarChart3 size={18} />} label="Dashboard" />
            <NavButton active={view === "upload"} onClick={() => setView("upload")} icon={<FileUp size={18} />} label="Upload" />
            <NavButton active={view === "transactions"} onClick={() => setView("transactions")} icon={<Search size={18} />} label="Transactions" />
            <NavButton active={view === "categories"} onClick={() => setView("categories")} icon={<Edit3 size={18} />} label="Categories" />
          </nav>
        </div>
        <button className="ghost-button" onClick={logout} title="Log out">
          <LogOut size={18} />
          <span>{user.username}</span>
        </button>
      </aside>

      <section className="workspace">
        <header className="topbar">
          <div>
            <h1>{titleFor(view)}</h1>
            <p>{subtitleFor(view)}</p>
          </div>
          <div className="toolbar">
            <label>
              View
              <select value={analyticsRange} onChange={(e) => setAnalyticsRange(e.target.value as any)}>
                <option value="month">Single month</option>
                <option value="last3">Last 3 months</option>
                <option value="range">Custom range</option>
              </select>
            </label>
            {analyticsRange === "range" ? (
              <>
                <label>
                  Start
                  <input type="month" value={rangeStart} onChange={(event) => setRangeStart(event.target.value)} />
                </label>
                <label>
                  End
                  <input type="month" value={rangeEnd} onChange={(event) => setRangeEnd(event.target.value)} />
                </label>
              </>
            ) : (
              <label>
                Month
                <input type="month" value={month} onChange={(event) => setMonth(event.target.value)} />
              </label>
            )}
            <button className="icon-button" onClick={refreshData} title="Refresh data">
              <RefreshCcw size={18} />
            </button>
          </div>
        </header>

        {view === "dashboard" && analytics && <Dashboard analytics={analytics} categories={categories} series={series} onChanged={refreshData} />}
        {view === "upload" && <UploadView categories={categories} onImported={refreshData} />}
        {view === "transactions" && (
          <TransactionsView
            transactions={filteredTransactions}
            categories={categories}
            query={query}
            onQuery={setQuery}
            onChanged={refreshData}
          />
        )}
        {view === "categories" && <CategoriesView categories={categories} rules={rules} onChanged={refreshData} />}
      </section>
    </main>
  );
}

function AuthScreen(props: {
  needsSetup: boolean;
  error: string;
  onAuthed: (user: User) => void;
  onError: (error: string) => void;
}) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [mode, setMode] = useState<"login" | "register">(props.needsSetup ? "register" : "login");
  const [busy, setBusy] = useState(false);
  const isRegistering = mode === "register";

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    setBusy(true);
    props.onError("");
    try {
      const path = props.needsSetup ? "/api/auth/setup" : isRegistering ? "/api/auth/register" : "/api/auth/login";
      const response = await api<{ user: User }>(path, {
        method: "POST",
        body: JSON.stringify({ username, password })
      });
      props.onAuthed(response.user);
    } catch (err) {
      props.onError(err instanceof Error ? err.message : "Sign in failed");
    } finally {
      setBusy(false);
    }
  }

  return (
    <main className="screen auth-screen">
      <form className="auth-panel" onSubmit={submit}>
        <div className="brand large">
          <BarChart3 size={30} />
          <span>Spend Analyser</span>
        </div>
        <h1>{isRegistering ? "Create local account" : "Welcome back"}</h1>
        <label>
          Username
          <input value={username} onChange={(event) => setUsername(event.target.value)} minLength={3} required autoFocus />
        </label>
        <label>
          Password
          <input type="password" value={password} onChange={(event) => setPassword(event.target.value)} minLength={8} required />
        </label>
        {props.error && <p className="error">{props.error}</p>}
        <button className="primary-button" type="submit" disabled={busy}>
          <Check size={18} />
          {isRegistering ? "Create account" : "Sign in"}
        </button>
        {!props.needsSetup && (
          <button
            className="auth-switch"
            type="button"
            onClick={() => {
              props.onError("");
              setMode(isRegistering ? "login" : "register");
            }}
          >
            {isRegistering ? "Use an existing account" : "Create another account"}
          </button>
        )}
      </form>
    </main>
  );
}

function Dashboard({ analytics, categories, series, onChanged }: { analytics: MonthlyAnalytics; categories: Category[]; series?: Array<{ month: string; expense_paise: number; income_paise: number; refund_paise: number; transfer_paise: number; net_paise: number; }> | null; onChanged: () => Promise<void> }) {
  const [ruleDraft, setRuleDraft] = useState<RuleDraft | null>(null);
  const [ruleMessage, setRuleMessage] = useState("");
  const maxCategory = Math.max(1, ...analytics.by_category.map((item) => item.amount_paise));
  return (
    <div className="view-stack">
      {series && series.length > 0 && (
        <section className="panel">
          <h2>Trend</h2>
          <TimeSeriesChart series={series} />
        </section>
      )}
      <section className="metric-grid">
        <Metric label="Expenses" value={formatMoney(analytics.expense_paise)} tone="danger" />
        <Metric label="Income" value={formatMoney(analytics.income_paise)} tone="success" />
        <Metric label="Refunds" value={formatMoney(analytics.refund_paise)} tone="neutral" />
        <Metric label="Net" value={formatMoney(analytics.net_paise)} tone={analytics.net_paise >= 0 ? "success" : "danger"} />
      </section>
      <section className="split-layout">
        <div className="panel">
          <h2>Spend by category</h2>
          <div className="category-bars">
            {analytics.by_category.length === 0 && <EmptyState message="No expenses in this month yet." />}
            {analytics.by_category.map((item) => {
              const category = categories.find((candidate) => candidate.id === item.category_id);
              return (
                <div className="bar-row" key={item.category_id ?? "uncategorized"}>
                  <span>{item.category_name}</span>
                  <div className="bar-track">
                    <div
                      className="bar-fill"
                      style={{
                        width: `${Math.max(5, (item.amount_paise / maxCategory) * 100)}%`,
                        backgroundColor: category?.color ?? "#64748b"
                      }}
                    />
                  </div>
                  <strong>{formatMoney(item.amount_paise)}</strong>
                </div>
              );
            })}
          </div>
        </div>
        <div className="panel">
          <h2>Recent cashflow</h2>
          <TransactionTable transactions={analytics.recent} categories={categories} compact />
        </div>
      </section>
      <section className="panel wide">
        <div className="panel-header">
          <div>
            <h2>Uncategorized review</h2>
            <p>{analytics.uncategorized.length} expenses need a category this month.</p>
          </div>
        </div>
        {ruleDraft && (
          <RuleComposer
            draft={ruleDraft}
            categories={categories}
            onCancel={() => setRuleDraft(null)}
            onCreated={async (message) => {
              setRuleDraft(null);
              setRuleMessage(message);
              await onChanged();
            }}
          />
        )}
        {ruleMessage && <p className="notice">{ruleMessage}</p>}
        <TransactionTable
          transactions={analytics.uncategorized}
          categories={categories}
          onChanged={onChanged}
          onCreateRule={(tx) => {
            setRuleMessage("");
            setRuleDraft(createRuleDraft(tx, categories));
          }}
        />
      </section>
    </div>
  );
}

function UploadView({ categories, onImported }: { categories: Category[]; onImported: () => Promise<void> }) {
  const [file, setFile] = useState<File | null>(null);
  const [password, setPassword] = useState("");
  const [accountName, setAccountName] = useState("Primary Account");
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");

  async function previewUpload(event: React.FormEvent) {
    event.preventDefault();
    if (!file) return;
    setBusy(true);
    setMessage("");
    const form = new FormData();
    form.append("file", file);
    form.append("password", password);
    form.append("accountName", accountName);
    try {
      setPreview(await api<ImportPreview>("/api/imports/preview", { method: "POST", body: form }));
    } catch (err) {
      setMessage(err instanceof Error ? err.message : "Could not parse statement");
    } finally {
      setBusy(false);
    }
  }

  async function confirmImport() {
    if (!preview) return;
    setBusy(true);
    const response = await api<{ inserted: number; duplicates: number }>("/api/imports/confirm", {
      method: "POST",
      body: JSON.stringify({
        import_id: preview.import_id,
        account_id: preview.account_id,
        rows: preview.rows
      })
    });
    setMessage(`Imported ${response.inserted} transactions, skipped ${response.duplicates} duplicates.`);
    setPreview(null);
    setFile(null);
    await onImported();
    setBusy(false);
  }

  function updateRow(index: number, patch: Partial<PreviewTransaction>) {
    setPreview((current) => {
      if (!current) return current;
      const rows = current.rows.map((row, rowIndex) => (rowIndex === index ? { ...row, ...patch } : row));
      return { ...current, rows };
    });
  }

  return (
    <div className="view-stack">
      <form className="upload-band" onSubmit={previewUpload}>
        <label>
          Account name
          <input value={accountName} onChange={(event) => setAccountName(event.target.value)} />
        </label>
        <label>
          PDF password
          <input type="password" value={password} onChange={(event) => setPassword(event.target.value)} placeholder="Optional" />
        </label>
        <label>
          Statement file
          <input type="file" accept=".pdf,.xls,.xlsx,application/pdf,application/vnd.ms-excel,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" onChange={(event) => setFile(event.target.files?.[0] ?? null)} required />
        </label>
        <button className="primary-button" type="submit" disabled={busy || !file}>
          <Upload size={18} />
          Preview import
        </button>
      </form>
      {message && <p className="notice">{message}</p>}
      {preview && (
        <section className="panel wide">
          <div className="panel-header">
            <div>
              <h2>{preview.file_name}</h2>
              <p>{preview.rows.length} extracted rows</p>
            </div>
            <button className="primary-button" onClick={confirmImport} disabled={busy}>
              <Save size={18} />
              Save transactions
            </button>
          </div>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Date</th>
                  <th>Description</th>
                  <th>Debit</th>
                  <th>Credit</th>
                  <th>Type</th>
                  <th>Category</th>
                </tr>
              </thead>
              <tbody>
                {preview.rows.map((row, index) => (
                  <tr key={`${row.txn_date}-${index}`}>
                    <td><input value={row.txn_date} onChange={(event) => updateRow(index, { txn_date: event.target.value })} /></td>
                    <td><input value={row.description} onChange={(event) => updateRow(index, { description: event.target.value })} /></td>
                    <td><MoneyInput value={row.debit_paise} onChange={(value) => updateRow(index, { debit_paise: value })} /></td>
                    <td><MoneyInput value={row.credit_paise} onChange={(value) => updateRow(index, { credit_paise: value })} /></td>
                    <td><TypeSelect value={row.transaction_type} onChange={(value) => updateRow(index, { transaction_type: value })} /></td>
                    <td><CategorySelect value={row.category_id} categories={categories} onChange={(value) => updateRow(index, { category_id: value })} /></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}
    </div>
  );
}

function TransactionsView(props: {
  transactions: Transaction[];
  categories: Category[];
  query: string;
  onQuery: (query: string) => void;
  onChanged: () => Promise<void>;
}) {
  const [ruleDraft, setRuleDraft] = useState<RuleDraft | null>(null);
  const [ruleMessage, setRuleMessage] = useState("");

  return (
    <div className="view-stack">
      <div className="search-band">
        <Search size={18} />
        <input placeholder="Search transactions" value={props.query} onChange={(event) => props.onQuery(event.target.value)} />
      </div>
      {ruleDraft && (
        <RuleComposer
          draft={ruleDraft}
          categories={props.categories}
          onCancel={() => setRuleDraft(null)}
          onCreated={async (message) => {
            setRuleDraft(null);
            setRuleMessage(message);
            await props.onChanged();
          }}
        />
      )}
      {ruleMessage && <p className="notice">{ruleMessage}</p>}
      <section className="panel wide">
        <TransactionTable
          transactions={props.transactions}
          categories={props.categories}
          onChanged={props.onChanged}
          onCreateRule={(tx) => {
            setRuleMessage("");
            setRuleDraft(createRuleDraft(tx, props.categories));
          }}
        />
      </section>
    </div>
  );
}

function TransactionTable({ transactions, categories, compact, onChanged, onCreateRule }: {
  transactions: Transaction[];
  categories: Category[];
  compact?: boolean;
  onChanged?: () => Promise<void>;
  onCreateRule?: (tx: Transaction) => void;
}) {
  if (transactions.length === 0) {
    return <EmptyState message="No transactions found." />;
  }
  return (
    <div className="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Date</th>
            <th>Description</th>
            {!compact && <th>Type</th>}
            <th>Category</th>
            <th className="amount">Debit</th>
            <th className="amount">Credit</th>
            {!compact && <th />}
          </tr>
        </thead>
        <tbody>
          {transactions.map((tx) => (
            <TransactionRow key={tx.id} tx={tx} categories={categories} compact={compact} onChanged={onChanged} onCreateRule={onCreateRule} />
          ))}
        </tbody>
      </table>
    </div>
  );
}

function TransactionRow({ tx, categories, compact, onChanged, onCreateRule }: {
  tx: Transaction;
  categories: Category[];
  compact?: boolean;
  onChanged?: () => Promise<void>;
  onCreateRule?: (tx: Transaction) => void;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(tx);

  useEffect(() => setDraft(tx), [tx]);

  async function save() {
    await api(`/api/transactions/${tx.id}`, {
      method: "PUT",
      body: JSON.stringify(draft)
    });
    setEditing(false);
    await onChanged?.();
  }

  async function remove() {
    await api(`/api/transactions/${tx.id}`, { method: "DELETE" });
    await onChanged?.();
  }

  return (
    <tr>
      <td>{editing ? <input value={draft.txn_date} onChange={(event) => setDraft({ ...draft, txn_date: event.target.value })} /> : tx.txn_date}</td>
      <td>{editing ? <input value={draft.description} onChange={(event) => setDraft({ ...draft, description: event.target.value })} /> : tx.description}</td>
      {!compact && <td>{editing ? <TypeSelect value={draft.transaction_type} onChange={(value) => setDraft({ ...draft, transaction_type: value })} /> : tx.transaction_type}</td>}
      <td>{editing ? <CategorySelect value={draft.category_id} categories={categories} onChange={(value) => setDraft({ ...draft, category_id: value })} /> : tx.category_name ?? "Uncategorized"}</td>
      <td className="amount debit">{tx.debit_paise ? formatMoney(tx.debit_paise) : ""}</td>
      <td className="amount credit">{tx.credit_paise ? formatMoney(tx.credit_paise) : ""}</td>
      {!compact && (
        <td className="actions">
          {editing ? (
            <button className="icon-button" onClick={save} title="Save transaction"><Save size={16} /></button>
          ) : (
            <button className="icon-button" onClick={() => setEditing(true)} title="Edit transaction"><Edit3 size={16} /></button>
          )}
          <button className="icon-button" onClick={() => onCreateRule?.(tx)} title="Create rule from transaction"><Plus size={16} /></button>
          <button className="icon-button danger" onClick={remove} title="Delete transaction"><Trash2 size={16} /></button>
        </td>
      )}
    </tr>
  );
}

function RuleComposer(props: {
  draft: RuleDraft;
  categories: Category[];
  onCancel: () => void;
  onCreated: (message: string) => Promise<void>;
}) {
  const [draft, setDraft] = useState(props.draft);
  const [busy, setBusy] = useState(false);

  useEffect(() => setDraft(props.draft), [props.draft]);

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    if (!draft.category_id) return;
    setBusy(true);
    try {
      await api("/api/categories/rules", {
        method: "POST",
        body: JSON.stringify({
          pattern: draft.pattern,
          category_id: draft.category_id,
          transaction_type: draft.transaction_type
        })
      });
      const response = await api<{ updated: number }>("/api/categories/rules/apply", { method: "POST" });
      await props.onCreated(`Rule saved and updated ${response.updated} transactions.`);
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="rule-composer" onSubmit={submit}>
      <label>
        Keyword
        <input value={draft.pattern} onChange={(event) => setDraft({ ...draft, pattern: event.target.value })} minLength={2} required />
      </label>
      <label>
        Type
        <TypeSelect value={draft.transaction_type} onChange={(value) => setDraft({ ...draft, transaction_type: value })} />
      </label>
      <label>
        Category
        <CategorySelect value={draft.category_id} categories={props.categories} onChange={(value) => setDraft({ ...draft, category_id: value ?? "" })} />
      </label>
      <div className="rule-composer-actions">
        <button className="primary-button" type="submit" disabled={busy || !draft.category_id}>
          <Save size={18} />
          Save rule
        </button>
        <button className="icon-button" type="button" onClick={props.onCancel} title="Cancel rule">
          <Trash2 size={16} />
        </button>
      </div>
    </form>
  );
}

function CategoriesView({ categories, rules, onChanged }: { categories: Category[]; rules: CategoryRule[]; onChanged: () => Promise<void> }) {
  const [name, setName] = useState("");
  const [kind, setKind] = useState<Category["kind"]>("expense");
  const [color, setColor] = useState("#2A9D8F");
  const [rulePattern, setRulePattern] = useState("");
  const [ruleCategory, setRuleCategory] = useState("");
  const [ruleType, setRuleType] = useState<Transaction["transaction_type"]>("expense");
  const [ruleMessage, setRuleMessage] = useState("");
  const [rulesBusy, setRulesBusy] = useState(false);

  async function createCategory(event: React.FormEvent) {
    event.preventDefault();
    await api("/api/categories", { method: "POST", body: JSON.stringify({ name, kind, color }) });
    setName("");
    await onChanged();
  }

  async function createRule(event: React.FormEvent) {
    event.preventDefault();
    await api("/api/categories/rules", {
      method: "POST",
      body: JSON.stringify({ pattern: rulePattern, category_id: selectedCategory, transaction_type: ruleType })
    });
    setRulePattern("");
    setRuleMessage("");
    await onChanged();
  }

  async function deleteCategory(id: string) {
    await api(`/api/categories/${id}`, { method: "DELETE" });
    await onChanged();
  }

  async function deleteRule(id: string) {
    await api(`/api/categories/rules/${id}`, { method: "DELETE" });
    setRuleMessage("");
    await onChanged();
  }

  async function applyRules() {
    setRulesBusy(true);
    setRuleMessage("");
    try {
      const response = await api<{ updated: number }>("/api/categories/rules/apply", { method: "POST" });
      setRuleMessage(`Updated ${response.updated} transactions.`);
      await onChanged();
    } finally {
      setRulesBusy(false);
    }
  }

  const selectedCategory = ruleCategory || categories[0]?.id || "";

  return (
    <div className="split-layout">
      <section className="panel">
        <h2>Categories</h2>
        <form className="inline-form" onSubmit={createCategory}>
          <input placeholder="Category name" value={name} onChange={(event) => setName(event.target.value)} required />
          <select value={kind} onChange={(event) => setKind(event.target.value as Category["kind"])}>
            <option value="expense">Expense</option>
            <option value="income">Income</option>
            <option value="transfer">Transfer</option>
          </select>
          <input aria-label="Color" type="color" value={color} onChange={(event) => setColor(event.target.value)} />
          <button className="icon-button" title="Add category"><Plus size={18} /></button>
        </form>
        <div className="chip-list">
          {categories.map((category) => (
            <span className="category-chip" key={category.id} style={{ borderColor: category.color }}>
              <span className="swatch" style={{ backgroundColor: category.color }} />
              {category.name}
              <button onClick={() => deleteCategory(category.id)} title={`Delete ${category.name}`}><Trash2 size={14} /></button>
            </span>
          ))}
        </div>
      </section>
      <section className="panel">
        <div className="panel-header compact">
          <h2>Keyword rules</h2>
          <button className="primary-button" onClick={applyRules} disabled={rulesBusy || rules.length === 0}>
            <RefreshCcw size={18} />
            Apply rules
          </button>
        </div>
        <form className="rule-form" onSubmit={createRule}>
          <input placeholder="merchant keyword" value={rulePattern} onChange={(event) => setRulePattern(event.target.value)} required />
          <TypeSelect value={ruleType} onChange={setRuleType} />
          <CategorySelect value={selectedCategory} categories={categories} onChange={(value) => setRuleCategory(value ?? "")} />
          <button className="icon-button" title="Add rule"><Plus size={18} /></button>
        </form>
        {ruleMessage && <p className="notice">{ruleMessage}</p>}
        <div className="rule-list">
          {rules.map((rule) => (
            <div className="rule-row" key={rule.id}>
              <code>{rule.pattern}</code>
              <span>{rule.transaction_type ?? "keep type"}</span>
              <span>{categories.find((category) => category.id === rule.category_id)?.name ?? "Unknown"}</span>
              <button className="icon-button danger" onClick={() => deleteRule(rule.id)} title="Delete rule"><Trash2 size={16} /></button>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}

function Metric({ label, value, tone }: { label: string; value: string; tone: "danger" | "success" | "neutral" }) {
  return (
    <div className={`metric ${tone}`}>
      <span>{label}</span>
      <strong>{value}</strong>
    </div>
  );
}

function NavButton({ active, onClick, icon, label }: { active: boolean; onClick: () => void; icon: React.ReactNode; label: string }) {
  return (
    <button className={active ? "nav-button active" : "nav-button"} onClick={onClick}>
      {icon}
      <span>{label}</span>
    </button>
  );
}

function CategorySelect({ value, categories, onChange }: { value: string | null; categories: Category[]; onChange: (value: string | null) => void }) {
  return (
    <select value={value ?? ""} onChange={(event) => onChange(event.target.value || null)}>
      <option value="">Uncategorized</option>
      {categories.map((category) => (
        <option key={category.id} value={category.id}>{category.name}</option>
      ))}
    </select>
  );
}

function createRuleDraft(tx: Transaction, categories: Category[]): RuleDraft {
  const fallbackCategory =
    tx.category_id ??
    categories.find((category) => category.kind === categoryKindForType(tx.transaction_type))?.id ??
    categories[0]?.id ??
    "";
  return {
    pattern: suggestRulePattern(tx.description),
    transaction_type: tx.transaction_type,
    category_id: fallbackCategory
  };
}

function categoryKindForType(type: TransactionType): Category["kind"] {
  if (type === "income") return "income";
  if (type === "transfer") return "transfer";
  return "expense";
}

function suggestRulePattern(description: string) {
  const ignored = new Set(["upi", "neft", "imps", "cr", "dr", "payment", "from", "phone", "pay"]);
  const pieces = description
    .split(/[-\s/]+/)
    .map((piece) => piece.trim().toLowerCase())
    .filter((piece) => piece.length >= 3 && !ignored.has(piece) && !/^\d+$/.test(piece));
  return pieces[0] ?? description.slice(0, 24).toLowerCase();
}

function TypeSelect({ value, onChange }: { value: Transaction["transaction_type"]; onChange: (value: Transaction["transaction_type"]) => void }) {
  return (
    <select value={value} onChange={(event) => onChange(event.target.value as Transaction["transaction_type"])}>
      {transactionTypes.map((type) => <option key={type} value={type}>{type}</option>)}
    </select>
  );
}

function MoneyInput({ value, onChange }: { value: number; onChange: (paise: number) => void }) {
  return <input type="number" step="0.01" value={(value / 100).toFixed(2)} onChange={(event) => onChange(Math.round(Number(event.target.value) * 100))} />;
}

function EmptyState({ message }: { message: string }) {
  return (
    <div className="empty-state">
      <Eye size={20} />
      <span>{message}</span>
    </div>
  );
}

function TimeSeriesChart({ series }: { series: Array<{ month: string; expense_paise: number; income_paise: number; refund_paise: number; transfer_paise: number; net_paise: number; }> }) {
  // Simple SVG bar chart for expenses across months.
  const width = 720;
  const height = 120;
  const padding = 24;
  const max = Math.max(1, ...series.map((s) => s.expense_paise));
  const step = (width - padding * 2) / Math.max(1, series.length);
  return (
    <svg width="100%" viewBox={`0 0 ${width} ${height}`} preserveAspectRatio="xMidYMid meet">
      <rect x="0" y="0" width={width} height={height} fill="transparent" />
      {series.map((s, i) => {
        const barHeight = (s.expense_paise / max) * (height - padding * 2);
        const x = padding + i * step + 4;
        const y = height - padding - barHeight;
        return (
          <g key={s.month}>
            <rect x={x} y={y} width={Math.max(8, step - 8)} height={barHeight} fill="#60A5FA" rx={3} />
            <text x={x + (step - 8) / 2} y={height - padding + 12} fontSize={10} fill="#334155" textAnchor="middle">{s.month.slice(5)}</text>
          </g>
        );
      })}
    </svg>
  );
}

async function api<T = unknown>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  if (!(init.body instanceof FormData)) {
    headers.set("Content-Type", "application/json");
  }
  const response = await fetch(path, {
    ...init,
    headers,
    credentials: "include"
  });
  if (!response.ok) {
    const payload = await response.json().catch(() => ({ message: response.statusText }));
    throw new Error(payload.message ?? "Request failed");
  }
  if (response.status === 204) {
    return undefined as T;
  }
  return response.json() as Promise<T>;
}

function titleFor(view: View) {
  return {
    dashboard: "Monthly overview",
    upload: "Import statement",
    transactions: "Transactions",
    categories: "Categories"
  }[view];
}

function subtitleFor(view: View) {
  return {
    dashboard: "Track spend, income, refunds, and transfers.",
    upload: "Preview extracted PDF, XLS, or XLSX rows before saving.",
    transactions: "Review, search, edit, and clean up cashflow.",
    categories: "Tune categories and merchant keyword rules."
  }[view];
}

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
