import DodoPayments from "dodopayments";

const plans = ["monthly", "annual", "founder", "colors"];
const sites = ["https://www.alexpruteanu.cloud", "https://kayber.vercel.app"];
const limit = 1100000;
function checkoutOrigin(env) {
  if (env.DODO_PAYMENTS_ENVIRONMENT === "test_mode" && env.ORIGIN === "http://localhost:18793") return env.ORIGIN;
  return env.DODO_PAYMENTS_ENVIRONMENT === "live_mode"
    ? "https://checkout.dodopayments.com" : "https://test.checkout.dodopayments.com";
}

export async function dispatch(action, input, env, client, home) {
  const products = plans.filter(p => /^pdt_[\w-]+$/.test(env[p.toUpperCase() + "_ID"] || ""));
  if (action === "plans") return { products, test: env.DODO_PAYMENTS_ENVIRONMENT !== "live_mode" };
  if (!products.length) return { error: 503 };
  if (action === "checkout") {
    if (!products.includes(input.plan)) return { error: 400 };
    const product = env[input.plan.toUpperCase() + "_ID"];
    if (env.HOSTED_LINKS === "true") {
      const link = new URL("/buy/" + product, checkoutOrigin(env));
      link.searchParams.set("quantity", "1");
      link.searchParams.set("redirect_url", home + "#support");
      return { url: link.href };
    }
    const session = await client.checkoutSessions.create({
      product_cart: [{ product_id: product, quantity: 1 }],
      return_url: home + "#support", cancel_url: home,
    });
    if (URL.parse(session.checkout_url)?.origin !== checkoutOrigin(env)) return { error: 502 };
    return { url: session.checkout_url };
  }
  if (!["unlock", "save", "load", "remove"].includes(action) ||
      typeof input.key !== "string" || !/^[\w-]{12,160}$/.test(input.key)) return { error: 400 };
  if (action === "save" && (typeof input.data !== "string" || input.data.length > 1000000 ||
      !/^[A-Za-z0-9+/]{64,}={0,2}$/.test(input.data))) return { error: 400 };
  // Validate against the merchant product on every operation, releasing the temporary seat.
  const license = await client.licenses.activate({ license_key: input.key, name: "Kayber web" });
  await client.licenses.deactivate({ license_key: input.key, license_key_instance_id: license.id });
  const plan = products.find(p => env[p.toUpperCase() + "_ID"] === license.product.product_id);
  if (!plan || !license.license_key_id) return { error: 403 };
  if (action === "unlock") return { plan };
  if (plan === "colors") return { error: 403 };
  const backup = env.BACKUPS.getByName(license.license_key_id);
  if (action === "load") return backup.load();
  if (action === "remove") return backup.remove(input.version);
  return backup.save(input.data, input.version ?? null);
}

export default {
  async fetch(req, env) {
    const origin = req.headers.get("Origin");
    const live = env.DODO_PAYMENTS_ENVIRONMENT === "live_mode";
    if (!sites.includes(origin) && (live || !["http://127.0.0.1:8080", "http://localhost:18793"].includes(origin))) return new Response(null,{status:403});
    const headers = { "Access-Control-Allow-Origin": origin, "Access-Control-Allow-Methods":"POST",
      "Access-Control-Allow-Headers":"Content-Type", "Cache-Control":"no-store", Vary:"Origin" };
    const reply = (body, status = 200) => Response.json(body, { status, headers });
    if (req.method === "OPTIONS") return new Response(null, {headers});
    if (req.method !== "POST" || req.headers.get("Content-Type") !== "application/json") return reply({},405);
    // Dodo's public license endpoints require no merchant credentials.
    const token = env.HOSTED_LINKS === "true" ? "public" : env.DODO_PAYMENTS_API_KEY;
    if (env.HOSTED_LINKS !== "true" && !token?.startsWith(live ? "dodo_live_" : "dodo_test_")) return reply({},503);
    if (live && (!env.REQUESTS || !(await env.REQUESTS.limit({key: req.headers.get("CF-Connecting-IP") || "unknown"})).success)) return reply({},429);
    const size = Number(req.headers.get("Content-Length"));
    if (!size || size > limit) return reply({},413);
    const input = await req.json().catch(() => null);
    if (!input || typeof input !== "object") return reply({},400);
    const client = new DodoPayments({ bearerToken: token, maxRetries: 0,
      timeout: 8000, environment: live ? "live_mode" : "test_mode" });
    try {
      const result = await dispatch(new URL(req.url).pathname.slice(1), input, env, client,
        origin + (origin === sites[0] || origin === "http://localhost:18793" ? "/kayber/" : "/"));
      return reply(result, result.error || (result.conflict ? 409 : 200));
    } catch (err) {
      return reply({}, [400,404,422].includes(err.status) ? 403 : 502);
    }
  }
};
