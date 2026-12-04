import { test } from "node:test";
import assert from "node:assert/strict";
import { allowedSignalUrl, allowedUpstream, originAllowed, upstreamHeaders } from "./rules.ts";

test("upstream allow-list", () => {
  assert.ok(allowedUpstream("https://api.nrd.nie.163.com"));
  assert.ok(allowedUpstream("https://api.nrd.nie.163.com/"));
  for (const bad of ["http://api.nrd.nie.163.com", "https://evil.com", "https://nie.163.com.evil.com", "https://a.nie.163.com@evil.com",
    "https://user@api.nrd.nie.163.com", "https://127.0.0.1", "https://api.nrd.nie.163.com/?x=1", "not a url"]) {
    assert.equal(allowedUpstream(bad), null, bad);
  }
});

test("signal target allow-list", () => {
  assert.ok(allowedSignalUrl("wss://sig-3303-g.nrd.nie.163.com/socket.io/?transport=websocket&EIO=4"));
  for (const bad of ["ws://sig.nrd.nie.163.com/", "https://sig.nrd.nie.163.com/", "wss://evil.com/", "wss://x.nie.163.com.evil.com/",
    "wss://u:p@sig.nrd.nie.163.com/", "wss://127.0.0.1/", "nope"]) {
    assert.equal(allowedSignalUrl(bad), null, bad);
  }
});

test("header mapping renames and drops", () => {
  const out = upstreamHeaders(new Headers([["x-relay-ua", "UA"], ["x-relay-cookie", "c=1"], ["x-param-ts", "1"], ["authorization", "Bearer t"],
    ["cookie", "relay-site=1"], ["origin", "http://x"], ["x-forwarded-for", "1.2.3.4"], ["content-type", "application/json"]]));
  assert.equal(out.get("user-agent"), "UA");
  assert.equal(out.get("cookie"), "c=1");
  assert.equal(out.get("x-param-ts"), "1");
  assert.equal(out.get("authorization"), "Bearer t");
  assert.equal([...out.keys()].length, 5);
});

test("origin rules", () => {
  const allow = ["https://pages.example"];
  assert.equal(originAllowed(new Headers(), "r.example", allow), null);
  assert.equal(originAllowed(new Headers({ origin: "https://r.example" }), "r.example", allow), null);
  assert.equal(originAllowed(new Headers({ origin: "https://pages.example" }), "r.example", allow), "https://pages.example");
  assert.equal(originAllowed(new Headers({ origin: "https://evil.example" }), "r.example", allow), false);
});
