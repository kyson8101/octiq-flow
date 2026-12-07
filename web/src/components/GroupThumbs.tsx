// The pictures a folded run read or wrote, at the right end of its row.
//
// Each one is a `ProseShot`: fetched only when it is near the screen, opened by
// the app's one file opener, and gone without a trace when the file cannot be
// read. The box is sized by CSS, so the bytes arriving move nothing.
import { ProseShot } from "./ProseShot";

export function GroupThumbs({ paths }: { paths: string[] }) {
  return (
    <span className="group-thumbs">
      {paths.map((path) => (
        <ProseShot key={path} path={path} />
      ))}
    </span>
  );
}
