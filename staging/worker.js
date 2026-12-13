import plans from "./values.json";
import accounts from "../accounts/worker.js";
import support from "../support/worker.js";
import rooms from "../rooms/worker.js";
export { Directory, History } from "../accounts/worker.js";
export { ProfileBackup } from "../support/index.js";
export { RaceRoom } from "../rooms/worker.js";

const origin = "http://localhost:18793";
const app = "/kayber/";
const config = {
  ORIGIN: origin,
  DODO_PAYMENTS_ENVIRONMENT: "test_mode",
  DODO_PAYMENTS_API_KEY: "dodo_test_simulation",
  LICENSE_WRAP_KEY: "local-only",
  ...Object.fromEntries(
    Object.entries(plans).map(([plan, value]) => [
      plan.toUpperCase() + "_ID",
      value.id,
    ]),
  ),
};

async function checkout(req, env, id) {
  const order = await env.ORDERS.get(id, "json");
  if (!order) return new Response("Unknown test order", { status: 404 });
  if (req.method === "POST" && order.status === "processing") {
    const paid = (await req.formData()).get("action") === "pay";
    order.status = paid ? "succeeded" : "cancelled";
    await env.ORDERS.put(id, JSON.stringify(order));
    if (!paid) return Response.redirect(origin + app, 303);
  }
  const plan = Object.values(plans).find((value) => value.id === order.product);
  if (!plan) return new Response("Unknown product", { status: 400 });
  const receipt = order.status === "succeeded";
  return new Response(
    `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
    <title>Kayber · Local checkout</title><style>body{background:#101316;color:#e8ecef;font:17px/1.6 system-ui;margin:12vh auto;width:min(90%,480px)}small,a{color:#7cddd5}button{background:#ff8255;padding:12px 18px;border:0;border-radius:7px;font:inherit;cursor:pointer;margin-right:12px}button+button{background:#c4cacf}code{overflow-wrap:anywhere}</style>
    <small>KAYBER / LOCAL STAGING</small><h1>${receipt ? "Test purchase complete" : "Simulate checkout"}</h1>
    <p>${order.product.slice(4)} · USD ${(plan.cents / 100).toFixed(2)} · No card required. No money moves.</p>
    ${
      receipt
        ? `<p>Test license for guest recovery<br><code>${id}</code></p><a href="/kayber/#support">Return to Kayber</a>`
        : '<form method="post"><button name="action" value="pay">Simulate payment</button><button name="action" value="cancel">Cancel</button></form>'
    }`,
    {
      headers: {
        "content-type": "text/html;charset=utf-8",
        "cache-control": "no-store",
      },
    },
  );
}

export default {
  async fetch(req, bindings) {
    const { origin: host, pathname: path } = new URL(req.url);
    if (
      host !== origin ||
      (req.headers.has("Origin") && req.headers.get("Origin") !== origin)
    )
      return new Response("Use " + origin + app, { status: 403 });
    const env = {
      ...config,
      GOOGLE_ID: bindings.STAGING_GOOGLE_ID,
      GOOGLE_SECRET: bindings.STAGING_GOOGLE_SECRET,
      GITHUB_ID: bindings.STAGING_GITHUB_ID,
      GITHUB_SECRET: bindings.STAGING_GITHUB_SECRET,
      DIRECTORY: bindings.DIRECTORY,
      HISTORY: bindings.HISTORY,
      LIMIT: bindings.LIMIT,
      BACKUPS: bindings.BACKUPS,
      ROOMS: bindings.ROOMS,
    };
    // A real service binding sets Content-Length for a string request body.
    env.SUPPORT = {
      fetch: (url, init) => {
        const request = new Request(url, init);
        request.headers.set(
          "Content-Length",
          String(new TextEncoder().encode(init.body).length),
        );
        return support.fetch(request, env);
      },
    };
    if (req.headers.get("Upgrade") === "websocket")
      return rooms.fetch(req, env);
    if (path.startsWith(app + "api/")) return accounts.fetch(req, env);
    if (path.startsWith("/support/"))
      return support.fetch(new Request(origin + path.slice(8), req), env);
    if (/^\/checkout\/[a-f0-9-]{36}$/.test(path))
      return checkout(req, bindings, path.slice(10));
    if (path === "/favicon.ico")
      return bindings.ASSETS.fetch(origin + "/keybr-rs.svg");
    if (path === "/" || path === "/kayber")
      return Response.redirect(origin + app, 302);
    if (!path.startsWith(app)) return new Response(null, { status: 404 });
    const asset =
      path.slice(app.length) + (path.endsWith("/") ? "index.html" : "");
    const res = await bindings.ASSETS.fetch(origin + "/" + asset);
    if (asset !== "index.html") return res;
    const page = new HTMLRewriter()
      .on("html", {
        element(e) {
          if (bindings.RACE_PIN)
            e.setAttribute("data-race-pin", bindings.RACE_PIN);
        },
      })
      .on("title", { element: (e) => e.prepend("[Staging] ") })
      .on("footer", {
        element: (e) =>
          e.prepend(
            '<div style="text-align:center;color:#ffaf73;font:12px/20px system-ui">Local staging · Simulated payments · No charges</div>',
            { html: true },
          ),
      })
      .transform(res);
    page.headers.set(
      "Content-Security-Policy",
      "connect-src 'self' ws://localhost:18793 https://127.0.0.1:4433; form-action 'self'",
    );
    return page;
  },
};
