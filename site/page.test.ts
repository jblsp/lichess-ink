import assert from "node:assert/strict";
import { test } from "node:test";
import { startPairing } from "./auth/pair.ts";

const relay = "https://relay.example.org";

function openLink(hash: string, origin = relay) {
  const events: unknown[][] = [];
  const status = { textContent: "" };
  const pairing = { value: "" };
  const form = {
    action: "",
    requestSubmit() {
      events.push(["submit", this.action, pairing.value]);
    },
  };
  startPairing(origin, {
    location: { hash, pathname: "/auth/" },
    history: {
      replaceState(_, __, path) {
        events.push(["clear", path]);
      },
    },
    form,
    pairing,
    status,
  });
  return { events, message: status.textContent };
}

test("reader links clear the fragment and submit once without user input", () => {
  for (const hash of ["#K0B01-23ABC", "#k0b0123abc"]) {
    assert.deepEqual(openLink(hash), {
      events: [
        ["clear", "/auth/"],
        ["submit", relay + "/start", "K0B0123ABC"],
      ],
      message: "",
    });
  }
});

test("missing or malformed links show recovery instructions and never submit", () => {
  for (const hash of [
    "",
    "#123",
    "#K0B01-23ABO",
    "#K0B01--23ABC",
    "#K0B01-23ABC/extra",
  ]) {
    const { events, message } = openLink(hash);
    assert.deepEqual(events, hash ? [["clear", "/auth/"]] : []);
    assert.match(message, /complete URL/);
  }
});
