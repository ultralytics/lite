// Ultralytics 🚀 AGPL-3.0 License - https://ultralytics.com/license

import { describe, expect, test } from "bun:test";

import { storedFontSize, zoomedFontSize } from "../src/theme";
import {
  defaultSessionName,
  firstIncompletePermission,
  folderName,
  type PermissionStatus,
  permissionState,
  repoName,
  sessionLabel,
  tilde,
} from "../src/types";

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

describe("theme", () => {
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

describe("permission steps", () => {
  test("setup starts at the first missing permission and reads state by kind", () => {
    const statuses: PermissionStatus[] = [
      { kind: "fullDiskAccess", state: "authorized" },
      { kind: "notifications", state: "denied" },
    ];
    expect(firstIncompletePermission(statuses)).toBe("notifications");
    expect(firstIncompletePermission(statuses.slice(0, 1))).toBeNull();
    expect(permissionState(statuses, "fullDiskAccess")).toBe("authorized");
    expect(permissionState(statuses, "notifications")).toBe("denied");
    expect(permissionState([], "notifications")).toBeUndefined();
  });
});
