// Only the disposable check server uses fake OAuth clients. No outbound fetch
// is allowed here. The browser returns the challenge as a one-use test code.
import app from "./worker.js";
export { Directory, History, ProfileBackup, RaceRoom } from "./worker.js";

globalThis.fetch = async (url, options) => {
  const provider = {
    "https://oauth2.googleapis.com/token": "google",
    "https://github.com/login/oauth/access_token": "github",
    "https://openidconnect.googleapis.com/v1/userinfo": "google",
    "https://api.github.com/user": "github",
  }[url];
  if (!provider) throw Error("Unexpected outbound request");
  if (options.method === "POST") {
    const p = new URLSearchParams(options.body);
    const digest = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(p.get("code_verifier")),
    );
    const challenge = btoa(String.fromCharCode(...new Uint8Array(digest)))
      .replaceAll("+", "-")
      .replaceAll("/", "_")
      .replace(/=+$/, "");
    if (
      p.get("code") !== challenge ||
      p.get("client_id") !== "fixture-" + provider ||
      p.get("client_secret") !== "fixture" ||
      p.get("redirect_uri") !==
        "http://localhost:18793/kayber/api/callback/" + provider
    )
      return new Response(null, { status: 400 });
    return Response.json({ access_token: "fixture-" + provider });
  }
  if (options.headers.Authorization !== "Bearer fixture-" + provider)
    return new Response(null, { status: 401 });
  return Response.json(provider === "google" ? { sub: "1234" } : { id: 1234 });
};
export default {
  fetch(req, env) {
    return app.fetch(req, {
      ...env,
      STAGING_GOOGLE_ID: "fixture-google",
      STAGING_GOOGLE_SECRET: "fixture",
      STAGING_GITHUB_ID: "fixture-github",
      STAGING_GITHUB_SECRET: "fixture",
    });
  },
};
