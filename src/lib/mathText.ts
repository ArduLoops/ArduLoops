// Code comes first in the alternation, so a formula written inside it stays as it is.
const PARTS =
  /^[ \t]*(`{3,}|~{3,})[^\n]*\n[\s\S]*?(?:^[ \t]*\1[`~]*[ \t]*$|(?![\s\S]))|(?<!`)(`+)(?!`)[\s\S]*?(?<!`)\2(?!`)|^([ \t]*)(?<!\\)\\\[([\s\S]+?)\\\][ \t]*$|(?<!\\)\\\[([^\n]+?)\\\]|(?<!\\)\\\(([^\n]+?)\\\)/gm;

/** A `$` in the formula would close a `$` fence. */
const inline = (tex: string) => (tex.includes("$") ? `$$${tex.trim()}$$` : `$${tex.trim()}$`);

/** The reply with `\( \)` and `\[ \]` formulas in the `$` and `$$` form that remark-math reads. */
export function dollarMath(text: string): string {
  if (!text.includes("\\(") && !text.includes("\\[")) return text;
  return text.replace(PARTS, (whole, _fence, _ticks, indent: string | undefined, block?: string, row?: string, span?: string) => {
    if (block !== undefined) {
      const lines = block.trim().split("\n").map((l) => `${indent}${l.trim()}`);
      return `${indent}$$\n${lines.join("\n")}\n${indent}$$`;
    }
    const tex = row ?? span;
    return tex?.trim() ? inline(tex) : whole;
  });
}
