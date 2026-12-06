//! Statement guard for `POST /compare/target/exec-ddl` (B-11).
//!
//! The endpoint exists so Schema Compare can create, alter and drop schemas, tables
//! and indexes on a target. It used to pass any SQL straight to the driver, which made
//! it a remote SQL runner that could also borrow a saved compare profile's password.
//!
//! The guard accepts exactly one statement of the form
//! `CREATE SCHEMA | CREATE [UNIQUE] INDEX | CREATE TABLE | ALTER TABLE | DROP SCHEMA |
//! DROP TABLE | DROP INDEX` and rejects:
//! - a second statement (`;` followed by anything);
//! - comments (`--`, `/* */`, MySQL `#`) and PostgreSQL dollar quoting, which could
//!   otherwise make this scanner and the database disagree about what is code;
//! - unterminated quotes;
//! - data and permission keywords outside quotes (SELECT, INSERT, GRANT, COPY, EXEC …).
//!
//! The scan is deliberately conservative: it only treats a character as a quote when the
//! target vendor does too. Where it misreads a string (backslash escapes, `E'...'`), it
//! sees *more* code than the database does, so it can only over-reject.
//!
//! It does not evaluate expressions: a DEFAULT, CHECK or index expression in otherwise
//! valid DDL still runs on the database. Least-privilege target credentials remain the
//! control for that; every call is audited.

/// What an accepted statement does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DdlCheck {
    pub verb: &'static str,
    pub object: &'static str,
    /// DROP of an object, or an ALTER TABLE that drops something.
    pub destructive: bool,
}

const FORBIDDEN: &[&str] = &[
    "SELECT",
    "INSERT",
    "MERGE",
    "TRUNCATE",
    "GRANT",
    "REVOKE",
    "COPY",
    "CALL",
    "EXEC",
    "EXECUTE",
    "DO",
    "INTO",
    "OUTFILE",
    "LOAD",
    "OWNER",
    "AUTHORIZATION",
    "SHUTDOWN",
    "KILL",
];

/// `UPDATE` / `DELETE` are only allowed as `ON UPDATE` / `ON DELETE` (foreign-key actions,
/// MySQL `ON UPDATE CURRENT_TIMESTAMP`).
const ON_ONLY: &[&str] = &["UPDATE", "DELETE"];

pub(crate) fn check(db_type: &str, statement: &str) -> Result<DdlCheck, String> {
    let code = code_outside_quotes(db_type, statement)?;
    let words: Vec<String> = code
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_uppercase())
        .collect();
    let w = |i: usize| words.get(i).map(String::as_str).unwrap_or("");

    let (verb, object) = match (w(0), w(1), w(2)) {
        ("CREATE", "SCHEMA", _) => ("CREATE", "SCHEMA"),
        ("CREATE", "TABLE", _) => ("CREATE", "TABLE"),
        ("CREATE", "INDEX", _) | ("CREATE", "UNIQUE", "INDEX") => ("CREATE", "INDEX"),
        ("ALTER", "TABLE", _) => ("ALTER", "TABLE"),
        ("DROP", "SCHEMA", _) => ("DROP", "SCHEMA"),
        ("DROP", "TABLE", _) => ("DROP", "TABLE"),
        ("DROP", "INDEX", _) => ("DROP", "INDEX"),
        ("", _, _) => return Err("statement is required".into()),
        (a, b, _) => {
            return Err(format!(
                "only CREATE/ALTER/DROP of a schema, table or index is allowed (got `{a} {b}`)"
            ))
        }
    };

    for (i, word) in words.iter().enumerate() {
        if FORBIDDEN.contains(&word.as_str()) {
            return Err(format!("{word} is not allowed in schema DDL"));
        }
        if ON_ONLY.contains(&word.as_str()) && (i == 0 || words[i - 1] != "ON") {
            return Err(format!("{word} is not allowed in schema DDL"));
        }
    }

    let destructive = verb == "DROP" || (verb == "ALTER" && words.iter().any(|w| w == "DROP"));
    Ok(DdlCheck {
        verb,
        object,
        destructive,
    })
}

