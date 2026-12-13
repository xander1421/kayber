const config = {
  google: [
    "https://accounts.google.com/o/oauth2/v2/auth",
    "https://oauth2.googleapis.com/token",
    "https://openidconnect.googleapis.com/v1/userinfo",
    "openid",
  ],
  github: [
    "https://github.com/login/oauth/authorize",
    "https://github.com/login/oauth/access_token",
    "https://api.github.com/user",
    "",
  ],
  discord: [
    "https://discord.com/oauth2/authorize",
    "https://discord.com/api/oauth2/token",
    "https://discord.com/api/users/@me",
    "identify",
  ],
};
export const providers = (env) =>
  Object.keys(config).filter(
    (k) => env[k.toUpperCase() + "_ID"] && env[k.toUpperCase() + "_SECRET"],
  );
const common = (kind, env) => ({
  client_id: env[kind.toUpperCase() + "_ID"],
  redirect_uri: env.ORIGIN + "/kayber/api/callback/" + kind,
});
export async function authorize(kind, env, state, verifier) {
  const [url, , , scope] = config[kind];
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(verifier),
  );
  const code_challenge = btoa(String.fromCharCode(...new Uint8Array(digest)))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
  const params = new URLSearchParams({
    ...common(kind, env),
    response_type: "code",
    scope,
    state,
    code_challenge,
    code_challenge_method: "S256",
  });
  return { url: url + "?" + params, challenge: state };
}
export async function identify(kind, env, code, verifier) {
  const [, token, profile] = config[kind];
  const headers = { Accept: "application/json", "User-Agent": "Kayber" };
  const grant = await fetch(token, {
    method: "POST",
    headers: {
      ...headers,
      "Content-Type": "application/x-www-form-urlencoded",
    },
    redirect: "manual",
    body: new URLSearchParams({
      ...common(kind, env),
      code,
      grant_type: "authorization_code",
      code_verifier: verifier,
      client_secret: env[kind.toUpperCase() + "_SECRET"],
    }).toString(),
  });
  if (!grant.ok) throw Error("token-" + grant.status);
  const { access_token, error } = await grant.json();
  if (!access_token)
    throw Error(
      error === "bad_verification_code" ? "token-code" : "token-missing",
    );
  const result = await fetch(profile, {
    headers: { ...headers, Authorization: "Bearer " + access_token },
    redirect: "manual",
  });
  if (!result.ok) throw Error("profile-" + result.status);
  const data = await result.json();
  const id = kind === "google" ? data.sub : data.id;
  if (!(typeof id === "string" && id.length > 0) && !Number.isSafeInteger(id))
    throw Error("profile-id");
  return String(id);
}
