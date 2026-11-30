// The shared vectors in subscriber-client/conformance/. The native core (stargrain-core) passes the
// same files, so the extension and the desktop and mobile apps can't drift apart
// (docs/architecture/native-clients.md §10.2). Change a rule here and there, then the vectors.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { accountTurn, fingerprint, hiddenCharsEstimate, remember } from "../src/context.ts";
import { estimateTokens } from "../src/estimate.ts";
import { badgeText, codeParts, energySourceLabel, fmt, fmtArea, fmtUsd, forestM2, fossilCo2G, GRADE_COLORS, treeIcons } from "../src/format.ts";
import { parseChatGPTSlug, parseClaudeModel, parseGeminiMode, SITES } from "../src/sites.ts";
import { ReplyTracker } from "../src/tracker.ts";

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Any = any;
const vectors = (name: string): Any => JSON.parse(readFileSync(new URL(`../../conformance/${name}`, import.meta.url), "utf8"));

const PARSERS: Record<string, (s: string) => string | undefined> = {
  claude_label: parseClaudeModel,
  chatgpt_slug: parseChatGPTSlug,
  gemini_mode: parseGeminiMode,
};

test("model labels", () => {
  for (const c of vectors("model-labels.json").cases) {
    assert.equal(PARSERS[c.parser](c.input) ?? null, c.expected, JSON.stringify(c));
  }
});

test("site adapters match the shared adapter file", () => {
  const apps = JSON.parse(readFileSync(new URL("../../adapters/apps.json", import.meta.url), "utf8")).apps as Any[];
  for (const site of SITES) {
    const app = apps.find((a) => a.id === site.id);
    assert.ok(app, `${site.id} is in adapters/apps.json`);
    assert.equal(app.provider, site.provider);
    assert.deepEqual(app.surfaces.web.hosts, site.hosts);
    assert.equal(app.surfaces.web.verified, site.verified);
  }
});

test("context accounting, fingerprints and token estimates", () => {
  const v = vectors("context.json");
  for (const c of v.fingerprint) assert.equal(fingerprint(c.text), c.expected);
  for (const c of v.account_turn) assert.deepEqual(accountTurn(c.prior, c.user, c.reply), c.expected);
  for (const c of v.hidden_chars_estimate) assert.equal(hiddenCharsEstimate(c.spacer_px, c.rendered_chars, c.rendered_px), c.expected);
  for (const c of v.remember) assert.deepEqual(Object.entries(remember(Object.fromEntries(c.totals), c.key, c.value, c.max)), c.expected);
  for (const c of v.estimate_tokens) assert.equal(estimateTokens(c.chars), c.expected);
});

test("formatting", () => {
  const v = vectors("format.json");
  for (const c of v.badge_text) assert.equal(badgeText(c.code), c.expected);
  for (const c of v.grade_color) assert.equal(GRADE_COLORS[c.grade], c.expected);
  for (const c of v.fmt) assert.equal(fmt(c.n, c.unit), c.expected, JSON.stringify(c));
  for (const c of v.fmt_usd) assert.equal(fmtUsd(c.n), c.expected, JSON.stringify(c));
  for (const c of v.code_parts) assert.equal(codeParts(c.code), c.expected);
  for (const c of v.energy_source_label) assert.equal(energySourceLabel(c.input), c.expected);
  for (const c of v.fossil_co2_g) assert.ok(Math.abs(fossilCo2G(c.energy_wh, c.fuel) - c.expected) < 1e-12);
  for (const c of v.forest_m2) assert.ok(Math.abs(forestM2(c.co2e_g) - c.expected) < 1e-12);
  for (const c of v.fmt_area) assert.equal(fmtArea(c.m2), c.expected, JSON.stringify(c));
  for (const c of v.tree_icons) assert.equal(treeIcons(c.m2), c.expected);
});

test("ReplyTracker decisions", () => {
  for (const sc of vectors("tracker.json").scenarios) {
    const tracker = new ReplyTracker<{ id: string }>(sc.stable_polls ?? 2);
    const els = new Map<string, { id: string }>();
    const el = (id: string) => els.get(id) ?? els.set(id, { id }).get(id)!;
    sc.steps.forEach((step: Any, i: number) => {
      const got: Any[] = [];
      for (let n = 0; n < (step.repeat ?? 1); n++) {
        const turns = step.turns.map((t: Any) => ({ el: el(t.id), kind: t.kind, chars: t.chars, streaming: t.streaming ?? false }));
        for (const f of tracker.observe(turns)) got.push({ reply: f.reply.el.id, chars: f.reply.chars, user: f.user?.el.id ?? null });
      }
      assert.deepEqual(got, sc.expected[i], `${sc.name}, step ${i}`);
    });
  }
});