/// Guard for `POST /profiles/catalog/target/ddl` (the wizard's "Create table"): one
/// CREATE SCHEMA/TABLE/[UNIQUE] INDEX statement, checked like `check`, or one of the
/// existence wrappers `targetDdl.ts` generates, matched token by token:
///
/// - SQL Server: `IF SCHEMA_ID('s') IS NULL EXEC(N'CREATE SCHEMA …')`,
///   `IF OBJECT_ID(N'…', N'U') IS NULL CREATE TABLE …`,
///   `IF NOT EXISTS (SELECT 1 FROM sys.indexes WHERE name = N'…' AND object_id = OBJECT_ID(N'…')) CREATE INDEX …`;
/// - Oracle: `BEGIN EXECUTE IMMEDIATE '<create>'; EXCEPTION WHEN OTHERS THEN IF SQLCODE
///   NOT IN (-955, …) THEN RAISE; END IF; END;`.
///
/// The DDL inside a wrapper (the guarded tail or the string literal) must pass the same
/// single-CREATE check, so a wrapper cannot carry a second statement either.
pub(crate) fn check_create_only(db_type: &str, statement: &str) -> Result<DdlCheck, String> {
    let vendor = db_type.trim().to_ascii_lowercase();
    let tokens = tokenize(db_type, statement)?;
    match tokens.first().map(|t| t.text.as_str()) {
        Some("IF") if matches!(vendor.as_str(), "sqlserver" | "mssql") => {
            sqlserver_guarded(db_type, statement, &tokens)
        }
        Some("BEGIN") if vendor == "oracle" => oracle_guarded(db_type, &tokens),
        _ => create_only(db_type, statement),
    }
}

fn create_only(db_type: &str, statement: &str) -> Result<DdlCheck, String> {
    let only_create =
        || "only CREATE SCHEMA, CREATE TABLE or CREATE [UNIQUE] INDEX is allowed".to_string();
    let c = check(db_type, statement).map_err(|e| {
        if e.starts_with("only CREATE/ALTER/DROP") {
            only_create()
        } else {
            e
        }
    })?;
    if c.verb != "CREATE" {
        return Err(only_create());
    }
    Ok(c)
}

const MSSQL_IF_SCHEMA: &[&str] = &["IF", "SCHEMA_ID", "(", "?", ")", "IS", "NULL"];
const MSSQL_IF_TABLE: &[&str] = &[
    "IF",
    "OBJECT_ID",
    "(",
    "N",
    "?",
    ",",
    "N",
    "?",
    ")",
    "IS",
    "NULL",
];
const MSSQL_IF_INDEX: &[&str] = &[
    "IF",
    "NOT",
    "EXISTS",
    "(",
    "SELECT",
    "1",
    "FROM",
    "SYS",
    ".",
    "INDEXES",
    "WHERE",
    "NAME",
    "=",
    "N",
    "?",
    "AND",
    "OBJECT_ID",
    "=",
    "OBJECT_ID",
    "(",
    "N",
    "?",
    ")",
    ")",
];
const MSSQL_EXEC: &[&str] = &["EXEC", "(", "N", "?", ")"];
const ORACLE_HEAD: &[&str] = &[
    "BEGIN",
    "EXECUTE",
    "IMMEDIATE",
    "?",
    ";",
    "EXCEPTION",
    "WHEN",
    "OTHERS",
    "THEN",
    "IF",
    "SQLCODE",
];
const ORACLE_TAIL: &[&str] = &["THEN", "RAISE", ";", "END", "IF", ";", "END"];

/// Which object a SQL Server IF guard tests for, from the shape of its condition.
fn sqlserver_guard_object(cond: &[Token]) -> Option<&'static str> {
    if same_shape(cond, MSSQL_IF_SCHEMA) {
        Some("SCHEMA")
    } else if same_shape(cond, MSSQL_IF_TABLE) && cond[7].literal.as_deref() == Some("U") {
        Some("TABLE")
    } else if same_shape(cond, MSSQL_IF_INDEX) {
        Some("INDEX")
    } else {
        None
    }
}

fn sqlserver_guarded(db_type: &str, sql: &str, tokens: &[Token]) -> Result<DdlCheck, String> {
    let unexpected = || "unrecognised SQL Server IF guard".to_string();
    let split = tokens
        .iter()
        .position(|t| t.text == "CREATE" || t.text == "EXEC")
        .ok_or_else(unexpected)?;
    let (cond, body) = tokens.split_at(split);
    let expected = sqlserver_guard_object(cond).ok_or_else(unexpected)?;
    let inner = match (expected, body[0].text.as_str()) {
        ("SCHEMA", "EXEC") => {
            let body = trim_terminators(body);
            if !same_shape(body, MSSQL_EXEC) {
                return Err(unexpected());
            }
            create_only(db_type, body[3].literal.as_deref().unwrap_or_default())?
        }
        ("TABLE" | "INDEX", "CREATE") => create_only(db_type, &sql[body[0].offset..])?,
        _ => return Err(unexpected()),
    };
    if inner.object != expected {
        return Err(format!(
            "the guard checks for a {expected} but the statement creates a {}",
            inner.object
        ));
    }
    Ok(inner)
}

