import { test } from "node:test";
import assert from "node:assert/strict";
import {
  etaSeconds,
  fileKind,
  fileStage,
  formatEta,
  formatSpeed,
  keptLine,
  pendingSummary,
  percent,
  progressLine,
  recipientActions,
  senderDetails,
  senderLine,
  tally,
} from "./fileTransfer.ts";

const file = (state: string, responses: [string, string][] = []) => ({
  state,
  responses: responses.map(([employee_id, status]) => ({ employee_id, status })),
});
const transfer = (state: string, done = 0, total = 1000, speed = 0) => ({
  state,
  done_bytes: done,
  total_bytes: total,
  bytes_per_sec: speed,
});
const NAMES: Record<string, string> = { a: "Asha", b: "Bina", c: "Chetan", d: "Dev" };
const nameOf = (id: string) => NAMES[id] ?? "Former employee";

test("the recipient's stage follows what this computer holds and is doing", () => {
  const stage = (state: string, t: ReturnType<typeof transfer> | null = null) =>
    fileStage({ mine: false, file: file(state), transfer: t });
  assert.equal(stage("remote"), "waiting");
  assert.equal(stage("declined"), "declined");
  // Accepted, and the transfer has not been seen yet or waits for a slot.
  assert.equal(stage("downloading"), "accepted");
  assert.equal(stage("downloading", transfer("queued")), "accepted");
  assert.equal(stage("downloading", transfer("active", 10)), "transferring");
  assert.equal(stage("paused"), "paused");
  assert.equal(stage("interrupted"), "interrupted");
  assert.equal(stage("cancelled"), "cancelled");
  assert.equal(stage("failed"), "failed");
  assert.equal(stage("local"), "completed");
  // The stored state lags a moment behind a transfer that has started again.
  assert.equal(stage("paused", transfer("active", 500)), "transferring");
  assert.equal(stage("failed", transfer("queued")), "accepted");
  // A file that is here is complete whatever else is said.
  assert.equal(stage("local", transfer("active", 999)), "completed");
  // A state written by a newer build reads as not yet accepted, never as here.
  assert.equal(stage("something-new"), "waiting");
});

test("before the message exists the file is being prepared", () => {
  assert.equal(fileStage({ mine: true, preparing: true }), "preparing");
  assert.equal(fileStage({ mine: true, preparing: true, file: file("local") }), "preparing");
  assert.equal(fileStage({ mine: true, file: null }), "preparing");
});

test("the sender's stage in a direct conversation is the other person's answer", () => {
  const stage = (answers: [string, string][]) =>
    fileStage({ mine: true, file: file("local", answers), recipients: ["b"] });
  assert.equal(stage([]), "waiting");
  assert.equal(stage([["b", "accepted"]]), "accepted");
  assert.equal(stage([["b", "completed"]]), "completed");
  assert.equal(stage([["b", "declined"]]), "declined");
  assert.equal(stage([["b", "failed"]]), "failed");
  assert.equal(stage([["b", "cancelled"]]), "cancelled");
  // The sender never shows "transferring": it cannot see the other computer.
  assert.notEqual(stage([["b", "accepted"]]), "transferring");
});

test("the sender's stage with several recipients", () => {
  const stage = (answers: [string, string][]) =>
    fileStage({ mine: true, file: file("local", answers), recipients: ["b", "c", "d"] });
  assert.equal(stage([]), "waiting");
  assert.equal(stage([["b", "declined"]]), "waiting", "the others may still accept");
  assert.equal(stage([["b", "accepted"]]), "accepted");
  assert.equal(stage([["b", "completed"], ["c", "declined"]]), "accepted", "one has it, not all");
  assert.equal(stage([["b", "completed"], ["c", "completed"], ["d", "completed"]]), "completed");
  assert.equal(stage([["b", "declined"], ["c", "declined"], ["d", "declined"]]), "declined");
  assert.equal(stage([["b", "declined"], ["c", "failed"], ["d", "cancelled"]]), "failed");
  // Notes to Self: nobody to wait for.
  assert.equal(fileStage({ mine: true, file: file("local"), recipients: [] }), "completed");
});

