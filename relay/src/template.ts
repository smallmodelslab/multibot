import { DurableObject } from "cloudflare:workers";

import { renderAvatar } from "../../src/features/avatars/artwork";
import { samplePose } from "../../src/features/avatars/motion";
import {
  startsOf,
  type Template as Shared,
} from "../../src/shared/features/templates";
import type { Env } from "./env";

// A bot its user shared as a copy while Multibots had several (./index.ts), kept
// until they turn its link off.
export class Template extends DurableObject<Env> {
  // The template, and what its page (site/worker.ts) draws of it: the bot's
  // face and what starts each of its routines.
  async read() {
    const kept = await this.ctx.storage.get<string>("template");
    if (kept === undefined) return null;
    const template = JSON.parse(kept) as Shared;
    return JSON.stringify({
      avatar: renderAvatar(template.appearance, samplePose(0)),
      starts: template.routines.map((routine) => startsOf(routine, "UTC")),
      template,
    });
  }

  async forget() {
    await this.ctx.storage.deleteAll();
  }
}
