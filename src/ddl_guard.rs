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
}
