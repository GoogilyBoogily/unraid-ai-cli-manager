import { spawnSync } from "node:child_process"
import { createEffect, onCleanup } from "solid-js"

export default {
  id: "ai-cli-manager",
  setup(ctx) {
    let current
    function signal(event, reason) {
      if (!current) return
      spawnSync("/usr/local/sbin/ai-cli-manager", ["__internal", "signal", "--tool", "opencode"], {
        input: JSON.stringify({
          hook_event_name: event, session_id: current, cwd: process.cwd(), reason
        }),
        stdio: ["pipe", "ignore", "ignore"], timeout: 2000
      })
    }
    createEffect(() => {
      const route = ctx.ui.router.current()
      if (route.type !== "home" && route.type !== "session") return
      const next = route.type === "session" ? route.sessionID : undefined
      if (current === next) return
      signal("SessionEnd", "switch")
      current = next
      signal("SessionStart")
    })
    ctx.data.on("session.idle", event => {
      if (event.data.sessionID === current) signal("Stop")
    })
    onCleanup(() => signal("SessionEnd"))
  }
}