fn oracle_guarded(db_type: &str, tokens: &[Token]) -> Result<DdlCheck, String> {
    let tokens = trim_terminators(tokens);
    let (head, tail) = (ORACLE_HEAD.len(), ORACLE_TAIL.len());
    let recognised = tokens.len() > head + tail
        && same_shape(&tokens[..head], ORACLE_HEAD)
        && same_shape(&tokens[tokens.len() - tail..], ORACLE_TAIL)
        && is_error_code_test(&tokens[head..tokens.len() - tail]);
    if !recognised {
        return Err("unrecognised Oracle PL/SQL block".into());
    }
    create_only(db_type, tokens[3].literal.as_deref().unwrap_or_default())
}

/// `NOT IN (-955, -1408)`, `!= -955` or `<> -955`.
fn is_error_code_test(tokens: &[Token]) -> bool {
    let t: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    let codes = |list: &[&str]| {
        !list.is_empty()
            && list
                .split(|x| *x == ",")
                .all(|c| c.len() == 2 && c[0] == "-" && c[1].chars().all(|d| d.is_ascii_digit()))
    };
    match t.as_slice() {
        ["NOT", "IN", "(", list @ .., ")"] => codes(list),
        ["!", "=", rest @ ..] | ["<", ">", rest @ ..] => codes(rest),
        _ => false,
    }
}

fn same_shape(tokens: &[Token], shape: &[&str]) -> bool {
    tokens.len() == shape.len() && tokens.iter().zip(shape).all(|(t, s)| t.text == *s)
}

fn trim_terminators(tokens: &[Token]) -> &[Token] {
    let end = tokens
        .iter()
        .rposition(|t| t.text != ";")
        .map_or(0, |i| i + 1);
    &tokens[..end]
}

/// One token of a statement: an upper-cased word or number, a single punctuation
/// character, `?` for a string literal (its unescaped text in `literal`) or `#` for a
/// quoted identifier. `offset` is the byte offset where it starts.
struct Token {
    text: String,
    literal: Option<String>,
    offset: usize,
}

fn tokenize(db_type: &str, sql: &str) -> Result<Vec<Token>, String> {
    let dialect = Dialect::of(db_type);
    let indexed: Vec<(usize, char)> = sql.char_indices().collect();
    let chars: Vec<char> = indexed.iter().map(|(_, c)| *c).collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (offset, c) = indexed[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if let Some(close) = dialect.quote_close(c) {
            let end = quoted_end(&chars, i, close)?;
            let literal = (c == '\'').then(|| {
                let body: String = chars[i + 1..end].iter().collect();
                body.replace("''", "'")
            });
            let text = if literal.is_some() { "?" } else { "#" };
            tokens.push(Token {
                text: text.into(),
                literal,
                offset,
            });
            i = end + 1;
            continue;
        }
        dialect.reject_hidden_code(c, chars.get(i + 1).copied())?;
        let word = chars[i..]
            .iter()
            .take_while(|ch| ch.is_ascii_alphanumeric() || **ch == '_')
            .count()
            .max(1);
        let text: String = chars[i..i + word].iter().collect();
        tokens.push(Token {
            text: text.to_ascii_uppercase(),
            literal: None,
            offset,
        });
        i += word;
    }
    Ok(tokens)
}

/// The statement with every quoted identifier and string literal replaced by a space.
/// Errors on a second statement, comments, dollar quoting or an unterminated quote.
fn code_outside_quotes(db_type: &str, sql: &str) -> Result<String, String> {
    let dialect = Dialect::of(db_type);
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(close) = dialect.quote_close(c) {
            i = quoted_end(&chars, i, close)? + 1;
            out.push(' ');
            continue;
        }
        dialect.reject_hidden_code(c, chars.get(i + 1).copied())?;
        if c == ';' {
            return if only_terminators(&chars[i + 1..]) {
                Ok(out)
            } else {
                Err("only one statement per request".into())
            };
        }
        out.push(c);
        i += 1;
    }
    Ok(out)
}

/// The quoting and comment rules of the target vendor that the scan depends on.
struct Dialect {
    postgres: bool,
    mysql: bool,
    sqlserver: bool,
}

