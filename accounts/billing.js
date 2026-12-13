import DodoPayments from "dodopayments";

const encode = (value) => new TextEncoder().encode(value);
async function wrap(secret, uid, key, saved) {
  const aes = await crypto.subtle.importKey(
    "raw",
    await crypto.subtle.digest("SHA-256", encode(secret)),
    "AES-GCM",
    false,
    ["encrypt", "decrypt"],
  );
  const iv = saved?.iv ?? crypto.getRandomValues(new Uint8Array(12));
  const params = { name: "AES-GCM", iv, additionalData: encode(uid) };
  if (saved)
    return new TextDecoder().decode(
      await crypto.subtle.decrypt(params, aes, saved.data),
    );
  return { iv, data: await crypto.subtle.encrypt(params, aes, encode(key)) };
}

// Only the server-created session saved on this account can grant a license.
export async function fulfilled(client, pending) {
  const session = await client.checkoutSessions.retrieve(pending.id);
  if (
    session.id !== pending.id ||
    session.payment_status !== "succeeded" ||
    !session.payment_id
  )
    return;
  const payment = await client.payments.retrieve(session.payment_id);
  if (
    payment.payment_id !== session.payment_id ||
    payment.status !== "succeeded" ||
    (payment.checkout_session_id && payment.checkout_session_id !== pending.id)
  )
    return;
  const customer_id = payment.customer.customer_id;
  if (!customer_id) return;
  const { items } = await client.licenseKeys.list({
    customer_id,
    product_id: pending.product,
    status: "active",
    page_size: 50,
  });
  return items.find(
    (l) =>
      l.status === "active" &&
      l.product_id === pending.product &&
      l.customer_id === customer_id &&
      (l.payment_id === payment.payment_id ||
        (l.subscription_id &&
          (payment.subscription_ids ?? [payment.subscription_id]).includes(
            l.subscription_id,
          ))),
  )?.key;
}

export async function billing(env, store, body) {
  const { action, uid } = body;
  if (!env.LICENSE_WRAP_KEY) return { error: 503 };
  const saved = await store.purchase();
  const replace = (value) => store.replacePurchase(saved.revision, value);
  const live = env.DODO_PAYMENTS_ENVIRONMENT === "live_mode";
  const automatic = !!env.DODO_PAYMENTS_API_KEY?.startsWith(
    live ? "dodo_live_" : "dodo_test_",
  );
  const client =
    automatic &&
    new DodoPayments({
      bearerToken: env.DODO_PAYMENTS_API_KEY,
      environment: live ? "live_mode" : "test_mode",
      maxRetries: 0,
      timeout: 4500,
    });
  const support = async (op, input) => {
    const res = await env.SUPPORT.fetch(
      "https://kayber-support-production.alexpruteanu.workers.dev/" + op,
      {
        method: "POST",
        headers: { Origin: env.ORIGIN, "Content-Type": "application/json" },
        body: JSON.stringify(input),
      },
    );
    return res.ok ? res.json() : { error: res.status };
  };
  if (action === "unlink") return (await replace({})) ? {} : { error: 409 };
  if (action === "checkout") {
    if (!["monthly", "annual", "founder", "colors"].includes(body.plan))
      return { error: 400 };
    if (!automatic) return support("checkout", { plan: body.plan });
    const product = env[body.plan.toUpperCase() + "_ID"];
    const home = env.ORIGIN + "/kayber/";
    let session;
    try {
      session = await client.checkoutSessions.create({
        product_cart: [{ product_id: product, quantity: 1 }],
        return_url: home + "#support",
        cancel_url: home,
      });
    } catch (error) {
      // Only fall back on definite authorization failures. A timeout may have created a session.
      if (error.status !== 403 && error.status !== 401) throw error;
      const link = await support("checkout", { plan: body.plan });
      return { ...link, receiptRequired: true };
    }
    if (!session.session_id || !session.checkout_url) return { error: 502 };
    if (
      !(await replace({
        pending: {
          id: session.session_id,
          product,
          until: Date.now() + 86400000,
        },
      }))
    )
      return { error: 409 };
    return { url: session.checkout_url };
  }
  if (action === "restore" || action === "unlock") {
    let key;
    if (action === "unlock") key = body.key;
    else if (saved.license)
      key = await wrap(env.LICENSE_WRAP_KEY, uid, null, saved.license);
    else if (automatic && saved.pending?.until > Date.now()) {
      key = await fulfilled(client, saved.pending);
      if (!key) return { automatic, pending: true };
    } else return { automatic };
    const result = await support("unlock", { key });
    if (result.error) return result;
    if (!saved.license || action === "unlock") {
      if (
        !(await replace({
          license: await wrap(env.LICENSE_WRAP_KEY, uid, key),
        }))
      )
        return { error: 409 };
    }
    return { plan: result.plan, automatic };
  }
  if (!["save", "load", "remove"].includes(action) || !saved.license)
    return { error: 403 };
  const key = await wrap(env.LICENSE_WRAP_KEY, uid, null, saved.license);
  return support(action, { key, data: body.data, version: body.version });
}
