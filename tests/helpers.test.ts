// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { describe, expect, test } from "bun:test";

import { cn, including, without } from "../src/lib/utils";
import { applyTheme, initialTheme, storedFontSize, zoomedFontSize } from "../src/theme";
import { defaultSessionName, folderName, repoName, sessionLabel, tilde } from "../src/types";

describe("paths and labels", () => {
  test("folder names and home folders read the same on every platform", () => {
    expect(folderName("/home/lite/repos/demo/")).toBe("demo");
    expect(folderName("C:\\Users\\lite\\demo")).toBe("demo");
    expect(defaultSessionName("/")).toBe("Session");
    expect(tilde("/Users/lite/demo")).toBe("~/demo");
    expect(tilde("/home/lite")).toBe("~");
    expect(tilde("C:\\Users\\lite\\demo")).toBe("~\\demo");
    expect(tilde("/opt/home/lite")).toBe("/opt/home/lite");
    expect(repoName("https://github.com/ultralytics/lite")).toBe("ultralytics/lite");
  });

  test("session labels name the provider behind Codex and the account behind an agent", () => {
    expect(sessionLabel({ agent: "codex", provider: "openrouter", account: undefined })).toBe("Codex · OpenRouter");
    expect(sessionLabel({ agent: "codex", provider: "openai", account: undefined })).toBe("Codex");
    expect(sessionLabel({ agent: "claude", provider: undefined, account: "work" })).toBe("Claude Code · work");
  });
});

describe("sets", () => {
  test("adding or removing a key the set already reflects returns the same set", () => {
    const set = new Set(["a"]);
    expect(including(set, "a")).toBe(set);
    expect(without(set, "b")).toBe(set);
    expect([...including(set, "b")]).toEqual(["a", "b"]);
    expect([...without(set, "a")]).toEqual([]);
    expect(set.size).toBe(1);
  });

  test("class names merge with the later Tailwind utility winning", () => {
    expect(cn("px-2", false && "hidden", "px-4")).toBe("px-4");
  });
});

describe("theme", () => {
  test("a saved theme wins and applying one stores it", () => {
    applyTheme("dark");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(initialTheme()).toBe("dark");
    applyTheme("light");
    expect(initialTheme()).toBe("light");
  });

  test("zoom steps stay within bounds and reset to the default", () => {
    localStorage.removeItem("zoom");
    expect(storedFontSize("zoom")).toBe(13);
    expect(zoomedFontSize("zoom", 13, 1)).toBe(14);
    expect(storedFontSize("zoom")).toBe(14);
    expect(zoomedFontSize("zoom", 24, 1)).toBe(24);
    expect(zoomedFontSize("zoom", 9, -1)).toBe(9);
    expect(zoomedFontSize("zoom", 20, 0)).toBe(13);
    localStorage.setItem("zoom", "99");
    expect(storedFontSize("zoom")).toBe(13);
  });
});
