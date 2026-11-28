import assert from "node:assert/strict";
import { test } from "node:test";
import { formatLeft, isOpen, secondsLeft } from "./lockTime.ts";
import type { SettingsLockStatus } from "./types.ts";

const base: SettingsLockStatus = {
  required: true,
  password_set: true,
  unlocked: false,
  seconds_left: 0,
  lock_minutes: 5,
  failed_attempts: 0,
  retry_after_secs: 0,
  is_admin_device: false,
};

test("nothing is shown until the core has answered", () => {
  assert.equal(isOpen(null), false);
});

test("an enrolled device is open only inside a session", () => {
  assert.equal(isOpen(base), false);
  assert.equal(isOpen({ ...base, unlocked: true, seconds_left: 300 }), true);
});

test("a device that is not enrolled is not locked", () => {
  assert.equal(isOpen({ ...base, required: false, password_set: false }), true);
});

test("the remaining time counts down from the last status and stops at zero", () => {
  const s = { ...base, unlocked: true, seconds_left: 300 };
  assert.equal(secondsLeft(s, 1_000, 1_000), 300);
  assert.equal(secondsLeft(s, 1_000, 61_999), 240);
  assert.equal(secondsLeft(s, 1_000, 10_000_000), 0);
  assert.equal(secondsLeft(base, 1_000, 1_000), 0);
  assert.equal(secondsLeft(null, 0, 0), 0);
});

test("time is written as minutes and two-digit seconds", () => {
  assert.equal(formatLeft(247), "4:07");
  assert.equal(formatLeft(60), "1:00");
  assert.equal(formatLeft(0), "0:00");
});