impl Dialect {
    fn of(db_type: &str) -> Self {
        let vendor = db_type.trim().to_ascii_lowercase();
        Self {
            postgres: matches!(vendor.as_str(), "postgres" | "postgresql"),
            mysql: matches!(vendor.as_str(), "mysql" | "mariadb"),
            sqlserver: matches!(vendor.as_str(), "sqlserver" | "mssql"),
        }
    }

    /// The closing character when `c` opens a quote on this vendor.
    fn quote_close(&self, c: char) -> Option<char> {
        match c {
            '\'' | '"' => Some(c),
            '`' if self.mysql => Some('`'),
            '[' if self.sqlserver => Some(']'),
            _ => None,
        }
    }

    /// Comments and dollar quoting could make the database see code this scan does not.
    fn reject_hidden_code(&self, c: char, next: Option<char>) -> Result<(), String> {
        let comment = (c == '-' && next == Some('-'))
            || (c == '/' && next == Some('*'))
            || (c == '#' && self.mysql);
        if comment {
            return Err("comments are not allowed".into());
        }
        if c == '$' && self.postgres {
            return Err("dollar quoting is not allowed".into());
        }
        Ok(())
    }
}

/// Index of the character that closes the quote opened at `open`. A doubled close
/// (`''`, `""`, `]]`) is an escape, not the end.
fn quoted_end(chars: &[char], open: usize, close: char) -> Result<usize, String> {
    let mut j = open + 1;
    while j < chars.len() {
        if chars[j] != close {
            j += 1;
        } else if chars.get(j + 1) == Some(&close) {
            j += 2;
        } else {
            return Ok(j);
        }
    }
    Err("unterminated quote".into())
}

