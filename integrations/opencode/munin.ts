// Munin for OpenCode 2: adds `munin brief` to a session's instructions on its
// first prompt and the entries for task numbers on every prompt. OpenCode
// passes the server's own instructions on, so they are not repeated here.
// Link or copy this file into ~/.config/opencode/plugins/.
import { spawn } from "node:child_process";
import type { Plugin } from "@opencode/plugin";

// Runs munin in the given directory and returns its output, or "" when it
// fails: memory that cannot be read must not stop the agent.
function munin(args: string[], cwd: string, input = ""): Promise<string> {
  return new Promise((resolve) => {
    const child = spawn("munin", args, {
      cwd,
      stdio: ["pipe", "pipe", "ignore"],
      timeout: 5000,
    });
    let out = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk: string) => (out += chunk));
    child.on("error", () => resolve(""));
    child.on("close", (code) => resolve(code === 0 ? out.trim() : ""));
    child.stdin.on("error", () => {});
    child.stdin.end(input);
  });
}

const plugin: Plugin = {
  id: "munin",
  async setup(ctx) {
    const cwd = ctx.location.directory;
    const briefed = new Set<string>();
    const put = (sessionID: string, key: string, value: string) =>
      ctx.session.instructions.entry.put({ sessionID, key, value }).catch(() => {});

    await ctx.session.hook("prompt", async (event) => {
      if (!briefed.has(event.sessionID)) {
        briefed.add(event.sessionID);
        const brief = await munin(["brief"], cwd);
        if (brief) await put(event.sessionID, "munin-brief", brief);
      }
      const hookInput = JSON.stringify({ prompt: event.prompt.text, cwd });
      const tasks = await munin(["hook", "prompt"], cwd, hookInput);
      if (tasks) await put(event.sessionID, "munin-tasks", tasks);
    });
  },
};

export default plugin;
