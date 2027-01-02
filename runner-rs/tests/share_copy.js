const assert = require("assert");
const path = require("path");
const share = require(path.join(__dirname, "..", "public", "share.js"));

const stats = share.statsFromStatus({
  researchCause: "epilepsy",
  researchCauses: [{ id: "epilepsy", cause: "Epilepsy", noun: "slices" }],
  catalogs: [{ id: "epilepsy", cause: "Epilepsy" }],
  balances: { verifiedUniqueSlices: 32075 },
  deviceId: "secret-device",
  hardware: { hostname: "lab-pc" },
});

assert.strictEqual(stats.verifiedUnits, 32075);
assert.strictEqual(share.canShareVolunteer(stats), true);
assert.strictEqual(share.canShareVolunteer({ verifiedUnits: 0 }), false);

const text = share.volunteerShareText(stats);
assert.match(text, /My PC has analyzed 32,075 slices of Epilepsy research data with Pale Blue Dot/);
assert.match(text, /Lend your device & earn:/);
assert.match(text, /https:\/\/pfaustino\.github\.io\/pale-blue-dot\/\?ref=share&cause=epilepsy/);
assert.strictEqual(share.containsPrivateData(text), false);
assert.doesNotMatch(text, /secret-device|lab-pc|deviceId|hostname/i);

const researcher = share.researcherShareText();
assert.match(researcher, /post a job here/);
assert.match(researcher, /view=researcher/);
assert.doesNotMatch(researcher, /cure/i);
assert.strictEqual(share.containsPrivateData(researcher), false);

const intent = share.xIntentUrl(text, share.volunteerShareUrl("epilepsy"));
assert.match(intent, /^https:\/\/x\.com\/intent\/post\?/);
assert.match(share.mailtoUrl("Research computing with Pale Blue Dot", researcher), /^mailto:\?subject=/);

const dirty = share.statsFromStatus({
  researchCause: "epilepsy",
  researchCauses: [{ id: "epilepsy", cause: "Epilepsy <script>", noun: "slices" }],
  balances: { verifiedUniqueSlices: 2 },
});
assert.strictEqual(dirty.causeName, "");
assert.doesNotMatch(share.volunteerShareText(dirty), /script/);

console.log("share copy ok");
