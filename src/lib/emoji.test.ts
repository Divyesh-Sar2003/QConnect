// Run with `npm test` (Node's own test runner; no extra packages).
import assert from "node:assert/strict";
import fs from "node:fs";
import { test } from "node:test";
import {
  hasSkinTones,
  isKeycap,
  nativeOf,
  parseRecent,
  parseTone,
  pushRecent,
  recentEntries,
  searchEmoji,
  type EmojiData,
} from "./emoji.ts";

const data = JSON.parse(
  fs.readFileSync(new URL("../../node_modules/@emoji-mart/data/sets/15/native.json", import.meta.url), "utf8"),
) as EmojiData;

/** Code points of a string, as hex. */
const cps = (s: string) => [...s].map((c) => c.codePointAt(0)!.toString(16)).join(" ");
/** The same in the data set's own notation: at least four digits, joined by "-". */
const unified = (s: string) => [...s].map((c) => c.codePointAt(0)!.toString(16).padStart(4, "0")).join("-");

test("the data set is complete and every emoji is plain Unicode text", () => {
  assert.equal(data.categories.length, 8);
  const listed = data.categories.flatMap((c) => c.emojis);
  assert.ok(listed.length > 1800, `${listed.length} emoji`);
  assert.equal(new Set(listed).size, listed.length, "no emoji listed twice");
  for (const id of listed) {
    const e = data.emojis[id];
    assert.ok(e, id);
    assert.ok(e.skins.length === 1 || e.skins.length === 6, `${id}: ${e.skins.length} skins`);
    for (const s of e.skins) {
      // What the picker hands out is exactly the code points the data names.
      assert.equal(unified(s.native), s.unified, id);
      // The engine accepts a reaction of at most 16 characters (code points).
      assert.ok([...s.native].length <= 16, `${id} is ${[...s.native].length} code points`);
      // Survives being written as JSON and read back, as it is on the way to the engine.
      assert.equal(JSON.parse(JSON.stringify(s.native)), s.native);
    }
  }
});

test("skin tones", () => {
  const thumbs = data.emojis["+1"];
  assert.ok(hasSkinTones(thumbs));
  assert.equal(cps(nativeOf(thumbs)), "1f44d");
  assert.equal(cps(nativeOf(thumbs, 3)), "1f44d 1f3fd");
  assert.equal(cps(nativeOf(thumbs, 5)), "1f44d 1f3ff");
  // An emoji without tones is the same whatever tone is chosen.
  const fire = data.emojis["fire"];
  assert.ok(!hasSkinTones(fire));
  assert.equal(nativeOf(fire, 4), nativeOf(fire));
  // A tone inside a joined sequence: the modifier follows the person, not the end.
  const tech = data.emojis["technologist"];
  assert.equal(cps(nativeOf(tech, 2)), "1f9d1 1f3fc 200d 1f4bb");
});

test("flags and joined sequences keep every code point", () => {
  assert.equal(cps(nativeOf(data.emojis["flag-in"])), "1f1ee 1f1f3");
  assert.equal(cps(nativeOf(data.emojis["flag-england"])), "1f3f4 e0067 e0062 e0065 e006e e0067 e007f");
  assert.equal(cps(nativeOf(data.emojis["rainbow-flag"])), "1f3f3 fe0f 200d 1f308");
  assert.equal(cps(nativeOf(data.emojis["heart"])), "2764 fe0f");
  assert.equal(cps(nativeOf(data.emojis["man-woman-girl-boy"])), "1f468 200d 1f469 200d 1f467 200d 1f466");
});

test("keycaps are recognized (they are drawn by the system font)", () => {
  const keycaps = Object.values(data.emojis).filter(isKeycap);
  assert.equal(keycaps.length, 12, keycaps.map((e) => e.id).join(","));
  assert.ok(isKeycap(data.emojis["one"]) && isKeycap(data.emojis["hash"]));
  assert.ok(!isKeycap(data.emojis["100"]) && !isKeycap(data.emojis["+1"]));
});

test("search", () => {
  const ids = (q: string, n = 5) => searchEmoji(data, q, n).map((e) => e.id);
  assert.deepEqual(searchEmoji(data, "   "), []);
  assert.equal(ids("thumbs up", 1)[0], "+1");
  assert.equal(ids("fire", 1)[0], "fire");
  assert.ok(ids("india", 3).includes("flag-in"));
  assert.ok(ids("cry", 10).includes("cry"));
  // Every word has to match; order and case do not matter.
  assert.ok(ids("FLAG india", 3).includes("flag-in"));
  assert.ok(ids("india flag", 3).includes("flag-in"));
  assert.deepEqual(ids("flag zzzz"), []);
  // The emoji called exactly that comes first, before longer names that contain it.
  const fire = ids("fire", 40);
  assert.equal(fire[0], "fire");
  assert.ok(fire.includes("firefighter") && fire.indexOf("fire") < fire.indexOf("firefighter"));
  // A word of the name beginning with the query ranks above a mere keyword match.
  const heart = searchEmoji(data, "heart", 10);
  assert.ok(heart.every((e) => /\bheart/i.test(e.name)), heart.map((e) => e.name).join(", "));
  // Keywords are searched too ("lol" is not in any name).
  assert.ok(ids("lol", 10).length > 0);
  assert.equal(searchEmoji(data, "a", 7).length, 7, "the limit holds");
  // Characters that mean something in a pattern are just text.
  assert.doesNotThrow(() => searchEmoji(data, "(.*)[+"));
});

test("recently used", () => {
  let list: string[] = [];
  for (const id of ["fire", "+1", "fire", "cry"]) list = pushRecent(list, id);
  assert.deepEqual(list, ["cry", "fire", "+1"]);
  for (let i = 0; i < 40; i++) list = pushRecent(list, `x${i}`);
  assert.equal(list.length, 24);
  assert.equal(list[0], "x39");
  // Ids that are not in the data (an older or newer version wrote them) are skipped.
  assert.deepEqual(recentEntries(data, ["fire", "no-such-emoji", "+1"]).map((e) => e.id), ["fire", "+1"]);
});

test("stored preferences that are damaged fall back to defaults", () => {
  assert.equal(parseTone("3"), 3);
  assert.equal(parseTone(5), 5);
  for (const bad of ["9", "x", null, undefined, -1, 2.5, {}]) assert.equal(parseTone(bad), 0);
  assert.deepEqual(parseRecent('["fire","+1"]'), ["fire", "+1"]);
  assert.deepEqual(parseRecent('["fire",3,null]'), ["fire"]);
  for (const bad of [null, "", "{", '{"a":1}', "42"]) assert.deepEqual(parseRecent(bad), []);
});
