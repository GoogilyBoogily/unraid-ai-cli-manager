import { spawnSync } from "node:child_process"

export default function (pi) {
  function signal(ctx, event, reason) {
    if (!ctx.hasUI) return
    spawnSync("/usr/local/sbin/ai-cli-manager", ["__internal", "signal", "--tool", "pi"], {
      input: JSON.stringify({
        hook_event_name: event, session_id: ctx.sessionManager.getSessionId(), cwd: ctx.cwd, reason
      }),
      stdio: ["pipe", "ignore", "ignore"], timeout: 2000
    })
  }
  pi.on("session_start", (_, ctx) => signal(ctx, "SessionStart"))
  pi.on("agent_end", (_, ctx) => signal(ctx, "Stop"))
  pi.on("session_shutdown", (e, ctx) => signal(ctx, "SessionEnd", e.reason))
}
