// Replaces the provider SDK only in the local Wrangler bundle.
import { env } from "cloudflare:workers";
const order = (id) => env.ORDERS.get(id, "json");

export default class LocalDodo {
  checkoutSessions = {
    async create({ product_cart }) {
      const id = crypto.randomUUID();
      await env.ORDERS.put(
        id,
        JSON.stringify({
          product: product_cart[0].product_id,
          status: "processing",
        }),
      );
      return {
        session_id: id,
        checkout_url: "http://localhost:18793/checkout/" + id,
      };
    },
    async retrieve(id) {
      return { id, payment_id: id, payment_status: (await order(id))?.status };
    },
  };
  payments = {
    async retrieve(id) {
      return {
        payment_id: id,
        checkout_session_id: id,
        status: (await order(id))?.status,
        customer: { customer_id: id },
      };
    },
  };
  licenseKeys = {
    async list({ customer_id: id }) {
      const saved = await order(id);
      return {
        items:
          saved?.status === "succeeded"
            ? [
                {
                  customer_id: id,
                  payment_id: id,
                  product_id: saved.product,
                  status: "active",
                  key: id,
                },
              ]
            : [],
      };
    },
  };
  licenses = {
    async activate({ license_key: id }) {
      const saved = await order(id);
      if (saved?.status !== "succeeded")
        throw Object.assign(Error("Invalid test license"), { status: 404 });
      return { id, license_key_id: id, product: { product_id: saved.product } };
    },
    async deactivate() {},
  };
}
