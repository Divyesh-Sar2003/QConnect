import assert from "node:assert/strict";
import { test } from "node:test";
import { cleanDisplayName, displayNameProblem } from "./displayName.ts";

test("a name is trimmed and its inner spaces are made single", () => {
  assert.equal(cleanDisplayName("  Asha   Patel "), "Asha Patel");
});

test("length is counted in characters, after trimming", () => {
  assert.notEqual(displayNameProblem(" A ", []), null);
  assert.equal(displayNameProblem("Al", []), null);
  assert.equal(displayNameProblem("x".repeat(60), []), null);
  assert.notEqual(displayNameProblem("x".repeat(61), []), null);
  assert.equal(displayNameProblem("આશા પટેલ", []), null);
});

test("control characters are refused", () => {
  assert.notEqual(displayNameProblem("Asha\tPatel", []), null);
  assert.notEqual(displayNameProblem("Asha\nPatel", []), null);
});

test("a name another employee uses is refused, whatever its case or spacing", () => {
  const taken = ["Ravi Shah", "Meera"];
  assert.notEqual(displayNameProblem("ravi  shah", taken), null);
  assert.notEqual(displayNameProblem("MEERA", taken), null);
  assert.equal(displayNameProblem("Ravi Shahani", taken), null);
});
