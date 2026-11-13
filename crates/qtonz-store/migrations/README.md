# Migrations

Forward-only, numbered SQL files embedded in the binary (`NNNN_name.sql`). Each runs
inside one transaction; `PRAGMA user_version` records the last applied number. The app
refuses to open a database whose `user_version` is newer than it knows.

`0001_initial.sql` is the DDL from `docs/04-database-schema.md` §2 and is added in Phase 3
(peer/network tables are needed first) with the remaining tables activated in Phase 6.
