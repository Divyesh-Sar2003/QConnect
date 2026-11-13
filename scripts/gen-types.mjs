// Regenerate TypeScript bindings from the Rust `#[derive(TS)]` types via ts-rs.
// Output: src/lib/bindings/*.ts (cross-check against src/lib/types.ts).
import { spawnSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";

const out = resolve(process.cwd(), "src/lib/bindings");
mkdirSync(out, { recursive: true });
const r = spawnSync(
  "cargo",
  ["test", "--workspace", "--exclude", "qtonz-connect", "export_bindings", "--", "--quiet"],
  { stdio: "inherit", env: { ...process.env, TS_RS_EXPORT_DIR: out }, shell: process.platform === "win32" },
);
process.exit(r.status ?? 1);
