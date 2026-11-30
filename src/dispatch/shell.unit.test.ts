import { describe, expect, it } from "vitest";
import { splitCommand } from "./shell.ts";

describe("splitting a command line", () => {
  it.each([
    ["git status", ["git status"]],
    ["a && b || c; d | e |& f & g\nh", ["a", "b", "c", "d", "e", "f", "g", "h"]],
    ["FOO=bar BAZ='x y' git push", ["git push"]],
    ["(cd /tmp && git clean -f)", ["cd /tmp", "git clean -f"]],
    ['echo "a; b" \'c && d\'', ['echo "a; b" \'c && d\'']],
    ["for f in *; do rm $f; done", ["for f in *", "rm $f"]],
    ["timeout 30 npm test", ["npm test"]],
    ["nice -n 5 nohup stdbuf -oL command make", ["make"]],
    ["command -v node", ["command -v node"]],
    ["xargs grep pattern", ["grep pattern"]],
    ["xargs -n1 grep pattern", ["xargs -n1 grep pattern"]],
    ["ls > out.txt 2>&1", ["ls > out.txt 2>&1"]],
    ["ls # rm -rf /", ["ls"]],
    ["cat <<'END' > f\nrm -rf ' (\nEND\nls", ["cat <<'END' > f", "ls"]],
  ])("splits %j", (command, commands) => {
    expect(splitCommand(command)?.commands).toEqual(commands);
  });

  it("finds the commands inside substitutions", () => {
    expect(splitCommand('echo "$(rm -rf /)" `date`')?.commands).toEqual(["rm -rf /", "date", 'echo "$(rm -rf /)" `date`']);
  });

  it.each(["echo $(date)", "echo `date`", "echo $HOME", 'echo "${HOME}"'])("reports that %j expands", (command) => {
    expect(splitCommand(command)?.expands).toBe(true);
  });

  it("does not expand inside single quotes", () => {
    expect(splitCommand("echo '$HOME $(date)'")?.expands).toBe(false);
  });

  it.each(["echo 'open", 'echo "open', "echo $(open", "npm test &&", "a || ", "(a"])("cannot split %j", (command) => {
    expect(splitCommand(command)).toBeUndefined();
  });
});
