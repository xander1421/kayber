import { DurableObject } from "cloudflare:workers";
export { default } from "./worker.js";

export class ProfileBackup extends DurableObject {
  async save(data, version) {
    return this.ctx.storage.transaction(async tx => {
      const previous = await tx.get("snapshot");
      if ((previous?.version ?? null) !== version) return { conflict: true };
      const next = crypto.randomUUID();
      await tx.put("snapshot", { data, version: next, saved: Date.now() });
      return { version: next };
    });
  }
  async load() { return (await this.ctx.storage.get("snapshot")) ?? {}; }
  async remove(version) {
    return this.ctx.storage.transaction(async tx => {
      if (!version || (await tx.get("snapshot"))?.version !== version) return { conflict: true };
      await tx.delete("snapshot");
      return {};
    });
  }
}