fn only_terminators(rest: &[char]) -> bool {
    rest.iter().all(|ch| ch.is_whitespace() || *ch == ';')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(db: &str, sql: &str) -> DdlCheck {
        check(db, sql).unwrap_or_else(|e| panic!("{sql:?} rejected: {e}"))
    }
    fn err(db: &str, sql: &str) -> String {
        check(db, sql).expect_err(&format!("{sql:?} accepted"))
    }

    #[test]
    fn accepts_what_schema_compare_sends() {
        let c = ok("postgres", r#"CREATE SCHEMA IF NOT EXISTS "sales";"#);
        assert_eq!(
            (c.verb, c.object, c.destructive),
            ("CREATE", "SCHEMA", false)
        );
        let c = ok(
            "postgres",
            "CREATE TABLE IF NOT EXISTS \"s\".\"t\" (\n  \"id\" integer,\n  \"amt\" numeric(10,2)\n);",
        );
        assert_eq!((c.verb, c.object), ("CREATE", "TABLE"));
        let c = ok("postgres", r#"DROP TABLE "s"."t";"#);
        assert!(c.destructive);
        assert_eq!(
            ok("postgres", r#"DROP SCHEMA IF EXISTS "x" CASCADE"#).object,
            "SCHEMA"
        );
    }

    #[test]
    fn accepts_indexes_and_alters() {
        assert_eq!(
            ok("postgres", "CREATE UNIQUE INDEX i ON s.t (a)").object,
            "INDEX"
        );
        assert!(!ok("postgres", "ALTER TABLE s.t ADD COLUMN b text").destructive);
        assert!(ok("postgres", "ALTER TABLE s.t DROP COLUMN b").destructive);
        ok(
            "mysql",
            "ALTER TABLE t ADD CONSTRAINT fk FOREIGN KEY (a) REFERENCES p(id) ON DELETE CASCADE ON UPDATE CASCADE",
        );
        ok("sqlserver", "CREATE TABLE [dbo].[t;x] ([a]]b] int)");
        ok("mysql", "CREATE TABLE `a;b` (`c` int)");
    }

    #[test]
    fn keywords_inside_quotes_are_names_not_code() {
        ok(
            "postgres",
            r#"CREATE TABLE "select" ("delete" text, "grant" int)"#,
        );
        ok(
            "postgres",
            "CREATE TABLE t (a text DEFAULT 'x; DROP TABLE y')",
        );
        ok("postgres", "CREATE TABLE t (a text DEFAULT 'it''s')");
    }

    #[test]
    fn rejects_other_statement_kinds() {
        for sql in [
            "SELECT pg_drop_replication_slot('x')",
            "INSERT INTO t VALUES (1)",
            "UPDATE t SET a = 1",
            "DELETE FROM t",
            "TRUNCATE t",
            "GRANT ALL ON t TO public",
            "COPY t TO PROGRAM 'id'",
            "DO $$ BEGIN END $$",
            "CREATE ROLE r SUPERUSER",
            "CREATE FUNCTION f() RETURNS int AS 'select 1' LANGUAGE sql",
            "CREATE EXTENSION dblink",
            "DROP DATABASE prod",
            "DROP ROLE r",
            "ALTER SYSTEM SET x = 1",
            "ALTER ROLE r SUPERUSER",
            "CALL p()",
            "EXEC xp_cmdshell 'dir'",
            "",
            "   ",
        ] {
            err("postgres", sql);
        }
    }

    #[test]
    fn rejects_smuggling_a_second_statement() {
        assert!(err("postgres", "CREATE SCHEMA a; DROP SCHEMA b").contains("one statement"));
        assert!(err("postgres", "CREATE SCHEMA a; SELECT 1").contains("one statement"));
        err("postgres", "CREATE TABLE t (a int) -- trailing");
        err("postgres", "CREATE TABLE t (a int) /* x */");
        err("mysql", "CREATE TABLE t (a int) # x");
        err("postgres", "CREATE TABLE t (a text DEFAULT $q$x$q$)");
        err("postgres", "CREATE TABLE \"t (a int)");
        // A backslash-escaped quote makes the scanner see more code, not less.
        err(
            "mysql",
            r"CREATE TABLE t (a text DEFAULT '\'); DROP TABLE x; -- ')",
        );
        // Brackets only quote on SQL Server; elsewhere the `;` is code.
        err("postgres", "CREATE TABLE t (a int[ ); DROP TABLE x; ])");
    }

    #[test]
    fn rejects_data_reads_and_ownership_inside_ddl() {
        err("postgres", "CREATE TABLE t AS SELECT * FROM secrets");
        err("mysql", "CREATE TABLE t SELECT * FROM secrets");
        err("postgres", "CREATE SCHEMA s AUTHORIZATION postgres");
        err("postgres", "ALTER TABLE t OWNER TO attacker");
        err("postgres", "CREATE SCHEMA s CREATE VIEW v AS SELECT 1");
        err(
            "postgres",
            "ALTER TABLE t ADD COLUMN a int; UPDATE t SET a = 1",
        );
        err("postgres", "CREATE TABLE t (a int) UPDATE");
    }

    #[test]
    fn create_only_accepts_what_the_wizard_generates() {
        for (db, sql) in [
            ("postgres", r#"CREATE SCHEMA IF NOT EXISTS "pandora""#),
            ("postgres", r#"CREATE TABLE IF NOT EXISTS "pandora"."pm_probrand" ("delete" INTEGER NOT NULL, PRIMARY KEY ("delete"))"#),
            ("postgres", r#"CREATE UNIQUE INDEX IF NOT EXISTS "uq_sku" ON "s"."t" ("sku")"#),
            ("mysql", "CREATE TABLE IF NOT EXISTS `s`.`t` (\n  `id` INT,\n  KEY `ix` (`id`)\n)"),
            ("sqlserver", "IF SCHEMA_ID('sales') IS NULL EXEC(N'CREATE SCHEMA [sales]')"),
            ("sqlserver", "IF OBJECT_ID(N'[dbo].[t]', N'U') IS NULL\nCREATE TABLE [dbo].[t] (\n  [update] INT\n)"),
            ("sqlserver", "IF NOT EXISTS (SELECT 1 FROM sys.indexes WHERE name = N'ix_a' AND object_id = OBJECT_ID(N'[dbo].[t]'))\nCREATE UNIQUE INDEX [ix_a] ON [dbo].[t] ([a])"),
            ("oracle", "BEGIN\n  EXECUTE IMMEDIATE 'CREATE TABLE \"S\".\"T\" (\"C\" VARCHAR2(10 CHAR) DEFAULT ''x'')';\nEXCEPTION\n  WHEN OTHERS THEN\n    IF SQLCODE NOT IN (-955) THEN RAISE; END IF;\nEND;"),
            ("oracle", "BEGIN\n  EXECUTE IMMEDIATE 'CREATE INDEX \"IX\" ON \"S\".\"T\" (\"C\")';\nEXCEPTION\n  WHEN OTHERS THEN\n    IF SQLCODE NOT IN (-955, -1408) THEN RAISE; END IF;\nEND;"),
            ("oracle", "BEGIN EXECUTE IMMEDIATE 'CREATE TABLE T (C INT)'; EXCEPTION WHEN OTHERS THEN IF SQLCODE != -955 THEN RAISE; END IF; END;"),
        ] {
            if let Err(e) = check_create_only(db, sql) {
                panic!("{db}: {sql:?} rejected: {e}");
            }
        }
    }

    #[test]
    fn create_only_rejects_a_second_statement_and_non_create_ddl() {
        for (db, sql) in [
            // The gap: these passed the old keyword guard.
            ("postgres", "CREATE TABLE t (a int); SELECT pg_terminate_backend(1)"),
            ("postgres", "CREATE SCHEMA s; CREATE ROLE r SUPERUSER"),
            ("postgres", "CREATE ROLE r SUPERUSER"),
            ("postgres", "CREATE EXTENSION dblink"),
            ("postgres", "CREATE FUNCTION f() RETURNS int AS 'select 1' LANGUAGE sql"),
            ("postgres", "CREATE TABLE t AS SELECT * FROM secrets"),
            ("sqlserver", "IF OBJECT_ID(N'[dbo].[t]', N'U') IS NULL CREATE TABLE [dbo].[t] ([a] INT); EXEC xp_cmdshell 'dir'"),
            ("sqlserver", "IF SCHEMA_ID('s') IS NULL EXEC(N'CREATE SCHEMA [s]; EXEC xp_cmdshell ''dir''')"),
            ("oracle", "BEGIN EXECUTE IMMEDIATE 'CREATE TABLE T (C INT)'; EXECUTE IMMEDIATE 'DROP TABLE U'; EXCEPTION WHEN OTHERS THEN IF SQLCODE != -955 THEN RAISE; END IF; END;"),
            ("oracle", "BEGIN EXECUTE IMMEDIATE 'GRANT DBA TO X'; EXCEPTION WHEN OTHERS THEN IF SQLCODE != -955 THEN RAISE; END IF; END;"),
            ("oracle", "BEGIN EXECUTE IMMEDIATE 'CREATE TABLE T (C INT)'; EXCEPTION WHEN OTHERS THEN NULL; END;"),
            // Previously rejected, still rejected.
            ("postgres", r#"DROP TABLE "s"."t""#),
            ("postgres", "TRUNCATE TABLE t"),
            ("postgres", "ALTER TABLE t ADD c INT"),
            ("postgres", "SELECT 1"),
            ("sqlserver", "IF 1=1 DELETE FROM t"),
            ("sqlserver", "IF SCHEMA_ID(N's') IS NULL EXEC(N'DROP SCHEMA [s]')"),
            ("sqlserver", "IF OBJECT_ID(N'[dbo].[t]', N'U') IS NULL CREATE INDEX [i] ON [dbo].[t] ([a])"),
            ("sqlserver", "IF OBJECT_ID(N'[dbo].[t]', N'P') IS NULL CREATE TABLE [dbo].[t] ([a] INT)"),
            ("oracle", "BEGIN EXECUTE IMMEDIATE 'DROP TABLE T'; END;"),
            // Wrappers only for their own vendor.
            ("postgres", "IF SCHEMA_ID('s') IS NULL EXEC(N'CREATE SCHEMA [s]')"),
            ("postgres", "BEGIN EXECUTE IMMEDIATE 'CREATE TABLE T (C INT)'; EXCEPTION WHEN OTHERS THEN IF SQLCODE != -955 THEN RAISE; END IF; END;"),
        ] {
            assert!(check_create_only(db, sql).is_err(), "{db}: {sql:?} accepted");
        }
    }

    /// Every statement the wizard's generator emits (pinned by `tests/unit/targetDdl.test.ts`)
    /// must pass the server guard, or "Create table" breaks for that target.
    #[test]
    fn create_only_accepts_every_statement_in_the_generator_fixture() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/fixtures/target-ddl-generated.json"))
                .expect("fixture is JSON");
        let mut checked = 0;
        for case in &cases {
            let target = case["target"].as_str().expect("target");
            for sql in case["statements"].as_array().expect("statements") {
                let sql = sql.as_str().expect("statement");
                if let Err(e) = check_create_only(target, sql) {
                    panic!("{} -> {target}: {sql:?} rejected: {e}", case["source"]);
                }
                checked += 1;
            }
        }
        assert!(
            checked >= 20,
            "fixture looks truncated ({checked} statements)"
        );
    }
}
