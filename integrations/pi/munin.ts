// Munin for pi: puts `munin protocol` into the system prompt, adds `munin brief`
// to the first prompt of a session and the entries for task numbers to every
// prompt. Link or copy this file into ~/.pi/agent/extensions/.
import { spawn } from "node:child_process";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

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

export default function (pi: ExtensionAPI) {
  let protocol: string | undefined;
  let briefed = false;

  pi.on("session_start", async () => {
    briefed = false;
  });

  pi.on("before_agent_start", async (event, ctx) => {
    protocol ??= await munin(["protocol"], ctx.cwd);
    if (protocol) event.systemPromptOptions.sections.munin = protocol;
    if (event.messageType !== "user") return;

    const parts: string[] = [];
    if (!briefed) {
      briefed = true;
      parts.push(await munin(["brief"], ctx.cwd));
    }
    const hookInput = JSON.stringify({ prompt: event.prompt, cwd: ctx.cwd });
    parts.push(await munin(["hook", "prompt"], ctx.cwd, hookInput));
    const content = parts.filter(Boolean).join("\n\n");
    if (content) return { message: { customType: "munin", content, display: false } };
  });
}
