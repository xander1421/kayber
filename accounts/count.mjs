import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
const token = (
  await readFile(homedir() + "/.config/kayber/count-key", "utf8")
).trim();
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
