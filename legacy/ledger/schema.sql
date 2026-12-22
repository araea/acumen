-- v1. Migration owner: ledger/manage.py. Acumen opens an initialized database only.
BEGIN IMMEDIATE;
CREATE TABLE docs (
  id INTEGER PRIMARY KEY,
  source TEXT NOT NULL CHECK(source IN ('warehouse','manual')),
  source_key TEXT NOT NULL UNIQUE,
  server_id TEXT,
  doc_no TEXT,
  kanban TEXT,
  supplier TEXT,
  kind TEXT CHECK(kind IN ('SOG','SOO')),
  created_at TEXT,
  demand_at TEXT,
  first_seen_at TEXT NOT NULL,
  last_seen_at TEXT,
  warehouse_state TEXT CHECK(warehouse_state IN ('pending','shipped','unverified')),
  outbound_code TEXT,
  confirmed_at TEXT,
  confirmed_by TEXT,
  CHECK((confirmed_at IS NULL) = (confirmed_by IS NULL))
);
CREATE INDEX docs_created ON docs(created_at, id);
CREATE INDEX docs_confirmed ON docs(confirmed_at, id) WHERE confirmed_at IS NOT NULL;
CREATE TABLE header_edits (
  doc_id INTEGER PRIMARY KEY REFERENCES docs(id),
  fields TEXT NOT NULL CHECK(json_valid(fields))
);
CREATE TABLE lines (
  doc_id INTEGER NOT NULL REFERENCES docs(id),
  line_id TEXT NOT NULL,
  source TEXT NOT NULL CHECK(source IN ('manual','warehouse')),
  code TEXT,
  name TEXT,
  qty TEXT,
  unit TEXT,
  category_override TEXT CHECK(category_override IN ('door','rear-front','rear-rear','front-front','fog','unknown')),
  PRIMARY KEY(doc_id,line_id)
);
CREATE TABLE mappings (
  kind TEXT NOT NULL CHECK(kind IN ('code','alias')),
  value TEXT NOT NULL,
  category TEXT NOT NULL CHECK(category IN ('door','rear-front','rear-rear','front-front','fog')),
  PRIMARY KEY(kind,value)
);
CREATE TABLE audit (
  id INTEGER PRIMARY KEY,
  doc_id INTEGER REFERENCES docs(id),
  at TEXT NOT NULL,
  actor TEXT NOT NULL,
  action TEXT NOT NULL,
  before TEXT,
  after TEXT
);
CREATE INDEX audit_doc ON audit(doc_id,id DESC);
CREATE TABLE sync (
  id INTEGER PRIMARY KEY CHECK(id=1),
  scope TEXT,
  through TEXT,
  success_at TEXT,
  attempt_at TEXT,
  issue TEXT,
  skipped INTEGER NOT NULL DEFAULT 0
);
INSERT INTO sync(id) VALUES(1);
CREATE VIEW effective_docs AS
 SELECT d.*,
   coalesce(json_extract(e.fields,'$.doc_no'), d.doc_no) AS shown_doc_no,
   coalesce(json_extract(e.fields,'$.kanban'), d.kanban) AS shown_kanban,
   coalesce(json_extract(e.fields,'$.supplier'), d.supplier) AS shown_supplier,
   coalesce(json_extract(e.fields,'$.kind'), d.kind) AS shown_kind,
   coalesce(json_extract(e.fields,'$.created_at'), d.created_at) AS shown_created_at,
   coalesce(json_extract(e.fields,'$.demand_at'), d.demand_at) AS shown_demand_at,
   e.fields AS manual_fields
 FROM docs d LEFT JOIN header_edits e ON e.doc_id=d.id;
CREATE VIEW effective_lines AS
 SELECT l.*, coalesce(l.category_override, c.category, a.category, 'unknown') AS category
 FROM lines l LEFT JOIN mappings c ON c.kind='code' AND c.value=l.code
 LEFT JOIN mappings a ON a.kind='alias' AND a.value=l.name;
PRAGMA user_version=1;
COMMIT;
