import test from "node:test";
import assert from "node:assert/strict";
import { createSessionRules, normalizeDomain, normalizeWebsites } from "../rules.js";

test("normalizes a URL to its hostname", () => {
  assert.equal(normalizeDomain(" HTTPS://Docs.Rust-Lang.org/book/ "), "docs.rust-lang.org");
});

test("normalizes trailing dots, case, and ports", () => {
  assert.equal(normalizeDomain("Example.COM."), "example.com");
  assert.equal(normalizeDomain("Example.com:8443/path"), "example.com");
});

test("rejects malformed and unsupported website entries", () => {
  for (const value of [
    "", "ftp://example.com", "https://user@example.com", "example.com@evil.com",
    "example.com:0", "example.com:70000", "example.com:bad", "bad..domain",
    "-bad.com", "bad domain.com",
  ]) {
    assert.throws(() => normalizeDomain(value), value);
  }
});

test("creates block rules and domain-scoped allow rules for each unique domain", () => {
  const rules = createSessionRules(["example.com", "https://docs.example.com/path", "example.com"]);
  assert.equal(rules.length, 4);
  assert.deepEqual(rules.slice(0, 2).map((rule) => rule.action.type), ["block", "block"]);
  assert.equal(rules[2].action.type, "allow");
  assert.deepEqual(rules[2].condition.requestDomains, ["example.com"]);
  assert.ok(rules[2].condition.resourceTypes.includes("main_frame"));
  assert.ok(rules[2].condition.resourceTypes.includes("sub_frame"));
  assert.ok(rules[2].condition.resourceTypes.includes("image"));
  assert.deepEqual(rules[3].condition.requestDomains, ["docs.example.com"]);
});

test("an empty allowlist blocks HTTP and HTTPS without adding exceptions", () => {
  const rules = createSessionRules([]);
  assert.equal(rules.length, 2);
  assert.equal(rules[0].condition.urlFilter, "|http://");
  assert.equal(rules[1].condition.urlFilter, "|https://");
  assert.ok(rules[0].condition.resourceTypes.includes("main_frame"));
  assert.ok(rules[1].condition.resourceTypes.includes("sub_frame"));
});

test("normalizeWebsites canonicalizes and dedupes for the session fingerprint", () => {
  assert.deepEqual(
    normalizeWebsites(["Example.COM", "https://docs.example.com/path", "example.com"]),
    ["example.com", "docs.example.com"],
  );
  assert.throws(() => normalizeWebsites("example.com"));
  assert.throws(() => normalizeWebsites(Array.from({ length: 4001 }, (_, i) => `site${i}.example`)));
});

test("refuses more than the session rule budget", () => {
  assert.throws(() => createSessionRules(Array.from({ length: 4001 }, (_, index) => `site${index}.example`)));
});
