// Files dragged onto the page. A browser's own answer to a dropped file is to
// open it, which here means leaving the app, so every file drag is claimed: the
// composer takes what is dropped on it, and the page guard refuses the rest.
// A drag that carries no file (words, a link, a tab being reordered) is left to
// whoever it was for.

export function hasFiles(data: Pick<DataTransfer, "types"> | null | undefined): boolean {
  return !!data && Array.from(data.types).includes("Files");
}

/** What a drop carried, in the order it was dropped. Read it inside the drop
 *  event: the items are gone once that returns. A folder is named apart, since
 *  it has no bytes to save. */
export function droppedFiles(data: DataTransfer): { files: File[]; folders: string[] } {
  const items = Array.from(data.items ?? []).filter((item) => item.kind === "file");
  if (!items.length) return { files: Array.from(data.files), folders: [] };
  const files: File[] = [];
  const folders: string[] = [];
  for (const item of items) {
    const entry = item.webkitGetAsEntry?.();
    if (entry?.isDirectory) {
      folders.push(entry.name);
      continue;
    }
    const file = item.getAsFile();
    if (file) files.push(file);
  }
  return { files, folders };
}

export const folderRefusal = (name: string): string =>
  `${name}: a folder cannot be attached, drop the files inside it`;

/** Refuse a file dropped anywhere nothing else took it. Returns the undo. */
export function guardFileDrops(page: Pick<Window, "addEventListener" | "removeEventListener">): () => void {
  const over = (event: DragEvent) => {
    // Taken already: the composer asked for a copy.
    if (event.defaultPrevented || !hasFiles(event.dataTransfer)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "none";
  };
  const drop = (event: DragEvent) => {
    if (hasFiles(event.dataTransfer)) event.preventDefault();
  };
  page.addEventListener("dragover", over);
  page.addEventListener("drop", drop);
  return () => {
    page.removeEventListener("dragover", over);
    page.removeEventListener("drop", drop);
  };
}
