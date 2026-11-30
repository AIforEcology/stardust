// Shared vectors for token extraction (subscriber-client/conformance/extract.json). The native
// core's gateway and CLI pass the same file (docs/architecture/native-clients.md §10.2).

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { extract, type Provider } from "../src/extract.ts";

interface Case {
  name: string;
  provider?: Provider;
  model?: string;
  response: unknown;
  expected: { provider: string; model: string; tokens_in: number; tokens_out: number; tokens_cached_in: number | null } | null;
}

test("API usage extraction matches the shared vectors", () => {
  const { cases } = JSON.parse(readFileSync(new URL("../../conformance/extract.json", import.meta.url), "utf8")) as { cases: Case[] };
  for (const c of cases) {
    const got = extract(c.response, c.provider, c.model);
    const shaped = got
      ? { provider: got.provider, model: got.model, tokens_in: got.tokensIn, tokens_out: got.tokensOut, tokens_cached_in: got.tokensCachedIn ?? null }
      : null;
    assert.deepEqual(shaped, c.expected, c.name);
  }
});
