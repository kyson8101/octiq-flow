import { useEffect, useRef, useState } from "react";
import { FPS, SCENE_H, SCENE_W, STILL_FRAME, drawScene } from "../lib/packingScene";
import "./PackingScene.css";

/** The robot packing the conversation away while a compaction runs
 *  (`lib/packingScene`). Decoration: the row under it carries the words.
 *
 *  Its own clock, and the canvas is drawn without React: the row it sits in is
 *  drawn again every second and must not restart it. */
export function PackingScene() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [seed] = useState(() => Math.floor(Math.random() * 0x7fffffff));

  useEffect(() => {
    const pen = canvas.current?.getContext("2d");
    if (!pen) return;
    const draw = (frame: number) => drawScene(pen, frame, seed);
    const still = window.matchMedia("(prefers-reduced-motion: reduce)");
    let timer: number | undefined;
    const run = () => {
      window.clearInterval(timer);
      if (still.matches) return draw(STILL_FRAME);
      let frame = 0;
      draw(frame);
      timer = window.setInterval(() => {
        if (!document.hidden) draw(frame += 1);
      }, 1000 / FPS);
    };
    run();
    still.addEventListener("change", run);
    return () => {
      window.clearInterval(timer);
      still.removeEventListener("change", run);
    };
  }, [seed]);

  return <canvas ref={canvas} className="packing-scene" width={SCENE_W} height={SCENE_H} aria-hidden="true" />;
}
