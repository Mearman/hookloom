import { describe, expect, it } from "vitest";
import { invocation } from "./command-line.ts";

describe("building command invocations", () => {
  it("runs Antigravity commands via /bin/sh on Unix and cmd.exe on Windows with leading ~/ expanded", () => {
    expect(invocation("antigravity", { command: "~/hooks/check.sh" }, { windows: false, env: {} })).toEqual({
      program: "/bin/sh",
      args: ["-c", "~/hooks/check.sh"],
    });
    expect(invocation("antigravity", { command: "~/hooks/check.cmd" }, { windows: true, env: { USERPROFILE: "C:\\Users\\example", COMSPEC: "C:\\Windows\\System32\\cmd.exe" } })).toEqual({
      program: "C:\\Windows\\System32\\cmd.exe",
      args: ["/d", "/c", "C:\\Users\\example/hooks/check.cmd"],
    });
  });
});
