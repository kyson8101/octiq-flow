// A little pixel robot packing the conversation away: what is drawn while the
// agent summarises its own history (`components/PackingScene`).
//
// Everything is worked out from a frame number and a seed, so a frame can be
// tested without a canvas. It is one round trip over and over: take the next
// block off the belt, carry it to the box, drop it in, hop, walk back. The
// blocks are random in colour and size. The box never fills, because the agent
// reports no progress and none is claimed.
import { CONTEXT_COLOURS } from "./contextReport";

/** The scene in its own pixels. The page shows each one as two. */
export const SCENE_W = 128;
export const SCENE_H = 40;
export const FPS = 12;
/** Frames in one round trip. */
export const TRIP = 42;
/** A frame that says the whole thing standing still: a block on its way. */
export const STILL_FRAME = 15;

const FLOOR = 36;
const BELT_END = 38;
const BELT_TOP = 33;
const AT_BELT = 40;
const AT_BOX = 72;
/** The box's face, which hides whatever is behind it. */
export const BOX = { x: 90, y: 24, w: 20, h: 12 };
const GAP = 2;

export type SceneBlock = { index: number; w: number; h: number; colour: string };
export type Placed = SceneBlock & { x: number; y: number };
export type Scene = {
  robot: { x: number; y: number; facing: "left" | "right"; feet: 0 | 1 | 2; arms: "down" | "front" | "up"; happy: boolean };
  /** The blocks still on the belt, nearest the robot first. */
  belt: Placed[];
  /** The one in the robot's hands, or in the air. */
  held: Placed | null;
  /** The last few in the box, whose tops show over its edge. */
  boxed: SceneBlock[];
  /** How far the belt has moved, for its tread. */
  tread: number;
};

