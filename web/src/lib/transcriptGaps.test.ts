// The space between transcript rows is each row's own top margin, so the host's
// one-line rows can sit closer than a turn does. That is only safe while the
// lines that used to add a margin of their own to the old 18px gap still do.
import { describe, expect, it } from "vitest";
import stylesCss from "./stylesText";
import { lf } from "./sourceText";

const css = lf(stylesCss);
const rule = (selector: string) => {
  const at = css.indexOf(`${selector} {`);
  expect(at, selector).toBeGreaterThanOrEqual(0);
  return css.slice(at, css.indexOf("}", at));
};

describe("transcript gaps", () => {
  it("spaces turns by margin, not by the column's gap", () => {
    expect(rule(".msgs-inner")).toMatch(/gap: 0;/);
    expect(rule(".msgs-inner.msgs-inner > * + *")).toMatch(/margin-top: 20px/);
  });

  it("sets a group of host lines apart, and keeps its own lines together", () => {
    expect(rule(".msgs-inner.msgs-inner > * + .msg-host")).toMatch(/margin-top: var\(--space-3\)/);
    expect(rule(".msgs-inner.msgs-inner > .msg-host + *")).toMatch(/margin-top: var\(--space-5\)/);
    expect(rule(".msgs-inner.msgs-inner > .msg-host + .msg-host")).toMatch(/margin-top: 0/);
  });

  it("gives the lines that had their own margin the same total as before", () => {
    // stopmark: margin -6px 0 inside an 18px gap = 12px above and below.
    expect(rule(".msgs-inner.msgs-inner > .stopmark")).toMatch(/margin-top: 12px/);
    expect(rule(".msgs-inner.msgs-inner > .stopmark + *")).toMatch(/margin-top: 18px/);
    // compaction rule: margin 6px 0 inside the gap = 24px.
    expect(rule(".msgs-inner.msgs-inner > * + .compacted")).toMatch(/margin-top: 24px/);
  });

  it("drops the reply's extra copy-row margin", () => {
    expect(rule(".msg-foot")).toMatch(/margin-top: 0;/);
  });
});
