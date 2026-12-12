// Run with `npm test` (Node's own test runner; no extra packages).
import assert from "node:assert/strict";
import { test } from "node:test";
import { chooseReaction, groupReactions, myReaction, reactionChipTitle, type Reaction } from "./reactions.ts";

const r = (employee_id: string, emoji: string): Reaction => ({ employee_id, emoji });

test("my reaction is the one emoji I have on the message", () => {
  assert.equal(myReaction([r("B", "👍"), r("A", "❤️")], "A"), "❤️");
  assert.equal(myReaction([r("B", "👍")], "A"), null);
  assert.equal(myReaction([r("A", "👍")], null), null);
  // An answer from before the rule with two of mine: the later one counts.
  assert.equal(myReaction([r("A", "👍"), r("A", "🔥")], "A"), "🔥");
});

test("the first choice adds a reaction", () => {
  const out = chooseReaction([r("B", "👍")], "A", "👍");
  assert.equal(out.remove, false);
  assert.deepEqual(out.reactions, [r("B", "👍"), r("A", "👍")]);
});

test("another emoji takes the place of the one before", () => {
  const before = [r("A", "👍"), r("B", "👍"), r("C", "❤️")];
  const out = chooseReaction(before, "A", "❤️");
  assert.equal(out.remove, false);
  assert.deepEqual(out.reactions, [r("B", "👍"), r("C", "❤️"), r("A", "❤️")]);
  // One reaction of mine, and the counts per emoji follow.
  assert.equal(out.reactions.filter((x) => x.employee_id === "A").length, 1);
  assert.deepEqual(
    groupReactions(out.reactions, "A").map((g) => [g.emoji, g.who.length, g.mine]),
    [
      ["👍", 1, false],
      ["❤️", 2, true],
    ],
  );
  // The list handed in is not changed.
  assert.equal(before.length, 3);
});

test("the same emoji again takes it back", () => {
  const out = chooseReaction([r("A", "👍"), r("B", "👍")], "A", "👍");
  assert.equal(out.remove, true);
  assert.deepEqual(out.reactions, [r("B", "👍")]);
  assert.deepEqual(chooseReaction([r("A", "👍")], "A", "👍").reactions, []);
});

test("several of mine from before the rule end as one whatever is chosen", () => {
  const old = [r("A", "👍"), r("A", "🔥"), r("B", "🔥")];
  // The one in force again: all of mine go.
  assert.deepEqual(chooseReaction(old, "A", "🔥"), { remove: true, reactions: [r("B", "🔥")] });
  // The one hidden behind it: it becomes my only one.
  assert.deepEqual(chooseReaction(old, "A", "👍"), { remove: false, reactions: [r("B", "🔥"), r("A", "👍")] });
});

test("without an identity nothing is guessed", () => {
  assert.deepEqual(chooseReaction([r("B", "👍")], null, "👍"), { remove: false, reactions: [r("B", "👍")] });
});

test("groups count a person once and mark my own", () => {
  const groups = groupReactions([r("B", "👍"), r("A", "👍"), r("A", "🔥"), r("C", "👍")], "A");
  assert.deepEqual(groups, [
    { emoji: "👍", who: ["B", "C"], mine: false },
    { emoji: "🔥", who: ["A"], mine: true },
  ]);
  assert.deepEqual(groupReactions([], "A"), []);
  assert.equal(groupReactions([r("B", "👍")], null)[0].mine, false);
});

test("a chip says who reacted and what a click does, by name", () => {
  const nameOf = (id: string) => ({ A: "You", B: "Bina" })[id] ?? "Unknown";
  const [thumbs, fire] = groupReactions([r("B", "👍"), r("A", "🔥")], "A");
  assert.equal(reactionChipTitle(thumbs, nameOf), "Bina · click to react with 👍 instead");
  assert.equal(reactionChipTitle(fire, nameOf), "You · click to take yours back");
});
