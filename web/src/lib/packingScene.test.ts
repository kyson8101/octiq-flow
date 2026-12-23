import { describe, expect, it } from "vitest";
import { BOX,SCENE_W, TRIP, blockAt, sceneAt } from "./packingScene";

const SEED = 4242;

describe("the robot packing blocks", () => {
  it("loops without a jump, for the robot, the belt and the block it holds", () => {
    // A whole trip and the seam into the next two, whose blocks differ.
    for (let frame = 1; frame < TRIP * 3; frame += 1) {
      const before = sceneAt(frame - 1, SEED);
      const now = sceneAt(frame, SEED);
      expect(Math.abs(now.robot.x - before.robot.x), `robot at ${frame}`).toBeLessThanOrEqual(4);
      for (const block of now.belt) {
        const was = before.belt.find((item) => item.index === block.index);
        if (was) expect(Math.abs(block.x - was.x), `belt at ${frame}`).toBeLessThanOrEqual(3);
        // One nobody saw before comes in from the edge.
        else expect(block.x + block.w, `new block at ${frame}`).toBeLessThanOrEqual(1);
      }
      if (now.held && before.held) {
        expect(Math.hypot(now.held.x - before.held.x, now.held.y - before.held.y), `held at ${frame}`).toBeLessThanOrEqual(10);
      }
    }
  });

  it("takes each block once, from the belt to the box", () => {
    const { x, w, y, h } = BOX;
    for (const trip of [0, 1]) {
      const frames = Array.from({ length: TRIP }, (_, f) => sceneAt(trip * TRIP + f, SEED));
      const held = frames.flatMap((scene) => (scene.held ? [scene.held] : []));
      expect(new Set(held.map((block) => block.index))).toEqual(new Set([trip]));
      const last = held[held.length - 1];
      // It ends wholly behind the box's face, so nothing blinks out.
      expect(last.x >= x && last.x + last.w <= x + w && last.y >= y && last.y + last.h <= y + h).toBe(true);
      expect(frames[TRIP - 1].boxed.at(-1)?.index).toBe(trip);
    }
  });

  it("differs from one compaction to the next, and never within one", () => {
    const line = (seed: number) => Array.from({ length: 12 }, (_, i) => blockAt(seed, i));
    expect(line(1)).toEqual(line(1));
    expect(line(1)).not.toEqual(line(2));
    expect(new Set(line(1).map((block) => block.colour)).size).toBeGreaterThan(2);
    expect(sceneAt(0, SEED).belt.every((block) => block.x < SCENE_W)).toBe(true);
  });
});
