CREATE TABLE session_cli_processes (
  session_id TEXT NOT NULL,
  turn_id TEXT NOT NULL,
  cli_pid INTEGER NOT NULL,
  cli_pgid INTEGER NOT NULL,
  cli_start_time TEXT,
  cli_boot_id TEXT,
  unverified_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (session_id, turn_id)
);