/** The same block for the same seed and place in line, on every frame. */
export function blockAt(seed: number, index: number): SceneBlock {
  let h = Math.imul(seed ^ Math.imul(index + 1, 0x9e3779b1), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  h = (h ^ (h >>> 16)) >>> 0;
  return {
    index,
    w: 6 + (h % 4),
    h: 5 + ((h >>> 4) % 4),
    colour: CONTEXT_COLOURS[(h >>> 8) % CONTEXT_COLOURS.length],
  };
}

const between = (from: number, to: number, start: number, end: number, at: number) =>
  Math.round(from + (to - from) * Math.min(1, Math.max(0, (at - start) / (end - start))));

/** Where everything stands on `frame`. */
export function sceneAt(frame: number, seed: number): Scene {
  const trip = Math.floor(frame / TRIP);
  const f = frame % TRIP;
  const next = blockAt(seed, trip);

  const walkingOut = f >= 9 && f <= 20;
  const walkingBack = f >= 30;
  const x = f < 30 ? between(AT_BELT, AT_BOX, 8, 20, f) : between(AT_BOX, AT_BELT, 29, TRIP - 1, f);
  const hop = f === 27 || f === 28 ? 2 : f === 26 || f === 29 ? 1 : 0;
  const robot: Scene["robot"] = {
    x,
    y: FLOOR - 15 - hop,
    facing: f < 7 || walkingBack ? "left" : "right",
    feet: walkingOut || walkingBack ? ((1 + (Math.floor(f / 2) % 2)) as 1 | 2) : 0,
    arms: f >= 6 && f <= 8 ? "up" : (f >= 2 && f <= 21) ? "front" : f >= 26 && f <= 29 ? "up" : "down",
    happy: f >= 25 && f <= 29,
  };

  // The belt: the first block waits to be taken, then the rest move up.
  const moved = between(0, next.w + GAP, 11, 20, f);
  const belt: Placed[] = [];
  let right = BELT_END - 1;
  for (let i = trip; right > -12; i += 1) {
    const block = blockAt(seed, i);
    const place = { ...block, x: right - block.w + (i === trip ? 0 : moved), y: BELT_TOP - block.h };
    if (i !== trip || f < 4) belt.push(place);
    right -= block.w + GAP;
  }

  let held: Placed | null = null;
  if (f >= 4 && f <= 25) {
    const at = (cx: number, bottom: number): Placed => ({ ...next, x: Math.round(cx - next.w / 2), y: bottom - next.h });
    const bob = walkingOut && f % 4 < 2 ? 1 : 0;
    if (f <= 5) held = at(x - 4, BELT_TOP - 2 * (f - 3));
    // Over its head as it turns round.
    else if (f <= 8) held = at([x + 1, x + 6, x + 13][f - 6], [22, 20, 24][f - 6]);
    else if (f <= 21) held = at(x + 17, 31 - bob);
    // Tossed: up, over the edge, and down behind the front of the box.
    else held = at([92, 96, 99, 100][f - 22], [23, 19, 24, 33][f - 22]);
  }

  const landed = trip + (f >= 25 ? 1 : 0);
  return {
    robot,
    belt,
    held,
    boxed: [3, 2, 1].map((back) => blockAt(seed, landed - back)),
    tread: moved,
  };
}

// ---- Drawing -----------------------------------------------------------

/** One letter a pixel. Drawn facing right; `left` is its mirror image. */
const ROBOT = [
  ".....aa.....",
  ".....oo.....",
  ".oooooooooo.",
  "owwwwwwwwwwo",
  "owssssssssbo",
  "owssaasaasbo",
  "owssaasaasbo",
  "owssssssssbo",
  "obbbbbbbbbbo",
  ".oooooooooo.",
  "...owwwbo...",
  "...obaabo...",
  "...oooooo...",
];
/** Eyes shut and smiling, for the moment a block lands. */
const HAPPY = ["owssssssssbo", "owssaasaasbo", "owssssssssbo", "owsssaaassbo"];
const FEET = ["...oo..oo...", "..oo....oo..", "....oooo...."];
/** `a` lights its face and lamp. Its own colour and not the page's accent,
 *  which is near black in light mode and put the eyes out. */
const INK: Record<string, string> = { o: "#5d6880", w: "#f3f6fc", b: "#c3ccdd", s: "#1c2130", a: "#5fe0ff" };

type Pen = Pick<CanvasRenderingContext2D, "fillStyle" | "fillRect" | "clearRect">;

/** Draw one frame. */
export function drawScene(pen: Pen, frame: number, seed: number): void {
  const scene = sceneAt(frame, seed);
  const rect = (colour: string, x: number, y: number, w: number, h: number) => {
    pen.fillStyle = colour;
    pen.fillRect(x, y, w, h);
  };
  const block = ({ x, y, w, h, colour }: Placed) => {
    rect(colour, x, y, w, h);
    rect("rgba(255,255,255,0.42)", x, y, w - 1, 1);
    rect("rgba(255,255,255,0.42)", x, y + 1, 1, h - 2);
    rect("rgba(0,0,0,0.28)", x, y + h - 1, w, 1);
    rect("rgba(0,0,0,0.28)", x + w - 1, y, 1, h - 1);
  };

  pen.clearRect(0, 0, SCENE_W, SCENE_H);
  rect("rgba(128,134,150,0.38)", 0, FLOOR, SCENE_W, 1);

  // The belt.
  rect("#5d6880", 0, BELT_TOP, BELT_END, 3);
  for (let x = (scene.tread % 6) - 6; x < BELT_END; x += 6) {
    const from = Math.max(0, x);
    rect("#8f9ab0", from, BELT_TOP + 1, Math.max(0, Math.min(BELT_END, x + 2) - from), 1);
  }
  scene.belt.forEach(block);

  // The box: its inside, what shows over the edge, what is falling in, and
  // its face over all of that.
  rect("#6f4620", BOX.x + 1, BOX.y - 1, BOX.w - 2, 3);
  scene.boxed.forEach((item, i) => block({ ...item, x: BOX.x + 2 + i * 6, w: 5, h: 5, y: BOX.y - 2 - (i % 2) }));
  const { robot, held } = scene;
  const inHand = robot.arms !== "down" && !robot.happy;
  if (held && !inHand) block(held);
  rect("#c98d4b", BOX.x, BOX.y, BOX.w, BOX.h);
  rect("#e6b577", BOX.x, BOX.y, BOX.w, 1);
  rect("#96632f", BOX.x, BOX.y + BOX.h - 1, BOX.w, 1);
  rect("#96632f", BOX.x + BOX.w - 1, BOX.y + 1, 1, BOX.h - 1);
  rect("#e6b577", BOX.x + 8, BOX.y + 1, 4, 4);
  // Its flaps, open.
  rect("#dba561", BOX.x - 3, BOX.y + 1, 3, 1);
  rect("#dba561", BOX.x - 4, BOX.y + 2, 2, 1);
  rect("#dba561", BOX.x + BOX.w, BOX.y + 1, 3, 1);
  rect("#dba561", BOX.x + BOX.w + 2, BOX.y + 2, 2, 1);

  // The robot.
  const left = robot.facing === "left";
  const row = (letters: string, y: number) => {
    for (let i = 0; i < letters.length; i += 1) {
      const letter = letters[left ? letters.length - 1 - i : i];
      if (letter !== ".") rect(INK[letter],robot.x + i, robot.y + y, 1, 1);
    }
  };
  ROBOT.forEach((letters, y) => row(robot.happy && y >= 4 && y <= 7 ? HAPPY[y - 4] : letters, y));
  const feet = FEET[robot.feet];
  row(feet, 13);
  row(feet, 14);
  if (held && inHand) block(held);
  const arm = (x: number, y: number, w: number, h: number) =>
    rect(INK.o, left ? robot.x + 12 - x - w : robot.x + x, robot.y + y, w, h);
  if (robot.arms === "front") arm(9, 10, 5, 2);
  else if (robot.arms === "up") {
    arm(-1, 1, 1, 9);
    arm(12, 1, 1, 9);
    arm(0, 10, 3, 1);
    arm(9, 10, 3, 1);
  } else {
    arm(1, 10, 2, 1);
    arm(1, 11, 1, 2);
    arm(9, 10, 2, 1);
    arm(10, 11, 1, 2);
  }

  // Three sparks as it lands.
  if (robot.happy) {
    const rise = (frame % TRIP) - 25;
    for (const [x, y] of [[BOX.x + 2, 0], [BOX.x + 10, 3], [BOX.x + 17, 1]]) {
      rect("#ffb340", x, BOX.y - 6 - y - rise, 1, 1);
    }
  }
}
