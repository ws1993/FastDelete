import { describe, expect, it } from "vitest";
import { parseReleaseNoteInline, parseReleaseNotes } from "./releaseNotes";

describe("发布说明 Markdown 解析", () => {
  it("分类标题与条目解析为标题块与列表块，不保留 Markdown 符号", () => {
    const blocks = parseReleaseNotes("### 优化\n\n- 检测到旧版本时默认选中「请勿卸载」\n- 后台通知自动关闭");
    expect(blocks.length).toBe(2);
    const heading = blocks[0];
    expect(heading.kind).toBe("heading");
    if (heading.kind === "heading") {
      expect(heading.level).toBe(3);
      expect(heading.inline.map((n) => (n.kind === "text" ? n.text : ""))).toEqual(["优化"]);
    }
    const list = blocks[1];
    expect(list.kind).toBe("list");
    if (list.kind === "list") {
      expect(list.ordered).toBe(false);
      expect(list.items.length).toBe(2);
    }
  });

  it("有序列表、段落与分隔线", () => {
    const blocks = parseReleaseNotes("一、说明\n\n1. 第一步\n2. 第二步\n\n---\n\n收尾段落");
    expect(blocks.map((b) => b.kind)).toEqual(["paragraph", "list", "paragraph"]);
    const list = blocks[1];
    if (list.kind === "list") {
      expect(list.ordered).toBe(true);
      expect(list.items.length).toBe(2);
    }
  });

  it("行内加粗、代码与链接", () => {
    const nodes = parseReleaseNoteInline("修复 **崩溃** 与 `update.rs` 详见 [发布页](https://example.com/releases)");
    expect(nodes).toEqual([
      { kind: "text", text: "修复 " },
      { kind: "strong", text: "崩溃" },
      { kind: "text", text: " 与 " },
      { kind: "code", text: "update.rs" },
      { kind: "text", text: " 详见 " },
      { kind: "link", text: "发布页", url: "https://example.com/releases" },
    ]);
  });

  it("列表项的续行并入上一项，空文本返回空数组", () => {
    const blocks = parseReleaseNotes("- 第一条\n  续行说明");
    expect(blocks.length).toBe(1);
    const list = blocks[0];
    if (list.kind === "list") {
      expect(list.items.length).toBe(1);
      expect(list.items[0].map((n) => (n.kind === "text" ? n.text : ""))).toEqual(["第一条\n续行说明"]);
    }
    expect(parseReleaseNotes("")).toEqual([]);
    expect(parseReleaseNotes("   \n\n")).toEqual([]);
  });
});
