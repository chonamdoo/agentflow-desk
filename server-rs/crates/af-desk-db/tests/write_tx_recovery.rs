#![forbid(unsafe_code)]

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::time::Duration;

use af_desk_db::rusqlite::Connection;
use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_desk_db::{ConfirmChannelPairingInput, CreateChannelPairingRequestInput, DbError, DeskDb};

struct TempDb {
    root: PathBuf,
    db: DeskDb,
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl TempDb {
    fn open() -> Self {
        let root = std::env::temp_dir().join(format!("af-desk-db-write-tx-{}", new_uuid()));
        fs::create_dir_all(&root).expect("create temp dir");
        let db = DeskDb::open(
            &root.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TABLE tx_parent (id INTEGER PRIMARY KEY);
                 CREATE TABLE tx_child (
                     parent_id INTEGER REFERENCES tx_parent(id) DEFERRABLE INITIALLY DEFERRED
                 );",
            )?;
            Ok(())
        })
        .expect("create probe tables");
        Self { root, db }
    }

    fn second(&self) -> Connection {
        Connection::open(self.root.join("agentflow.db")).expect("open second connection")
    }

    fn run_batch(&self, sql: &str) {
        self.db
            .with_conn(|conn| {
                conn.execute_batch(sql)?;
                Ok(())
            })
            .expect("run batch");
    }

    fn pending_pairing_id(&self, code_hash: &str) -> String {
        self.db
            .create_channel_pairing_request(&CreateChannelPairingRequestInput {
                provider: "telegram".to_string(),
                sender_id: "tg_write_tx".to_string(),
                display_name: "Ops".to_string(),
                requested_scopes: vec!["board:read".to_string()],
                allowed_projects: None,
                confirmation_code_hash: code_hash.to_string(),
                ttl_ms: None,
            })
            .expect("create pending pairing")
            .pairing_id
    }
}

fn confirm_input(pairing_id: &str, code_hash: &str) -> ConfirmChannelPairingInput {
    ConfirmChannelPairingInput {
        pairing_id: pairing_id.to_string(),
        candidate_code_hash: code_hash.to_string(),
        granted_scopes: None,
        granted_projects: None,
        is_owner: false,
        token_hash: sha256_lower_hex(b"pairing-token"),
        ttl_ms: None,
    }
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("count rows")
}

fn assert_commit_failure(error: &DbError) {
    assert!(
        error.to_string().contains("FOREIGN KEY constraint failed"),
        "{error}"
    );
}

#[test]
fn failed_commit_in_with_write_tx_leaves_the_connection_usable() {
    let fx = TempDb::open();
    let error = fx
        .db
        .with_write_tx(|conn| {
            conn.execute("INSERT INTO tx_child (parent_id) VALUES (1)", [])?;
            Ok(())
        })
        .expect_err("deferred foreign key must fail the commit");
    assert_commit_failure(&error);
    fx.db
        .with_write_tx(|conn| {
            conn.execute("INSERT INTO tx_parent (id) VALUES (2)", [])?;
            Ok(())
        })
        .expect("next write");
    let second = fx.second();
    assert_eq!(count(&second, "tx_parent"), 1);
    assert_eq!(count(&second, "tx_child"), 0);
}

#[test]
fn panic_in_a_write_closure_releases_the_write_transaction() {
    let fx = TempDb::open();
    let broken = catch_unwind(AssertUnwindSafe(|| {
        fx.db.with_write_tx::<()>(|conn| {
            conn.execute("INSERT INTO tx_parent (id) VALUES (1)", [])?;
            panic!("interrupted write")
        })
    }));
    assert!(broken.is_err());
    let second = fx.second();
    second
        .busy_timeout(Duration::ZERO)
        .expect("set busy timeout");
    second
        .execute_batch("BEGIN IMMEDIATE; ROLLBACK;")
        .expect("write lock is released");
    assert_eq!(count(&second, "tx_parent"), 0);
}

#[test]
fn failed_commit_of_a_pairing_confirmation_leaves_the_connection_usable() {
    let fx = TempDb::open();
    let code_hash = sha256_lower_hex(b"ABCD2345");
    let pairing_id = fx.pending_pairing_id(&code_hash);
    fx.run_batch(
        "CREATE TRIGGER fail_confirm_commit AFTER INSERT ON channel_pairings
         BEGIN INSERT INTO tx_child (parent_id) VALUES (1); END;",
    );
    let error = fx
        .db
        .confirm_channel_pairing(&confirm_input(&pairing_id, &code_hash))
        .expect_err("deferred foreign key must fail the commit");
    assert_commit_failure(&error);
    fx.db
        .with_write_tx(|conn| {
            conn.execute_batch("DROP TRIGGER fail_confirm_commit;")?;
            Ok(())
        })
        .expect("next write");
    fx.db
        .confirm_channel_pairing(&confirm_input(&pairing_id, &code_hash))
        .expect("confirm after the failed commit");
    assert_eq!(count(&fx.second(), "channel_pairings"), 1);
}

#[test]
fn failed_commit_of_a_wrong_pairing_code_leaves_the_connection_usable() {
    let fx = TempDb::open();
    let code_hash = sha256_lower_hex(b"ABCD2345");
    let wrong_hash = sha256_lower_hex(b"WRONG999");
    let pairing_id = fx.pending_pairing_id(&code_hash);
    fx.run_batch(
        "CREATE TRIGGER fail_attempt_commit
         AFTER UPDATE OF failed_attempts ON channel_pairing_requests
         BEGIN INSERT INTO tx_child (parent_id) VALUES (1); END;",
    );
    let error = fx
        .db
        .confirm_channel_pairing(&confirm_input(&pairing_id, &wrong_hash))
        .expect_err("deferred foreign key must fail the commit");
    assert_commit_failure(&error);
    fx.db
        .with_write_tx(|conn| {
            conn.execute_batch("DROP TRIGGER fail_attempt_commit;")?;
            Ok(())
        })
        .expect("next write");
    let rejected = fx
        .db
        .confirm_channel_pairing(&confirm_input(&pairing_id, &wrong_hash))
        .expect_err("wrong code");
    assert!(
        matches!(
            rejected,
            DbError::InvalidInput {
                code: "invalid_confirmation_code",
                ..
            }
        ),
        "{rejected}"
    );
    let attempts: i64 = fx
        .second()
        .query_row(
            "SELECT failed_attempts FROM channel_pairing_requests WHERE pairing_id = ?1",
            [&pairing_id],
            |row| row.get(0),
        )
        .expect("read failed attempts");
    assert_eq!(attempts, 1);
}