test("one's own file that is not on this computer is a file to receive", () => {
  assert.equal(fileStage({ mine: true, file: file("remote"), recipients: ["b"] }), "waiting");
  assert.equal(
    fileStage({ mine: true, file: file("downloading"), transfer: transfer("active", 5), recipients: ["b"] }),
    "transferring",
  );
});

test("answers are counted once per person, and silence is waiting", () => {
  const t = tally(
    [
      { employee_id: "b", status: "completed" },
      { employee_id: "c", status: "declined" },
      { employee_id: "c", status: "accepted" }, // a second row for the same person is ignored
      { employee_id: "x", status: "completed" }, // answered, has since left the group
      { employee_id: "d", status: "exploded" }, // not an answer this build knows: still waiting
    ],
    ["b", "c", "d"],
  );
  assert.deepEqual(t.completed, ["b", "x"]);
  assert.deepEqual(t.declined, ["c"]);
  assert.deepEqual(t.accepted, []);
  assert.deepEqual(t.waiting, ["d"]);
});

test("what the sender's bubble says", () => {
  const line = (answers: [string, string][], recipients: string[]) =>
    senderLine(tally(file("local", answers).responses, recipients), nameOf);
  assert.equal(line([], ["b"]), "Waiting for Bina to accept");
  assert.equal(line([["b", "accepted"]], ["b"]), "Accepted by Bina");
  assert.equal(line([["b", "completed"]], ["b"]), "Received by Bina");
  assert.equal(line([["b", "declined"]], ["b"]), "Declined by Bina");
  assert.equal(line([["b", "failed"]], ["b"]), "Failed for Bina");
  assert.equal(line([["b", "cancelled"]], ["b"]), "Cancelled by Bina");
  assert.equal(line([], []), "");
  assert.equal(
    line([["b", "completed"], ["c", "declined"]], ["b", "c", "d"]),
    "1 received · 1 declined · 1 waiting",
  );
  assert.equal(line([], ["b", "c"]), "2 waiting");
  // Never an employee id: somebody the directory no longer lists has a stand-in name.
  assert.equal(line([["QPL0042", "completed"]], ["QPL0042"]), "Received by Former employee");
  assert.deepEqual(
    senderDetails(tally(file("local", [["b", "completed"], ["c", "declined"]]).responses, ["b", "c", "d"]), nameOf),
    [
      { label: "Received", who: "Bina" },
      { label: "Declined", who: "Chetan" },
      { label: "Waiting", who: "Dev" },
    ],
  );
});

test("the controls offered in each stage", () => {
  assert.deepEqual(recipientActions("waiting"), ["accept", "decline"]);
  assert.deepEqual(recipientActions("accepted"), ["cancel"]);
  assert.deepEqual(recipientActions("transferring"), ["pause", "cancel"]);
  assert.deepEqual(recipientActions("paused"), ["resume", "cancel"]);
  assert.deepEqual(recipientActions("interrupted"), ["retry", "cancel"]);
  assert.deepEqual(recipientActions("failed"), ["retry", "cancel"]);
  assert.deepEqual(recipientActions("declined"), ["accept"]);
  assert.deepEqual(recipientActions("cancelled"), ["accept"]);
  assert.deepEqual(recipientActions("completed"), ["open"]);
  assert.deepEqual(recipientActions("preparing"), []);
  // Nothing can be opened before it is complete, in any stage.
  for (const s of ["waiting", "accepted", "transferring", "paused", "interrupted", "failed", "declined", "cancelled"] as const) {
    assert.ok(!recipientActions(s).includes("open"), s);
  }
});

test("several requests are summed up by who sent them", () => {
  assert.equal(pendingSummary([], nameOf), "");
  assert.equal(pendingSummary(["a"], nameOf), "Asha wants to send you 1 file");
  assert.equal(pendingSummary(["a", "a", "a"], nameOf), "Asha wants to send you 3 files");
  assert.equal(pendingSummary(["a", "b"], nameOf), "Asha and Bina want to send you 2 files");
  assert.equal(pendingSummary(["a", "b", "c", "d", "a"], nameOf), "Asha, Bina and 2 more want to send you 5 files");
});

