import test from "node:test";
import assert from "node:assert/strict";
import { billing, fulfilled } from "./billing.js";
import { identify } from "./oauth.js";

test("both OAuth exchanges reject redirects in Workers without unsupported redirect:error", async (t) => {
  t.mock.method(globalThis, "fetch", async (url, options) => {
    assert.equal(options.redirect, "manual");
    if (options.method === "POST") {
      assert.equal(
        new URLSearchParams(options.body).get("code_verifier"),
        "proof",
      );
      return Response.json({ access_token: "ok" });
    }
    return Response.json({ sub: "google-id", id: 123 });
  });
  for (const kind of ["github", "google"]) {
    assert.equal(
      await identify(kind, { ORIGIN: "https://example.org" }, "code", "proof"),
      kind === "github" ? "123" : "google-id",
    );
  }
});

test("only paid sessions with matching customer, product and transaction activate", async () => {
  const pending = { id: "session", product: "pdt_monthly" };
  const session = {
    id: "session",
    payment_status: "succeeded",
    payment_id: "pay",
  };
  const payment = {
    payment_id: "pay",
    status: "succeeded",
    customer: { customer_id: "buyer" },
    subscription_ids: ["sub"],
  };
  const license = {
    status: "active",
    payment_id: "pay",
    customer_id: "buyer",
    product_id: pending.product,
    key: "paid-license",
  };
  const client = {
    checkoutSessions: { retrieve: async () => session },
    payments: { retrieve: async () => payment },
    licenseKeys: { list: async () => ({ items: [license] }) },
  };
  assert.equal(await fulfilled(client, pending), "paid-license");
  for (const [obj, field, bad] of [
    [session, "id", "foreign"],
    [session, "payment_status", "processing"],
    [payment, "status", "failed"],
    [license, "status", "expired"],
    [license, "payment_id", "other"],
    [license, "customer_id", "foreign"],
    [license, "product_id", "other"],
  ]) {
    const previous = obj[field];
    obj[field] = bad;
    assert.equal(await fulfilled(client, pending), undefined);
    obj[field] = previous;
  }
  license.payment_id = null;
  license.subscription_id = "sub";
  assert.equal(await fulfilled(client, pending), "paid-license");
});

test("linked license stays encrypted, bound to account, and can be removed", async () => {
  let value = {};
  const store = {
    purchase: async () => value,
    replacePurchase: async (_, next) => {
      value = next;
      return true;
    },
  };
  const key = "license-example";
  const env = {
    LICENSE_WRAP_KEY: "test",
    SUPPORT: {
      fetch: async (_, request) => {
        assert.equal(JSON.parse(request.body).key, key);
        return Response.json({ plan: "monthly" });
      },
    },
  };
  const call = (action, fields = {}) =>
    billing(env, store, { action, uid: "a", ...fields });
  assert.equal(
    (await call("restore", { plan: "monthly", payment_id: "fake" })).plan,
    undefined,
  );
  assert.equal((await call("unlock", { key })).plan, "monthly");
  assert.ok(value.license.data instanceof ArrayBuffer);
  assert.equal((await call("restore")).plan, "monthly");
  await assert.rejects(call("restore", { uid: "b" }));
  await call("unlink");
  assert.equal((await call("load")).error, 403);
});

test("checkout through the SDK restores without exposing the license to the browser", async (t) => {
  let value = {};
  const store = {
    purchase: async () => value,
    replacePurchase: async (_, next) => {
      value = next;
      return true;
    },
  };
  const key = "test-license-from-dodo";
  const env = {
    ORIGIN: "https://example.org",
    MONTHLY_ID: "pdt_monthly",
    LICENSE_WRAP_KEY: "test",
    DODO_PAYMENTS_API_KEY: "dodo_test_mock",
    SUPPORT: {
      fetch: async (_, request) => {
        assert.equal(JSON.parse(request.body).key, key);
        return Response.json({ plan: "monthly" });
      },
    },
  };
  const url = "https://test.checkout.dodopayments.com/example";
  t.mock.method(globalThis, "fetch", async (input, options) => {
    const path = new URL(input.url ?? input);
    assert.equal(path.hostname, "test.dodopayments.com");
    switch (path.pathname) {
      case "/checkouts":
        assert.equal(
          JSON.parse(options.body).product_cart[0].product_id,
          env.MONTHLY_ID,
        );
        return Response.json({ session_id: "ses", checkout_url: url });
      case "/checkouts/ses":
        return Response.json({
          id: "ses",
          payment_id: "py",
          payment_status: "succeeded",
        });
      case "/payments/py":
        return Response.json({
          payment_id: "py",
          customer: { customer_id: "buyer" },
          status: "succeeded",
        });
      case "/license_keys":
        return Response.json({
          items: [
            {
              product_id: "pdt_monthly",
              payment_id: "py",
              customer_id: "buyer",
              status: "active",
              key,
            },
          ],
        });
      default:
        throw Error(path.pathname);
    }
  });
  const call = (action) =>
    billing(env, store, {
      action,
      uid: "user",
      plan: "monthly",
      product_id: "fake",
    });
  assert.deepEqual(await call("checkout"), { url });
  assert.equal(value.pending.id, "ses");
  assert.deepEqual(await call("restore"), { automatic: true, plan: "monthly" });
  assert.equal(value.pending, undefined);
  assert.deepEqual(await call("restore"), { automatic: true, plan: "monthly" });
});

test("permission denial offers hosted checkout but ambiguous failure does not", async (t) => {
  let status = 403;
  t.mock.method(globalThis, "fetch", async () =>
    Response.json({ code: "denied" }, { status }),
  );
  const url = "https://test.checkout.dodopayments.com/buy/pdt_monthly";
  const env = {
    ORIGIN: "https://example.org",
    MONTHLY_ID: "pdt_monthly",
    LICENSE_WRAP_KEY: "test",
    DODO_PAYMENTS_API_KEY: "dodo_test_mock",
    SUPPORT: { fetch: async () => Response.json({ url }) },
  };
  const call = () =>
    billing(
      env,
      { purchase: async () => ({}) },
      { action: "checkout", uid: "user", plan: "monthly" },
    );
  assert.deepEqual(await call(), { url, receiptRequired: true });
  status = 502;
  await assert.rejects(call(), { status: 502 });
});
