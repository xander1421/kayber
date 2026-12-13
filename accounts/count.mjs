import { execFileSync } from "node:child_process";
const token = execFileSync("secret-tool", [
  "lookup", "application", "kayber", "environment", "production", "purpose", "count",
], { encoding: "utf8" }).trim();
if (!token) throw Error("Unlock the Kayber production count key in Secret Service.");
const res = await fetch("https://www.alexpruteanu.cloud/kayber/api/counts", {
  headers: { Authorization: "Bearer " + token },
  redirect: "error",
});
if (!res.ok) throw Error("Count request failed (" + res.status + ")");
const rows = await res.json();
console.log(
  "Registered accounts",
  rows.reduce((n, r) => n + r.accounts, 0),
);
for (const { provider, accounts } of rows) console.log(provider, accounts);