test("percent done", () => {
  assert.equal(percent(0, 1000), 0);
  assert.equal(percent(999, 1000), 99, "not 100 before the last byte");
  assert.equal(percent(1000, 1000), 100);
  assert.equal(percent(5000, 1000), 100);
  assert.equal(percent(10, 0), 0);
  assert.equal(percent(-5, 100), 0);
  assert.equal(percent(Number.NaN, 100), 0);
});

test("time remaining is said only when it can be", () => {
  assert.equal(etaSeconds(1000, 0, 100), 10);
  assert.equal(etaSeconds(1000, 950, 100), 1, "rounded up: never '0 s left' with bytes to go");
  // No measurement yet, a stalled transfer, nothing left, nonsense.
  assert.equal(etaSeconds(1000, 0, 0), null);
  assert.equal(etaSeconds(1000, 0, -5), null);
  assert.equal(etaSeconds(1000, 1000, 100), null);
  assert.equal(etaSeconds(1000, 2000, 100), null);
  assert.equal(etaSeconds(0, 0, 100), null);
  assert.equal(etaSeconds(1000, 0, Number.NaN), null);
  assert.equal(etaSeconds(1000, 0, Number.POSITIVE_INFINITY), null);
  assert.equal(etaSeconds(10 ** 12, 0, 1), null, "longer than a day is not an estimate");

  assert.equal(formatEta(null), "");
  assert.equal(formatEta(Number.NaN), "");
  assert.equal(formatEta(-3), "");
  assert.equal(formatEta(0), "1 s");
  assert.equal(formatEta(8), "8 s");
  assert.equal(formatEta(59), "59 s");
  assert.equal(formatEta(60), "1 min");
  assert.equal(formatEta(82), "1 min 20 s");
  assert.equal(formatEta(118), "2 min");
  assert.equal(formatEta(605), "10 min");
  assert.equal(formatEta(3599), "59 min");
  assert.equal(formatEta(3600), "1 h");
  assert.equal(formatEta(7500), "2 h 5 min");
  assert.equal(formatEta(7199), "2 h");
});

test("speed and the progress line", () => {
  assert.equal(formatSpeed(0), "");
  assert.equal(formatSpeed(-1), "");
  assert.equal(formatSpeed(Number.NaN), "");
  assert.equal(formatSpeed(819_200), "800 KB/s");
  assert.equal(formatSpeed(1_572_864), "1.5 MB/s");

  const MB = 1024 * 1024;
  assert.equal(progressLine(1.5 * MB, 6 * MB, 819_200), "1.5 MB of 6.0 MB · 25% · 800 KB/s · 6 s left");
  // No speed yet: sizes and percent only, nothing invented.
  assert.equal(progressLine(0, 6 * MB, 0), "0 B of 6.0 MB · 0%");
  assert.equal(progressLine(3 * MB, 6 * MB, 0), "3.0 MB of 6.0 MB · 50%");
  assert.equal(progressLine(6 * MB, 6 * MB, 5 * MB), "6.0 MB of 6.0 MB · 100% · 5.0 MB/s");
  assert.ok(!progressLine(1, 0, 0).includes("NaN"));
  assert.ok(!progressLine(1, 0, Number.NaN).includes("Infinity"));

  assert.equal(keptLine(0, 6 * MB), "");
  assert.equal(keptLine(1.5 * MB, 6 * MB), "1.5 MB of 6.0 MB kept");
  assert.equal(keptLine(9 * MB, 6 * MB), "6.0 MB of 6.0 MB kept");
});

test("the kind of a file as a request names it", () => {
  assert.equal(fileKind("holiday.jpg", "image/jpeg"), "Picture");
  assert.equal(fileKind("report.pdf", "application/pdf"), "PDF document");
  assert.equal(fileKind("report.PDF", "application/octet-stream"), "PDF document");
  assert.equal(fileKind("all.zip", "application/zip"), "Archive");
  assert.equal(fileKind("budget.xlsx", "application/octet-stream"), "Spreadsheet");
  assert.equal(fileKind("notes.txt", "text/plain"), "Text file");
  assert.equal(fileKind("setup.exe", "application/octet-stream"), "EXE file");
  assert.equal(fileKind("README", "application/octet-stream"), "File");
});
