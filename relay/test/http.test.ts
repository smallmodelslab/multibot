import assert from "node:assert/strict";
import { test } from "node:test";

import { ask } from "../../src/shared/peer";
import { json, signed } from "../src/http";

test("a signed POST still verifies when an empty body arrives as no stream", async () => {
  const address = "example.org/cloud/test";
  const code = "a pairing code";
  const response = await ask(address, code, "", {
    body: "",
    fetch: async (url, { headers, method }) => {
      const request = new Request(url, { headers, method });
      const from = await signed(request, code, address, "/openbots");
      assert.ok(from);
      return json(200, from.body, from.proof);
    },
  });
  assert.equal(await response.json(), "");
});
