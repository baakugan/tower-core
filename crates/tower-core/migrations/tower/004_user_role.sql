-- ADR 0052 §1: per-user module grants. `role` = `*` (everything, philip) or a comma-separated list of grant
-- strings; empty = no unlocks. The default leaves every existing user at full access until a role is set
-- through the app CLI (`<app> user <name> --role …`), never by hand SQL.
ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT '*';