import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

vi.mock("../lib/bridge", () => ({ invoke: vi.fn(), on: vi.fn(), onConnection: vi.fn() }));

const { GroupThumbs } = await import("./GroupThumbs");

describe("a group row's pictures", () => {
  it("holds a box for each before its bytes arrive, with no broken image", () => {
    const html = renderToStaticMarkup(<GroupThumbs paths={["/a/1.png", "C:\\shots\\2.png"]} />);
    expect(html).toContain('class="group-thumbs"');
    expect(html.match(/class="prose-shot"/g)).toHaveLength(2);
    expect(html).not.toContain("<img");
  });
});
