// A box that takes dropped files, and says so while they are over it.
import { useCallback, useEffect, useRef, useState, type DragEvent } from "react";
import { hasFiles } from "./fileDrop";

/** A drag over a box repeats `dragover` at least this often, held still or not.
 *  Silence for longer means it has gone without saying: out of the window, or
 *  given up. */
const GONE_AFTER_MS = 700;

export function useFileDrop(take: (data: DataTransfer) => void) {
  const [over, setOver] = useState(false);
  const gone = useRef<ReturnType<typeof setTimeout>>(undefined);
  const end = useCallback(() => {
    clearTimeout(gone.current);
    setOver(false);
  }, []);

  useEffect(() => () => clearTimeout(gone.current), []);
  useEffect(() => {
    if (!over) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") end();
    };
    window.addEventListener("keydown", escape, true);
    return () => window.removeEventListener("keydown", escape, true);
  }, [over, end]);

  const claim = (event: DragEvent) => {
    if (!hasFiles(event.dataTransfer)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
    clearTimeout(gone.current);
    gone.current = setTimeout(end, GONE_AFTER_MS);
    setOver(true);
  };

  return {
    over,
    handlers: {
      onDragEnter: claim,
      onDragOver: claim,
      onDragLeave: (event: DragEvent) => {
        // Crossing from one child to the next leaves one and not the box. A
        // browser that does not say where the drag went is asked where it is.
        const next = event.relatedTarget as Node | null;
        if (next) {
          if (!event.currentTarget.contains(next)) end();
          return;
        }
        const box = event.currentTarget.getBoundingClientRect();
        const { clientX: x, clientY: y } = event;
        if (x <= box.left || x >= box.right || y <= box.top || y >= box.bottom) end();
      },
      onDrop: (event: DragEvent) => {
        if (!hasFiles(event.dataTransfer)) return;
        event.preventDefault();
        end();
        take(event.dataTransfer);
      },
    },
  };
}
